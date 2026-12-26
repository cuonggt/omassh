//! The terminal's state: libghostty-vt fed with what the program writes, read
//! back as frames to draw, and asked to encode keys, the mouse, focus and
//! pastes the way the program's current modes want them.
//!
//! Adapted from Herdr (Apache-2.0, see NOTICE) via the Omassh spike.
//! This version shares a terminal under a lock and deliberately leaves
//! clipboard, window titles, notifications and shell integration unbound.

mod search;
use ghostty_sys::*;
pub use search::{Direction, FindStatus};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::time::{Duration, Instant};

const GRAPHEME_CLUSTER: GhosttyMode = 2027;
const SYNC_OUTPUT: GhosttyMode = 2026;
const BRACKETED_PASTE: GhosttyMode = 2004;
const FOCUS_EVENTS: GhosttyMode = 1004;
/// A program that holds the screen (synchronised output, mode 2026) longer
/// than this has forgotten to let go, and the screen moves on without it.
const MAX_HOLD: Duration = Duration::from_millis(1000);
const SCROLLBACK_MAX_LINES: usize = 10_000;
const SCROLLBACK_MAX_BYTES: usize = 10_000_000;
/// Selection geometry goes to Ghostty in 1/64 px: it takes whole numbers,
/// and a cell 8.4 px wide rounded to 8 put the middle of a cell in the wrong
/// place, so a drag selected the cell beside the pointer.
const SUBPIXEL: f32 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl From<GhosttyColorRgb> for Rgb {
    fn from(c: GhosttyColorRgb) -> Self {
        Rgb(c.r, c.g, c.b)
    }
}

impl Rgb {
    pub const fn hex(v: u32) -> Rgb {
        Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    fn ghostty(self) -> GhosttyColorRgb {
        GhosttyColorRgb {
            r: self.0,
            g: self.1,
            b: self.2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub fg: Rgb,
    pub bg: Rgb,
    pub cursor: Rgb,
    pub selection_bg: Rgb,
    pub palette16: [Rgb; 16],
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Cell {
    /// The grapheme cluster, or empty for a blank cell and for the second
    /// half of a wide character.
    pub text: String,
    pub fg: Rgb,
    /// None where the cell shows the terminal's own background.
    pub bg: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub faint: bool,
    pub underline: bool,
    pub strike: bool,
    /// Takes this cell and the next.
    pub wide: bool,
    pub selected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Bar,
    Underline,
    Hollow,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cursor {
    pub x: u16,
    pub y: u16,
    pub shape: CursorShape,
    pub color: Rgb,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub rows: Vec<Vec<Cell>>,
    pub cursor: Option<Cursor>,
    pub bg: Rgb,
}

impl Frame {
    /// The screen as plain text, one line per row, trailing blanks trimmed:
    /// what the headless tests read back.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for row in &self.rows {
            let mut line = String::new();
            let mut cells = row.iter();
            while let Some(cell) = cells.next() {
                if cell.text.is_empty() {
                    line.push(' ');
                } else {
                    line.push_str(&cell.text);
                }
                // A wide glyph already accounts for its trailing grid cell.
                if cell.wide {
                    cells.next();
                }
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }

    /// The cursor's row up to the cursor, so nothing of a prompt on the right.
    fn before_cursor(&self) -> Option<String> {
        let cursor = self.cursor?;
        let row = self.rows.get(cursor.y as usize)?;
        let mut line = String::new();
        for cell in row.iter().take(cursor.x as usize) {
            line.push_str(if cell.text.is_empty() {
                " "
            } else {
                &cell.text
            });
        }
        Some(line)
    }
}

/// What the program at the other end seems to wait for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Prompt {
    /// A shell that edits a command.
    Ready,
    /// A line that ends the way prompts do.
    Likely,
    /// A line that ends the way questions do, about a password for one.
    Question,
    Unknown,
}

struct Shared {
    state: GhosttyRenderState,
    held_since: Option<Instant>,
    size: GhosttySizeReportSize,
    replies: Vec<u8>,
}

impl Shared {
    fn capture(&mut self, term: GhosttyTerminal) {
        unsafe { ghostty_render_state_update(self.state, term) };
    }
}

fn ok(r: GhosttyResult, what: &str) {
    assert!(r == GHOSTTY_SUCCESS, "libghostty-vt: {what} failed ({r})");
}

unsafe fn shared<'a>(userdata: *mut c_void) -> &'a mut Shared {
    unsafe { &mut *(userdata as *mut Shared) }
}

unsafe extern "C" fn on_write_pty(
    _t: GhosttyTerminal,
    ud: *mut c_void,
    data: *const u8,
    len: usize,
) {
    if !data.is_null() && len > 0 {
        let bytes = unsafe { std::slice::from_raw_parts(data, len) };
        unsafe { shared(ud) }.replies.extend_from_slice(bytes);
    }
}

unsafe extern "C" fn on_render_hold(term: GhosttyTerminal, ud: *mut c_void, held: bool) {
    let s = unsafe { shared(ud) };
    if held {
        // Keep the finished frame the program wants shown while it redraws.
        s.capture(term);
        s.held_since = Some(Instant::now());
    } else {
        s.held_since = None;
    }
}

unsafe extern "C" fn on_size(
    _t: GhosttyTerminal,
    ud: *mut c_void,
    out: *mut GhosttySizeReportSize,
) -> bool {
    let s = unsafe { shared(ud) };
    if s.size.cell_width == 0 || s.size.cell_height == 0 {
        return false;
    }
    unsafe { *out = s.size };
    true
}

#[derive(Clone, Copy, Debug)]
pub enum Select {
    Press,
    Drag,
    Release,
}

pub struct Vt {
    term: GhosttyTerminal,
    search: GhosttySearch,
    // Only actual PTY writes count as activity. A snapshot is a redraw.
    pub output_pending: bool,
    shared: Box<Shared>,
    rows_it: GhosttyRenderStateRowIterator,
    cells: GhosttyRenderStateRowCells,
    keys: GhosttyKeyEncoder,
    key_event: GhosttyKeyEvent,
    mouse: GhosttyMouseEncoder,
    mouse_event: GhosttyMouseEvent,
    last_mouse_report: Vec<u8>,
    gesture: GhosttySelectionGesture,
    press: GhosttySelectionGestureEvent,
    drag: GhosttySelectionGestureEvent,
    release: GhosttySelectionGestureEvent,
    theme: Theme,
    pub cols: u16,
    pub rows: u16,
}

impl Vt {
    pub fn new(cols: u16, rows: u16, theme: Theme) -> Vt {
        let (cols, rows) = (cols.max(1), rows.max(1));
        unsafe {
            let mut term = std::ptr::null_mut();
            ok(
                ghostty_terminal_new(std::ptr::null(), &mut term, cols, rows),
                "terminal_new",
            );
            // Emoji with skin tones and flags are one cluster, as in Ghostty.
            let cluster = GhosttyTerminalModeConfig {
                mode: GRAPHEME_CLUSTER,
                value: true,
            };
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_MODE_DEFAULT,
                &cluster as *const _ as *const c_void,
            );

            let mut state = std::ptr::null_mut();
            ok(
                ghostty_render_state_new(std::ptr::null(), &mut state),
                "render_state_new",
            );
            let mut rows_it = std::ptr::null_mut();
            ok(
                ghostty_render_state_row_iterator_new(std::ptr::null(), &mut rows_it),
                "row_iterator_new",
            );
            let mut cells = std::ptr::null_mut();
            ok(
                ghostty_render_state_row_cells_new(std::ptr::null(), &mut cells),
                "row_cells_new",
            );
            let mut keys = std::ptr::null_mut();
            ok(
                ghostty_key_encoder_new(std::ptr::null(), &mut keys),
                "key_encoder_new",
            );
            let mut key_event = std::ptr::null_mut();
            ok(
                ghostty_key_event_new(std::ptr::null(), &mut key_event),
                "key_event_new",
            );
            let mut mouse = std::ptr::null_mut();
            ok(
                ghostty_mouse_encoder_new(std::ptr::null(), &mut mouse),
                "mouse_encoder_new",
            );
            let mut mouse_event = std::ptr::null_mut();
            ok(
                ghostty_mouse_event_new(std::ptr::null(), &mut mouse_event),
                "mouse_event_new",
            );
            let mut gesture = std::ptr::null_mut();
            ok(
                ghostty_selection_gesture_new(std::ptr::null(), &mut gesture),
                "selection_gesture_new",
            );
            let event = |kind| {
                let mut e = std::ptr::null_mut();
                ok(
                    ghostty_selection_gesture_event_new(std::ptr::null(), &mut e, kind),
                    "gesture_event_new",
                );
                e
            };
            let (press, drag, release) = (
                event(GHOSTTY_SELECTION_GESTURE_EVENT_TYPE_PRESS),
                event(GHOSTTY_SELECTION_GESTURE_EVENT_TYPE_DRAG),
                event(GHOSTTY_SELECTION_GESTURE_EVENT_TYPE_RELEASE),
            );

            let mut shared = Box::new(Shared {
                state,
                held_since: None,
                size: GhosttySizeReportSize {
                    rows,
                    columns: cols,
                    cell_width: 0,
                    cell_height: 0,
                },
                replies: Vec::new(),
            });
            let ud = &mut *shared as *mut Shared as *const c_void;
            let set = |opt, value: *const c_void| ghostty_terminal_set(term, opt, value);
            set(GHOSTTY_TERMINAL_OPT_USERDATA, ud);
            set(
                GHOSTTY_TERMINAL_OPT_WRITE_PTY,
                std::mem::transmute::<GhosttyTerminalWritePtyFn, *const c_void>(Some(on_write_pty)),
            );
            set(
                GHOSTTY_TERMINAL_OPT_RENDER_HOLD,
                std::mem::transmute::<GhosttyTerminalRenderHoldFn, *const c_void>(Some(
                    on_render_hold,
                )),
            );
            set(
                GHOSTTY_TERMINAL_OPT_SIZE,
                std::mem::transmute::<GhosttyTerminalSizeFn, *const c_void>(Some(on_size)),
            );
            // OSC 52 reads and writes have no handler. Copy is a local user action.
            ok(
                set(
                    GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES,
                    &SCROLLBACK_MAX_BYTES as *const _ as *const c_void,
                ),
                "scrollback_max_bytes",
            );
            ok(
                set(
                    GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES,
                    &SCROLLBACK_MAX_LINES as *const _ as *const c_void,
                ),
                "scrollback_max_lines",
            );

            let mut vt = Vt {
                term,
                output_pending: false,
                search: std::ptr::null_mut(),
                shared,
                rows_it,
                cells,
                keys,
                key_event,
                mouse,
                mouse_event,
                last_mouse_report: Vec::new(),
                gesture,
                press,
                drag,
                release,
                theme,
                cols,
                rows,
            };
            vt.apply_theme();
            vt
        }
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.apply_theme();
    }

    fn apply_theme(&mut self) {
        let t = &self.theme;
        let (fg, bg, cursor) = (t.fg.ghostty(), t.bg.ghostty(), t.cursor.ghostty());
        unsafe {
            let mut colors = GhosttyRenderStateColors {
                size: std::mem::size_of::<GhosttyRenderStateColors>(),
                ..Default::default()
            };
            self.shared.capture(self.term);
            ghostty_render_state_get(
                self.shared.state,
                GHOSTTY_RENDER_STATE_DATA_COLORS,
                &mut colors as *mut _ as *mut c_void,
            );
            let mut palette = colors.palette;
            for (i, rgb) in t.palette16.iter().enumerate() {
                palette[i] = rgb.ghostty();
            }
            ghostty_terminal_set(
                self.term,
                GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND,
                &fg as *const _ as *const c_void,
            );
            ghostty_terminal_set(
                self.term,
                GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND,
                &bg as *const _ as *const c_void,
            );
            ghostty_terminal_set(
                self.term,
                GHOSTTY_TERMINAL_OPT_COLOR_CURSOR,
                &cursor as *const _ as *const c_void,
            );
            ghostty_terminal_set(
                self.term,
                GHOSTTY_TERMINAL_OPT_COLOR_PALETTE,
                &palette as *const _ as *const c_void,
            );
        }
    }

    /// Feeds the program's output to the terminal.
    pub fn write(&mut self, bytes: &[u8]) {
        self.output_pending |= !bytes.is_empty();
        unsafe { ghostty_terminal_vt_write(self.term, bytes.as_ptr(), bytes.len()) };
    }

    /// Reconstruct the active screen from parsed cells, not an arbitrary byte
    /// suffix. The terminal's own scrollback limits apply to this history.
    /// Neither OSC 52 nor replies to past terminal queries are replayed.
    pub(crate) fn snapshot(&self) -> Option<Vec<u8>> {
        let options = GhosttyFormatterTerminalOptions {
            size: size_of::<GhosttyFormatterTerminalOptions>(),
            emit: GHOSTTY_FORMATTER_FORMAT_VT,
            unwrap: false,
            trim: true,
            extra: GhosttyFormatterTerminalExtra {
                size: size_of::<GhosttyFormatterTerminalExtra>(),
                modes: true,
                scrolling_region: true,
                keyboard: true,
                screen: GhosttyFormatterScreenExtra {
                    size: size_of::<GhosttyFormatterScreenExtra>(),
                    cursor: true,
                    style: true,
                    charsets: true,
                    kitty_keyboard: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            selection: std::ptr::null(),
        };
        // SAFETY: the holder lock keeps the terminal alive and stationary.
        // Both formatter and output use Ghostty's default allocator.
        unsafe {
            let mut formatter = std::ptr::null_mut();
            if ghostty_formatter_terminal_new(std::ptr::null(), &mut formatter, self.term, options)
                != GHOSTTY_SUCCESS
            {
                return None;
            }
            let mut ptr = std::ptr::null_mut();
            let mut len = 0;
            let result =
                ghostty_formatter_format_alloc(formatter, std::ptr::null(), &mut ptr, &mut len);
            ghostty_formatter_free(formatter);
            if result != GHOSTTY_SUCCESS || ptr.is_null() {
                return None;
            }
            let output = std::slice::from_raw_parts(ptr, len).to_vec();
            ghostty_free(std::ptr::null(), ptr, len);
            Some(output)
        }
    }

    pub(crate) fn restore(&mut self, cols: u16, rows: u16, w: u16, h: u16, bytes: &[u8]) {
        let mut next = Self::new(cols, rows, self.theme.clone());
        next.resize(cols, rows, w.into(), h.into());
        next.write(bytes);
        next.take_replies();
        next.output_pending = self.output_pending;
        *self = next;
    }

    pub fn resize(&mut self, cols: u16, rows: u16, cell_w: u32, cell_h: u32) {
        if cols == 0 || rows == 0 {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.shared.size = GhosttySizeReportSize {
            rows,
            columns: cols,
            cell_width: cell_w.max(1),
            cell_height: cell_h.max(1),
        };
        unsafe { ghostty_terminal_resize(self.term, cols, rows, cell_w.max(1), cell_h.max(1)) };
    }

    /// Answers to the program's queries since the last call, to go straight
    /// back down its input.
    pub fn take_replies(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.shared.replies)
    }

    fn get_bool(&self, data: GhosttyTerminalData) -> bool {
        let mut v = false;
        unsafe { ghostty_terminal_get(self.term, data, &mut v as *mut _ as *mut c_void) };
        v
    }

    fn mode(&self, mode: GhosttyMode) -> bool {
        let mut cfg = GhosttyTerminalModeConfig { mode, value: false };
        unsafe {
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_MODE,
                &mut cfg as *mut _ as *mut c_void,
            )
        };
        cfg.value
    }

    /// The program asked for mouse reports (vim with `mouse=a`, htop, tmux).
    pub fn mouse_tracking(&self) -> bool {
        self.get_bool(GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING)
    }

    pub fn alt_screen(&self) -> bool {
        let mut screen: GhosttyTerminalScreen = GHOSTTY_TERMINAL_SCREEN_PRIMARY;
        unsafe {
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN,
                &mut screen as *mut _ as *mut c_void,
            )
        };
        screen == GHOSTTY_TERMINAL_SCREEN_ALTERNATE
    }

    pub fn bracketed_paste(&self) -> bool {
        self.mode(BRACKETED_PASTE)
    }

    pub(crate) fn prompt(&mut self) -> Prompt {
        // Tmux and editors take a paste too, but whoever draws a whole screen
        // is no shell that just started.
        if self.alt_screen() {
            return Prompt::Unknown;
        }
        // Shells switch this on to edit a line and off to run it. Nothing that
        // asks for a password does.
        if self.bracketed_paste() {
            return Prompt::Ready;
        }
        // Older ones never do, so there it takes a look at the line. Every
        // question of ssh's own ends in a colon or a question mark. A server
        // words its own as it likes.
        let line = self.frame().before_cursor().unwrap_or_default();
        let text = line.trim_end();
        let secret = ["password", "passcode", "passphrase"]
            .iter()
            .any(|word| text.to_lowercase().contains(word));
        if line.len() > text.len() + 1 {
            Prompt::Unknown
        } else if secret {
            Prompt::Question
        } else if text.ends_with(['$', '#', '%', '>', '❯']) {
            Prompt::Likely
        } else if text.ends_with([':', '?']) {
            Prompt::Question
        } else {
            Prompt::Unknown
        }
    }

    pub fn scroll_viewport(&mut self, delta: isize) {
        let mut s = GhosttyTerminalScrollViewport {
            tag: GHOSTTY_SCROLL_VIEWPORT_DELTA,
            ..Default::default()
        };
        s.value.delta = delta;
        unsafe { ghostty_terminal_scroll_viewport(self.term, s) };
    }

    pub fn scroll_to_bottom(&mut self) {
        let s = GhosttyTerminalScrollViewport {
            tag: GHOSTTY_SCROLL_VIEWPORT_BOTTOM,
            ..Default::default()
        };
        unsafe { ghostty_terminal_scroll_viewport(self.term, s) };
    }

    /// (rows of history and screen, the viewport's first row, rows shown).
    pub fn scrollbar(&self) -> (u64, u64, u64) {
        let mut sb = GhosttyTerminalScrollbar::default();
        unsafe {
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_SCROLLBAR,
                &mut sb as *mut _ as *mut c_void,
            )
        };
        (sb.total, sb.offset, sb.len)
    }

    /// The screen as it should be drawn now.
    pub fn frame(&mut self) -> Frame {
        unsafe {
            if let Some(since) = self.shared.held_since
                && since.elapsed() >= MAX_HOLD
            {
                let cfg = GhosttyTerminalModeConfig {
                    mode: SYNC_OUTPUT,
                    value: false,
                };
                ghostty_terminal_set(
                    self.term,
                    GHOSTTY_TERMINAL_OPT_MODE,
                    &cfg as *const _ as *const c_void,
                );
                self.shared.held_since = None;
            }
            let state = self.shared.state;
            if self.shared.held_since.is_none() {
                self.shared.capture(self.term);
            }
            let mut colors = GhosttyRenderStateColors {
                size: std::mem::size_of::<GhosttyRenderStateColors>(),
                ..Default::default()
            };
            ghostty_render_state_get(
                state,
                GHOSTTY_RENDER_STATE_DATA_COLORS,
                &mut colors as *mut _ as *mut c_void,
            );
            let fg_default = Rgb::from(colors.foreground);
            let bg_default = Rgb::from(colors.background);

            let mut rows = Vec::with_capacity(self.rows as usize);
            ghostty_render_state_get(
                state,
                GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
                &mut self.rows_it as *mut _ as *mut c_void,
            );
            while ghostty_render_state_row_iterator_next(self.rows_it) {
                let mut sel = GhosttyRenderStateRowSelection {
                    size: std::mem::size_of::<GhosttyRenderStateRowSelection>(),
                    ..Default::default()
                };
                let selected = ghostty_render_state_row_get(
                    self.rows_it,
                    GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION,
                    &mut sel as *mut _ as *mut c_void,
                ) == GHOSTTY_SUCCESS;
                ghostty_render_state_row_get(
                    self.rows_it,
                    GHOSTTY_RENDER_STATE_ROW_DATA_CELLS,
                    &mut self.cells as *mut _ as *mut c_void,
                );
                let mut row = Vec::with_capacity(self.cols as usize);
                let mut x: u16 = 0;
                while ghostty_render_state_row_cells_next(self.cells) {
                    row.push(
                        self.read_cell(fg_default, selected && x >= sel.start_x && x <= sel.end_x),
                    );
                    x += 1;
                }
                rows.push(row);
            }

            let mut cur = GhosttyRenderStateCursor {
                size: std::mem::size_of::<GhosttyRenderStateCursor>(),
                ..Default::default()
            };
            ghostty_render_state_get(
                state,
                GHOSTTY_RENDER_STATE_DATA_CURSOR,
                &mut cur as *mut _ as *mut c_void,
            );
            let cursor = (cur.visible && cur.viewport_has_value).then(|| Cursor {
                x: if cur.wide_tail {
                    cur.viewport_x.saturating_sub(1)
                } else {
                    cur.viewport_x
                },
                y: cur.viewport_y,
                shape: match cur.visual_style {
                    GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_BAR => CursorShape::Bar,
                    GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_UNDERLINE => CursorShape::Underline,
                    GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_BLOCK_HOLLOW => CursorShape::Hollow,
                    _ => CursorShape::Block,
                },
                color: if colors.cursor_has_value {
                    colors.cursor.into()
                } else {
                    fg_default
                },
            });
            ghostty_render_state_clean(state);
            self.highlight(&mut rows);
            Frame {
                rows,
                cursor,
                bg: bg_default,
            }
        }
    }

    unsafe fn read_cell(&mut self, fg_default: Rgb, selected: bool) -> Cell {
        unsafe {
            let c = self.cells;
            let mut raw: GhosttyCell = Default::default();
            ghostty_render_state_row_cells_get(
                c,
                GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW,
                &mut raw as *mut _ as *mut c_void,
            );
            let mut wide: GhosttyCellWide = GHOSTTY_CELL_WIDE_NARROW;
            ghostty_cell_get(
                raw,
                GHOSTTY_CELL_DATA_WIDE,
                &mut wide as *mut _ as *mut c_void,
            );
            let mut style = GhosttyStyle {
                size: std::mem::size_of::<GhosttyStyle>(),
                ..Default::default()
            };
            ghostty_render_state_row_cells_get(
                c,
                GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE,
                &mut style as *mut _ as *mut c_void,
            );

            let mut fg = GhosttyColorRgb::default();
            let mut fg = if ghostty_render_state_row_cells_get(
                c,
                GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR,
                &mut fg as *mut _ as *mut c_void,
            ) == GHOSTTY_SUCCESS
            {
                Rgb::from(fg)
            } else {
                fg_default
            };
            let mut bg = GhosttyColorRgb::default();
            let mut bg = (ghostty_render_state_row_cells_get(
                c,
                GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR,
                &mut bg as *mut _ as *mut c_void,
            ) == GHOSTTY_SUCCESS)
                .then(|| Rgb::from(bg));
            if style.inverse {
                let new_fg = bg.unwrap_or(self.theme.bg);
                bg = Some(fg);
                fg = new_fg;
            }
            let mut text = String::new();
            if wide != GHOSTTY_CELL_WIDE_SPACER_TAIL
                && wide != GHOSTTY_CELL_WIDE_SPACER_HEAD
                && !style.invisible
            {
                let mut len: u32 = 0;
                ghostty_render_state_row_cells_get(
                    c,
                    GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_LEN,
                    &mut len as *mut _ as *mut c_void,
                );
                if len > 0 {
                    let mut cps = vec![0u32; len as usize];
                    ghostty_render_state_row_cells_get(
                        c,
                        GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF,
                        cps.as_mut_ptr() as *mut c_void,
                    );
                    text = cps.into_iter().filter_map(char::from_u32).collect();
                }
            }
            Cell {
                text,
                fg,
                bg,
                bold: style.bold,
                italic: style.italic,
                faint: style.faint,
                underline: style.underline as GhosttySgrUnderline != GHOSTTY_SGR_UNDERLINE_NONE,
                strike: style.strikethrough,
                wide: wide == GHOSTTY_CELL_WIDE_WIDE,
                selected,
            }
        }
    }

    /// Encodes one key press with the program's current keyboard modes
    /// (cursor-key mode, kitty keyboard flags, modifyOtherKeys).
    ///
    /// `consumed`: the modifiers that went into making `text` (Shift for
    /// ":"). Without it the kitty protocol reports shift+; and Neovim never
    /// sees ":".
    pub fn encode_key(
        &mut self,
        key: GhosttyKey,
        mods: GhosttyMods,
        consumed: GhosttyMods,
        text: Option<&str>,
        unshifted: Option<char>,
        option_is_alt: bool,
    ) -> Vec<u8> {
        unsafe {
            ghostty_key_encoder_setopt_from_terminal(self.keys, self.term);
            let option: GhosttyOptionAsAlt = if option_is_alt {
                GHOSTTY_OPTION_AS_ALT_TRUE
            } else {
                GHOSTTY_OPTION_AS_ALT_FALSE
            };
            ghostty_key_encoder_setopt(
                self.keys,
                GHOSTTY_KEY_ENCODER_OPT_MACOS_OPTION_AS_ALT,
                &option as *const _ as *const c_void,
            );
            let e = self.key_event;
            ghostty_key_event_set_action(e, GHOSTTY_KEY_ACTION_PRESS);
            ghostty_key_event_set_key(e, key);
            ghostty_key_event_set_mods(e, mods);
            let printable =
                text.is_some_and(|t| !t.is_empty() && !t.chars().any(|c| c.is_control()));
            ghostty_key_event_set_consumed_mods(e, if printable { consumed } else { 0 });
            match text {
                Some(t) if printable => {
                    ghostty_key_event_set_utf8(e, t.as_ptr() as *const _, t.len())
                }
                _ => ghostty_key_event_set_utf8(e, std::ptr::null(), 0),
            }
            ghostty_key_event_set_unshifted_codepoint(e, unshifted.map_or(0, |c| c as u32));
            let mut buf = [0u8; 128];
            let mut len = 0usize;
            if ghostty_key_encoder_encode(
                self.keys,
                e,
                buf.as_mut_ptr() as *mut _,
                buf.len(),
                &mut len,
            ) != GHOSTTY_SUCCESS
            {
                return Vec::new();
            }
            buf[..len].to_vec()
        }
    }

    /// Encodes a mouse event for a program that tracks the mouse. `x`, `y`
    /// are pixels from the grid's top left; `size` is (columns, rows, cell
    /// width, cell height) in pixels.
    pub fn encode_mouse(
        &mut self,
        action: GhosttyMouseAction,
        button: Option<GhosttyMouseButton>,
        mods: GhosttyMods,
        (x, y): (f32, f32),
        size: (u32, u32, f32, f32),
        any_pressed: bool,
    ) -> Vec<u8> {
        // Ghostty takes whole-pixel cells. Rounding the cell alone let the
        // reported column run ahead of the pointer across a wide window, so
        // the position moves into a grid of whole cells instead.
        let (cols, rows, cw, ch) = size;
        let (cwi, chi) = (cw.round().max(1.0), ch.round().max(1.0));
        let (x, y) = (x / cw.max(1.0) * cwi, y / ch.max(1.0) * chi);
        unsafe {
            ghostty_mouse_encoder_setopt_from_terminal(self.mouse, self.term);
            let s = GhosttyMouseEncoderSize {
                size: std::mem::size_of::<GhosttyMouseEncoderSize>(),
                screen_width: cols * cwi as u32,
                screen_height: rows * chi as u32,
                cell_width: cwi as u32,
                cell_height: chi as u32,
                ..Default::default()
            };
            ghostty_mouse_encoder_setopt(
                self.mouse,
                GHOSTTY_MOUSE_ENCODER_OPT_SIZE,
                &s as *const _ as *const c_void,
            );
            ghostty_mouse_encoder_setopt(
                self.mouse,
                GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED,
                &any_pressed as *const _ as *const c_void,
            );
            let e = self.mouse_event;
            ghostty_mouse_event_set_action(e, action);
            match button {
                Some(b) => ghostty_mouse_event_set_button(e, b),
                None => ghostty_mouse_event_clear_button(e),
            }
            ghostty_mouse_event_set_mods(e, mods);
            ghostty_mouse_event_set_position(e, GhosttyMousePosition { x, y });
            let mut buf = [0u8; 64];
            let mut len = 0usize;
            if ghostty_mouse_encoder_encode(
                self.mouse,
                e,
                buf.as_mut_ptr() as *mut _,
                buf.len(),
                &mut len,
            ) != GHOSTTY_SUCCESS
                || len == 0
            {
                return Vec::new();
            }
            // A motion that lands in the cell it last reported says nothing new.
            if action == GHOSTTY_MOUSE_ACTION_MOTION && self.last_mouse_report == buf[..len] {
                return Vec::new();
            }
            let report = buf[..len].to_vec();
            self.last_mouse_report = report.clone();
            report
        }
    }

    /// What a paste of `text` sends: bracketed where the program asked for
    /// it, with the closing bracket taken out of the text so a paste cannot
    /// end the bracket early and type the rest as commands.
    pub fn paste_bytes(&self, text: &str) -> Vec<u8> {
        if self.bracketed_paste() {
            let clean = text.replace('\x1b', "");
            [b"\x1b[200~".as_slice(), clean.as_bytes(), b"\x1b[201~"].concat()
        } else {
            text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
        }
    }

    /// Focus in/out, for a program that asked to hear about it (mode 1004).
    pub fn focus_bytes(&self, gained: bool) -> Vec<u8> {
        if !self.mode(FOCUS_EVENTS) {
            return Vec::new();
        }
        let mut buf = [0u8; 8];
        let mut len = 0usize;
        let event = if gained {
            GHOSTTY_FOCUS_GAINED
        } else {
            GHOSTTY_FOCUS_LOST
        };
        if unsafe { ghostty_focus_encode(event, buf.as_mut_ptr() as *mut _, buf.len(), &mut len) }
            != GHOSTTY_SUCCESS
        {
            return Vec::new();
        }
        buf[..len].to_vec()
    }

    /// One step of a mouse selection, with Ghostty's own rules for a click,
    /// a double click (word), a triple click (line) and a drag.
    #[allow(clippy::too_many_arguments)]
    pub fn select(
        &mut self,
        step: Select,
        col: u16,
        row: u16,
        x: f32,
        y: f32,
        cell_w: f32,
        height: f32,
    ) {
        unsafe {
            let mut r = GhosttyGridRef {
                size: std::mem::size_of::<GhosttyGridRef>(),
                ..Default::default()
            };
            let mut p = GhosttyPoint {
                tag: GHOSTTY_POINT_TAG_VIEWPORT,
                ..Default::default()
            };
            p.value.coordinate = GhosttyPointCoordinate {
                x: col.min(self.cols.saturating_sub(1)),
                y: row.min(self.rows.saturating_sub(1)) as u32,
            };
            if ghostty_terminal_grid_ref(self.term, p, &mut r) != GHOSTTY_SUCCESS {
                return;
            }
            let pos = GhosttySurfacePosition {
                x: (x * SUBPIXEL) as f64,
                y: (y * SUBPIXEL) as f64,
            };
            let e = match step {
                Select::Press => self.press,
                Select::Drag => self.drag,
                Select::Release => self.release,
            };
            ghostty_selection_gesture_event_set(
                e,
                GHOSTTY_SELECTION_GESTURE_EVENT_OPT_REF,
                &r as *const _ as *const c_void,
            );
            ghostty_selection_gesture_event_set(
                e,
                GHOSTTY_SELECTION_GESTURE_EVENT_OPT_POSITION,
                &pos as *const _ as *const c_void,
            );
            match step {
                Select::Press => {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_nanos() as u64)
                        .unwrap_or(0);
                    // GPUI doesn't expose the platform's double-click interval.
                    let interval = 500_000_000u64;
                    let distance = f64::from(4.0 * SUBPIXEL);
                    ghostty_selection_gesture_event_set(
                        e,
                        GHOSTTY_SELECTION_GESTURE_EVENT_OPT_TIME_NS,
                        &now as *const _ as *const c_void,
                    );
                    ghostty_selection_gesture_event_set(
                        e,
                        GHOSTTY_SELECTION_GESTURE_EVENT_OPT_REPEAT_INTERVAL_NS,
                        &interval as *const _ as *const c_void,
                    );
                    ghostty_selection_gesture_event_set(
                        e,
                        GHOSTTY_SELECTION_GESTURE_EVENT_OPT_REPEAT_DISTANCE,
                        &distance as *const _ as *const c_void,
                    );
                }
                Select::Drag => {
                    let g = GhosttySelectionGestureGeometry {
                        columns: self.cols as u32,
                        cell_width: (cell_w.max(1.0) * SUBPIXEL).round() as u32,
                        padding_left: 0,
                        screen_height: (height.max(1.0) * SUBPIXEL).round() as u32,
                    };
                    ghostty_selection_gesture_event_set(
                        e,
                        GHOSTTY_SELECTION_GESTURE_EVENT_OPT_GEOMETRY,
                        &g as *const _ as *const c_void,
                    );
                }
                Select::Release => {}
            }
            let mut sel = GhosttySelection {
                size: std::mem::size_of::<GhosttySelection>(),
                ..Default::default()
            };
            match ghostty_selection_gesture_event(self.gesture, self.term, e, &mut sel) {
                GHOSTTY_SUCCESS => {
                    ghostty_terminal_set(
                        self.term,
                        GHOSTTY_TERMINAL_OPT_SELECTION,
                        &sel as *const _ as *const c_void,
                    );
                }
                _ if matches!(step, Select::Press) => self.clear_selection(),
                _ => {}
            }
        }
    }

    pub fn clear_selection(&mut self) {
        unsafe {
            ghostty_terminal_set(self.term, GHOSTTY_TERMINAL_OPT_SELECTION, std::ptr::null())
        };
    }

    /// The selected text, soft-wrapped lines joined back together.
    pub fn selection_text(&self) -> Option<String> {
        unsafe {
            let opts = GhosttyTerminalSelectionFormatOptions {
                size: std::mem::size_of::<GhosttyTerminalSelectionFormatOptions>(),
                emit: GHOSTTY_FORMATTER_FORMAT_PLAIN,
                unwrap: true,
                trim: true,
                ..Default::default()
            };
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut len = 0usize;
            if ghostty_terminal_selection_format_alloc(
                self.term,
                std::ptr::null(),
                opts,
                &mut ptr,
                &mut len,
            ) != GHOSTTY_SUCCESS
                || ptr.is_null()
            {
                return None;
            }
            let text = String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned();
            ghostty_free(std::ptr::null(), ptr, len);
            (!text.is_empty()).then_some(text)
        }
    }
}

impl Drop for Vt {
    fn drop(&mut self) {
        unsafe {
            ghostty_search_free(self.search);
            ghostty_selection_gesture_event_free(self.press);
            ghostty_selection_gesture_event_free(self.drag);
            ghostty_selection_gesture_event_free(self.release);
            ghostty_selection_gesture_free(self.gesture, self.term);
            ghostty_mouse_event_free(self.mouse_event);
            ghostty_mouse_encoder_free(self.mouse);
            ghostty_key_event_free(self.key_event);
            ghostty_key_encoder_free(self.keys);
            ghostty_render_state_row_cells_free(self.cells);
            ghostty_render_state_row_iterator_free(self.rows_it);
            ghostty_terminal_free(self.term);
            ghostty_render_state_free(self.shared.state);
        }
    }
}

/// libghostty's key for GPUI's key name, whether the name already implies
/// Shift (":" is shift+;), and the unshifted character for printable keys.
pub fn map_key(key: &str) -> Option<(GhosttyKey, bool, Option<char>)> {
    const SHIFTED: &[(char, char)] = &[
        ('~', '`'),
        ('!', '1'),
        ('@', '2'),
        ('#', '3'),
        ('$', '4'),
        ('%', '5'),
        ('^', '6'),
        ('&', '7'),
        ('*', '8'),
        ('(', '9'),
        (')', '0'),
        ('_', '-'),
        ('+', '='),
        ('{', '['),
        ('}', ']'),
        ('|', '\\'),
        (':', ';'),
        ('"', '\''),
        ('<', ','),
        ('>', '.'),
        ('?', '/'),
    ];
    let named = match key {
        "enter" => GHOSTTY_KEY_ENTER,
        "tab" => GHOSTTY_KEY_TAB,
        "escape" => GHOSTTY_KEY_ESCAPE,
        "backspace" => GHOSTTY_KEY_BACKSPACE,
        "space" => return Some((GHOSTTY_KEY_SPACE, false, Some(' '))),
        "delete" => GHOSTTY_KEY_DELETE,
        "insert" => GHOSTTY_KEY_INSERT,
        "home" => GHOSTTY_KEY_HOME,
        "end" => GHOSTTY_KEY_END,
        "pageup" => GHOSTTY_KEY_PAGE_UP,
        "pagedown" => GHOSTTY_KEY_PAGE_DOWN,
        "up" => GHOSTTY_KEY_ARROW_UP,
        "down" => GHOSTTY_KEY_ARROW_DOWN,
        "left" => GHOSTTY_KEY_ARROW_LEFT,
        "right" => GHOSTTY_KEY_ARROW_RIGHT,
        _ => GHOSTTY_KEY_UNIDENTIFIED,
    };
    if named != GHOSTTY_KEY_UNIDENTIFIED {
        return Some((named, false, None));
    }
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok())
        && (1..=12).contains(&n)
    {
        return Some((GHOSTTY_KEY_F1 + (n - 1) as GhosttyKey, false, None));
    }
    let mut chars = key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    let (base, shifted) = match SHIFTED.iter().find(|(s, _)| *s == c) {
        Some((_, b)) => (*b, true),
        None => (c, false),
    };
    let code = match base {
        'a'..='z' => GHOSTTY_KEY_A + (base as u8 - b'a') as GhosttyKey,
        '0'..='9' => GHOSTTY_KEY_DIGIT_0 + (base as u8 - b'0') as GhosttyKey,
        '`' => GHOSTTY_KEY_BACKQUOTE,
        '\\' => GHOSTTY_KEY_BACKSLASH,
        '[' => GHOSTTY_KEY_BRACKET_LEFT,
        ']' => GHOSTTY_KEY_BRACKET_RIGHT,
        ',' => GHOSTTY_KEY_COMMA,
        '=' => GHOSTTY_KEY_EQUAL,
        '-' => GHOSTTY_KEY_MINUS,
        '.' => GHOSTTY_KEY_PERIOD,
        '\'' => GHOSTTY_KEY_QUOTE,
        ';' => GHOSTTY_KEY_SEMICOLON,
        '/' => GHOSTTY_KEY_SLASH,
        _ => GHOSTTY_KEY_UNIDENTIFIED,
    };
    Some((code, shifted, Some(base)))
}

/// libghostty's modifier bits for GPUI's modifiers.
pub fn mods(shift: bool, control: bool, alt: bool, platform: bool) -> GhosttyMods {
    let mut m: GhosttyMods = 0;
    if shift {
        m |= GHOSTTY_MODS_SHIFT as GhosttyMods;
    }
    if control {
        m |= GHOSTTY_MODS_CTRL as GhosttyMods;
    }
    if alt {
        m |= GHOSTTY_MODS_ALT as GhosttyMods;
    }
    if platform {
        m |= GHOSTTY_MODS_SUPER as GhosttyMods;
    }
    m
}

/// Re-exports the handful of libghostty constants the view needs, so it
/// does not reach into the generated bindings itself.
pub mod keys {
    pub use ghostty_sys::{
        GHOSTTY_KEY_ARROW_DOWN, GHOSTTY_KEY_ARROW_UP, GHOSTTY_MOUSE_ACTION_MOTION,
        GHOSTTY_MOUSE_ACTION_PRESS, GHOSTTY_MOUSE_ACTION_RELEASE, GHOSTTY_MOUSE_BUTTON_FIVE,
        GHOSTTY_MOUSE_BUTTON_FOUR, GHOSTTY_MOUSE_BUTTON_LEFT, GHOSTTY_MOUSE_BUTTON_MIDDLE,
        GHOSTTY_MOUSE_BUTTON_RIGHT, GhosttyMouseButton,
    };
}
