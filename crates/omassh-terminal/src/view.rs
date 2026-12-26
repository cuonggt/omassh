//! GPUI holds a rendering copy of a persistent terminal or a local PTY for
//! standalone use. Only the process owning the PTY answers terminal queries.
//!
//! Input takes two roads on purpose. Keys that mean something to the
//! terminal and not to text — Enter, arrows, Escape, F-keys, anything with
//! Control, Option when it is set to be Alt — are encoded here through
//! libghostty's encoder, which knows the program's keyboard modes. Plain
//! typing is left alone so the platform's text input delivers it: that is
//! the only road a Vietnamese, Japanese or Chinese input method can compose
//! on, and the one dead keys (Option-e, e → é) arrive by.

mod at_login;

use crate::holder::{Endpoint, Link, Reader, Size, State};
use crate::pty::Pty;
use crate::sprites::{self, Sprite};
use crate::vt::{self, Cell, CursorShape, Frame, Rgb, Select, Theme, Vt};
use crate::{Direction, FindStatus};
use gpui::*;
use std::io::Read;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};
use std::{ffi::OsString, path::Path};

pub use at_login::{AtLogin, LoginChanged};

actions!(terminal, [Copy, Paste]);

/// Call it once, before the first terminal opens.
pub fn init(cx: &mut App) {
    crate::fonts::choose(cx);
    let (copy, paste) = if cfg!(target_os = "macos") {
        ("cmd-c", "cmd-v")
    } else {
        ("ctrl-shift-c", "ctrl-shift-v")
    };
    cx.bind_keys([
        KeyBinding::new(copy, Copy, Some("Terminal")),
        KeyBinding::new(paste, Paste, Some("Terminal")),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exit(pub Option<u32>);
impl EventEmitter<Exit> for TerminalView {}
impl EventEmitter<State> for TerminalView {}
impl EventEmitter<FindStatus> for TerminalView {}
pub struct Output;
impl EventEmitter<Output> for TerminalView {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CellMetrics {
    width: Pixels,
    height: Pixels,
}

/// libghostty's terminal keeps no thread of its own and takes no locks of
/// its own: the reading thread parses into it and the UI thread reads frames
/// and encodes input from it, one at a time, under the mutex this lives in.
/// That split is the throughput fix. Parsed on the UI thread, a 50 MB `cat`
/// left GPUI 15 frames in 1.8 seconds; parsed where it is read, the UI only
/// ever waits for one chunk.
// SAFETY: all handles and callback data are owned by Vt. Ghostty invokes
// callbacks synchronously and permits access from one thread at a time.
// The only shared handle is Arc<Mutex<Vt>>, never a bare C pointer.
unsafe impl Send for Vt {}

enum Source {
    Local(Pty, Box<dyn Read + Send>),
    Held(Link, Reader),
}

pub struct TerminalView {
    vt: Arc<Mutex<Vt>>,
    pty: Option<Pty>,
    link: Option<Link>,
    pub state: State,
    pub find_status: FindStatus,
    needle: String,
    find_task: Option<Task<()>>,
    at_login: Option<AtLogin>,
    focus: FocusHandle,
    theme: Theme,
    font_size: Pixels,
    option_is_alt: bool,
    told: (u16, u16),
    cell: CellMetrics,
    origin: Point<Pixels>,
    cursor_bounds: Option<Bounds<Pixels>>,
    marked: Option<String>,
    pressed: Option<MouseButton>,
    scroll_remainder: f32,
    was_focused: bool,
    pub exit: Option<Exit>,
    _reader: Task<()>,
    _quit: Subscription,
}

/// What a key press sends, or nothing if it is plain text. That comes from the
/// platform's text input.
pub(crate) fn press(vt: &mut Vt, k: &Keystroke, option_is_alt: bool) -> Vec<u8> {
    const MAC: bool = cfg!(target_os = "macos");
    let m = &k.modifiers;
    let named = matches!(
        k.key.as_str(),
        "enter"
            | "tab"
            | "escape"
            | "backspace"
            | "delete"
            | "insert"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "up"
            | "down"
            | "left"
            | "right"
    ) || k
        .key
        .strip_prefix('f')
        .is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)));
    let meta = m.alt && (!MAC || option_is_alt);
    if !(named || m.control || meta) {
        return vec![];
    }
    // Terminal and the others on a Mac send these for a word back and a word
    // on. Zsh knows them there, and not what the arrow itself would send.
    if MAC && m.alt && !m.control && !m.shift {
        match k.key.as_str() {
            "left" => return b"\x1bb".into(),
            "right" => return b"\x1bf".into(),
            _ => (),
        }
    }
    let Some((key, shifted, unshifted)) = vt::map_key(&k.key) else {
        return vec![];
    };
    let mods = vt::mods(m.shift || shifted, m.control, m.alt, false);
    let text = if k.key == "space" {
        Some(" ".to_owned())
    } else if MAC && meta && !named && !m.control {
        // Option has already made a character of its own out of this key.
        Some(if m.shift {
            k.key.to_uppercase()
        } else {
            k.key.clone()
        })
    } else {
        k.key_char.clone()
    };
    let consumed = if m.shift || shifted {
        vt::mods(true, false, false, false)
    } else {
        0
    };
    vt.encode_key(
        key,
        mods,
        consumed,
        text.as_deref(),
        unshifted,
        option_is_alt,
    )
}

impl TerminalView {
    pub fn open(
        program: &Path,
        args: &[OsString],
        password: Option<crate::askpass::Password>,
        theme: Theme,
        font_size: u8,
        cx: &mut App,
    ) -> anyhow::Result<Entity<Self>> {
        let (pty, reader) = Pty::spawn(program, args, password, 80, 24)?;
        Self::start(Source::Local(pty, reader), theme, font_size, cx)
    }

    pub fn attach(
        profile: &Path,
        endpoint: Endpoint,
        starting: bool,
        theme: Theme,
        font_size: u8,
        cx: &mut App,
    ) -> anyhow::Result<Entity<Self>> {
        let (link, reader) = Link::new(profile.to_owned(), endpoint, starting);
        Self::start(Source::Held(link, reader), theme, font_size, cx)
    }

    fn start(
        source: Source,
        theme: Theme,
        font_size: u8,
        cx: &mut App,
    ) -> anyhow::Result<Entity<Self>> {
        let vt = Arc::new(Mutex::new(Vt::new(80, 24, theme.clone())));
        let parser = vt.clone();
        let (ping, pinged) = async_channel::bounded::<State>(1);
        let (pty, link, state) = match source {
            Source::Local(pty, mut reader) => {
                let replies = pty.input.clone();
                std::thread::Builder::new()
                    .name("ssh-parse".into())
                    .spawn(move || {
                        let mut buf = vec![0; 64 * 1024];
                        loop {
                            let n = match reader.read(&mut buf) {
                                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                                Ok(0) | Err(_) => break,
                                Ok(n) => n,
                            };
                            let answer = {
                                let mut vt = parser.lock().unwrap();
                                vt.write(&buf[..n]);
                                vt.take_replies()
                            };
                            if !answer.is_empty() {
                                let _ = replies.try_send(answer);
                            }
                            let _ = ping.try_send(State::Live);
                        }
                    })?;
                (Some(pty), None, State::Live)
            }
            Source::Held(link, reader) => {
                std::thread::Builder::new()
                    .name("session-screen".into())
                    .spawn(move || {
                        let state = reader.run(parser, ping.clone());
                        let _ = ping.send_blocking(state);
                    })?;
                (None, Some(link), State::Attaching)
            }
        };
        Ok(cx.new(|cx: &mut Context<Self>| {
            let task = cx.spawn(async move |this, cx| {
                while let Ok(update) = pinged.recv().await {
                    if this
                        .update(cx, |s, cx| {
                            if std::mem::take(&mut s.vt().output_pending) {
                                cx.emit(Output);
                            }
                            if !s.needle.is_empty() && s.find_task.is_none() {
                                s.advance_search(None, cx);
                            }
                            if s.state != update {
                                s.state = update;
                                cx.emit(update);
                                if update != State::Live {
                                    s.link.take();
                                    let exit = Exit(if let State::Ended(code) = update {
                                        code
                                    } else {
                                        None
                                    });
                                    s.exit = Some(exit);
                                    cx.emit(exit);
                                }
                            }
                            s.look_for_prompt(cx);
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                let Ok(Some(pty)) = this.update(cx, |s, _| s.pty.take()) else {
                    return;
                };
                let exit = Exit(cx.background_spawn(async move { pty.wait() }).await);
                let _ = this.update(cx, |s, cx| {
                    s.state = State::Ended(exit.0);
                    s.exit = Some(exit);
                    s.look_for_prompt(cx);
                    cx.emit(exit);
                    cx.notify();
                });
            });
            Self {
                vt,
                pty,
                link,
                state,
                needle: String::new(),
                find_task: None,
                at_login: None,
                find_status: Default::default(),
                focus: cx.focus_handle(),
                theme,
                font_size: px(font_size as f32),
                option_is_alt: false,
                told: (0, 0),
                cell: CellMetrics {
                    width: px(8.),
                    height: px(16.),
                },
                origin: Point::default(),
                cursor_bounds: None,
                marked: None,
                pressed: None,
                scroll_remainder: 0.,
                was_focused: false,
                exit: None,
                _reader: task,
                _quit: cx.on_app_quit(|view, _| {
                    view.stop();
                    std::future::ready(())
                }),
            }
        }))
    }

    // Dropping the transport detaches a held terminal. Termination goes
    // through the separate, acknowledged End session request.
    pub fn stop(&mut self) {
        self.link.take();
        self.pty.take();
    }

    pub fn find(&mut self, needle: &str, step: Option<Direction>, cx: &mut Context<Self>) {
        self.find_task.take();
        self.needle = needle.to_owned();
        self.advance_search(step, cx);
    }

    fn advance_search(&mut self, step: Option<Direction>, cx: &mut Context<Self>) {
        let status = self.vt().find(&self.needle, step);
        if self.find_status != status {
            self.find_status = status;
            cx.emit(status);
        }
        if status.pending {
            self.find_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(8))
                    .await;
                let _ = this.update(cx, |s, cx| {
                    s.find_task.take();
                    s.advance_search(step, cx);
                });
            }));
        }
        cx.notify();
    }

    pub fn visible_text(&self) -> String {
        self.vt().frame().text()
    }

    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn configure(&mut self, theme: Theme, size: u8, cx: &mut Context<Self>) {
        if theme != self.theme {
            if let Some(link) = &self.link {
                link.theme(&theme);
            }
            self.vt().set_theme(theme.clone());
            self.theme = theme;
        }
        self.font_size = px(size as f32);
        cx.notify();
    }

    /// Elsewhere Alt is Alt, whatever settings brought over from a Mac say.
    pub fn use_option_as_alt(&mut self, on: bool) {
        self.option_is_alt = on && cfg!(target_os = "macos");
    }

    fn vt(&self) -> MutexGuard<'_, Vt> {
        self.vt.lock().unwrap()
    }

    fn write(&self, bytes: &[u8]) {
        if self.state == State::Live {
            if let Some(pty) = &self.pty {
                let _ = pty.write(bytes);
            }
            if let Some(link) = &self.link {
                let _ = link.write(bytes);
            }
        }
    }

    pub fn input(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if self.state != State::Live || bytes.is_empty() {
            return;
        }
        self.keys_before_login_snippet(bytes, cx);
        self.vt().scroll_to_bottom();
        self.vt().clear_selection();
        if self.pty.as_ref().is_some_and(|p| !p.write(bytes))
            || self.link.as_ref().is_some_and(|p| !p.write(bytes))
        {
            // Don't silently splice commands when the remote stops reading.
            self.stop();
            self.state = State::Unavailable;
            cx.emit(self.state);
            self.exit = Some(Exit(None));
            cx.emit(Exit(None));
        }
        cx.notify();
    }

    fn font(&self, bold: bool, italic: bool) -> Font {
        let mut f = font(crate::mono());
        // Ligatures off: `->` as one glyph misplaces the cell grid.
        f.features = FontFeatures(Arc::new(vec![("calt".into(), 0), ("liga".into(), 0)]));
        f.weight = if bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        };
        f.style = if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        };
        f
    }

    fn metrics(&self, window: &Window) -> CellMetrics {
        let ts = window.text_system();
        let id = ts.resolve_font(&self.font(false, false));
        let size = self.font_size;
        let width = ts
            .advance(id, size, 'M')
            .map(|s| s.width)
            .unwrap_or(size * 0.6);
        let ascent = f32::from(ts.ascent(id, size));
        let descent = f32::from(ts.descent(id, size)).abs();
        let scale = window.scale_factor();
        // Whole device pixels, so cells side by side meet without seams.
        let snap = |v: f32| (v * scale).round().max(1.) / scale;
        // A font that reports no metrics (GPUI's test text system) still
        // gets a grid of sensible proportions.
        let em = f32::from(size);
        let width = if f32::from(width) < em * 0.3 {
            em * 0.6
        } else {
            f32::from(width)
        };
        let line = if ascent + descent < em * 0.8 {
            em * 1.2
        } else {
            (ascent + descent) * 1.2
        };
        CellMetrics {
            width: px(snap(width)),
            height: px(snap(line)),
        }
    }

    /// Pixels from the grid's top left to a cell, clamped to the grid.
    fn cell_at(&self, position: Point<Pixels>) -> (u16, u16, f32, f32) {
        let x = f32::from(position.x - self.origin.x).max(0.);
        let y = f32::from(position.y - self.origin.y).max(0.);
        let col = ((x / f32::from(self.cell.width)) as u16).min(self.vt().cols.saturating_sub(1));
        let row = ((y / f32::from(self.cell.height)) as u16).min(self.vt().rows.saturating_sub(1));
        (col, row, x, y)
    }

    fn grid_size(&self) -> (u32, u32, f32, f32) {
        let vt = self.vt();
        (
            vt.cols as u32,
            vt.rows as u32,
            f32::from(self.cell.width),
            f32::from(self.cell.height),
        )
    }

    // ---- keys ----

    fn key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = &k.modifiers;
        // Cmd is the app's; a composing input method owns the keyboard. So
        // does AltGr on Windows, which looks like Ctrl+Alt but types an `@`.
        if m.platform
            || self.marked.is_some()
            || ev.prefer_character_input
            || (m.control && k.key == "tab")
            // Windows closes a window with one and opens its menu with the other.
            || (cfg!(windows) && m.alt && !m.control && matches!(k.key.as_str(), "f4" | "space"))
            || (!cfg!(target_os = "macos")
                && m.control
                && (m.shift || k.key == "," || k.key.parse::<u8>().is_ok()))
        {
            return;
        }
        let option_is_alt = self.option_is_alt;
        let bytes = press(&mut self.vt(), k, option_is_alt);
        if !bytes.is_empty() {
            self.input(&bytes, cx);
            cx.stop_propagation();
            _window.prevent_default();
        }
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.vt().selection_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Never send a submit key. Without bracketed paste a line break or
    /// tab could execute a command or trigger shell completion.
    pub fn paste_snippet(
        &mut self,
        script: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.state != State::Live {
            return Err("Select a live terminal first.");
        }
        let text = script.trim_end_matches(['\r', '\n']);
        if text.is_empty()
            || text.len() > 1024 * 1024
            || text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err("Check the snippet text before pasting.");
        }
        let bytes = {
            let vt = self.vt();
            if text.contains(['\t', '\n']) && !vt.bracketed_paste() {
                return Err("This terminal needs bracketed paste for multiple lines or tabs.");
            }
            vt.paste_bytes(text)
        };
        self.input(&bytes, cx);
        if self.state != State::Live {
            return Err("The terminal did not accept the paste.");
        }
        Ok(())
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let item = cx.read_from_clipboard();
        self.paste_item(item, window, cx);
    }

    fn paste_item(
        &mut self,
        item: Option<ClipboardItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(text) = item.and_then(|item| item.text()) {
            if text.len() > 1024 * 1024 {
                window.play_system_bell();
                return;
            }
            let bytes = self.vt().paste_bytes(&text);
            self.input(&bytes, cx);
        }
    }

    /// Linux keeps whatever was selected last, in any program, apart from the
    /// clipboard. The middle button pastes it.
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn share_selection(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.vt().selection_text() {
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn paste_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let item = cx.read_from_primary();
        self.paste_item(item, window, cx);
    }

    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    fn share_selection(&self, _: &mut Context<Self>) {}

    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    fn paste_selection(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    // ---- mouse ----

    fn ghostty_button(button: MouseButton) -> Option<vt::keys::GhosttyMouseButton> {
        use vt::keys::*;
        match button {
            MouseButton::Left => Some(GHOSTTY_MOUSE_BUTTON_LEFT),
            MouseButton::Right => Some(GHOSTTY_MOUSE_BUTTON_RIGHT),
            MouseButton::Middle => Some(GHOSTTY_MOUSE_BUTTON_MIDDLE),
            _ => None,
        }
    }

    /// The program gets the mouse when it asked for it, unless Shift is held:
    /// Shift is how you select text over vim or htop, as in every terminal.
    fn program_has_mouse(&self, m: &Modifiers) -> bool {
        self.vt().mouse_tracking() && !m.shift
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.button == MouseButton::Left {
            window.focus(&self.focus, cx);
        }
        self.pressed = Some(ev.button);
        let (col, row, x, y) = self.cell_at(ev.position);
        if self.program_has_mouse(&ev.modifiers) {
            let m = vt::mods(
                ev.modifiers.shift,
                ev.modifiers.control,
                ev.modifiers.alt,
                ev.modifiers.platform,
            );
            let size = self.grid_size();
            let bytes = self.vt().encode_mouse(
                vt::keys::GHOSTTY_MOUSE_ACTION_PRESS,
                Self::ghostty_button(ev.button),
                m,
                (x, y),
                size,
                true,
            );
            self.write(&bytes);
        } else if ev.button == MouseButton::Left {
            let (cw, ch) = (
                f32::from(self.cell.width),
                f32::from(self.cell.height) * self.vt().rows as f32,
            );
            self.vt().select(Select::Press, col, row, x, y, cw, ch);
            cx.notify();
        } else if ev.button == MouseButton::Middle {
            self.paste_selection(window, cx);
        }
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let (col, row, x, y) = self.cell_at(ev.position);
        if self.program_has_mouse(&ev.modifiers) {
            let m = vt::mods(
                ev.modifiers.shift,
                ev.modifiers.control,
                ev.modifiers.alt,
                ev.modifiers.platform,
            );
            let size = self.grid_size();
            let button = ev.pressed_button.and_then(Self::ghostty_button);
            let bytes = self.vt().encode_mouse(
                vt::keys::GHOSTTY_MOUSE_ACTION_MOTION,
                button,
                m,
                (x, y),
                size,
                ev.pressed_button.is_some(),
            );
            self.write(&bytes);
        } else if ev.pressed_button == Some(MouseButton::Left)
            && self.pressed == Some(MouseButton::Left)
        {
            let (cw, ch) = (
                f32::from(self.cell.width),
                f32::from(self.cell.height) * self.vt().rows as f32,
            );
            self.vt().select(Select::Drag, col, row, x, y, cw, ch);
            cx.notify();
        }
    }

    fn mouse_up(&mut self, ev: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.pressed = None;
        let (col, row, x, y) = self.cell_at(ev.position);
        if self.program_has_mouse(&ev.modifiers) {
            let m = vt::mods(
                ev.modifiers.shift,
                ev.modifiers.control,
                ev.modifiers.alt,
                ev.modifiers.platform,
            );
            let size = self.grid_size();
            let bytes = self.vt().encode_mouse(
                vt::keys::GHOSTTY_MOUSE_ACTION_RELEASE,
                Self::ghostty_button(ev.button),
                m,
                (x, y),
                size,
                false,
            );
            self.write(&bytes);
        } else if ev.button == MouseButton::Left {
            let (cw, ch) = (
                f32::from(self.cell.width),
                f32::from(self.cell.height) * self.vt().rows as f32,
            );
            self.vt().select(Select::Release, col, row, x, y, cw, ch);
            self.share_selection(cx);
            cx.notify();
        }
    }

    /// A selection dragged past the edge ends there too.
    fn mouse_up_out(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.pressed == Some(ev.button) {
            self.mouse_up(ev, window, cx);
        }
    }

    /// The wheel: the program's if it tracks the mouse, arrow keys for a
    /// full-screen program that doesn't (less, man), else the scrollback.
    fn scroll(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let lines = match ev.delta {
            ScrollDelta::Lines(p) => p.y,
            ScrollDelta::Pixels(p) => f32::from(p.y) / f32::from(self.cell.height),
        } + self.scroll_remainder;
        let whole = lines.trunc();
        self.scroll_remainder = lines - whole;
        let n = whole.abs() as usize;
        if n == 0 {
            return;
        }
        let up = whole > 0.;
        if self.program_has_mouse(&ev.modifiers) {
            use vt::keys::*;
            let (_, _, x, y) = self.cell_at(ev.position);
            let size = self.grid_size();
            let button = if up {
                GHOSTTY_MOUSE_BUTTON_FOUR
            } else {
                GHOSTTY_MOUSE_BUTTON_FIVE
            };
            let mut out = Vec::new();
            for _ in 0..n.min(10) {
                out.extend(self.vt().encode_mouse(
                    GHOSTTY_MOUSE_ACTION_PRESS,
                    Some(button),
                    0,
                    (x, y),
                    size,
                    false,
                ));
            }
            self.write(&out);
        } else if self.vt().alt_screen() {
            let key = if up {
                vt::keys::GHOSTTY_KEY_ARROW_UP
            } else {
                vt::keys::GHOSTTY_KEY_ARROW_DOWN
            };
            let mut out = Vec::new();
            for _ in 0..n.min(10) {
                out.extend(self.vt().encode_key(key, 0, 0, None, None, false));
            }
            self.write(&out);
        } else {
            self.vt()
                .scroll_viewport(if up { -(n as isize) } else { n as isize });
            cx.notify();
        }
    }

    // ---- layout ----

    /// Sizes the grid to `bounds`, telling the program when that changes,
    /// and shapes what this frame will draw.
    fn prepare(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Prepared {
        let cell = self.metrics(window);
        let pad = px(12.);
        let inner = size(bounds.size.width - pad * 2., bounds.size.height - pad * 2.);
        let cols = ((f32::from(inner.width) / f32::from(cell.width)).floor() as u16).max(2);
        let rows = ((f32::from(inner.height) / f32::from(cell.height)).floor() as u16).max(1);
        let scale = window.scale_factor();
        if (cols, rows) != self.told || cell != self.cell {
            let (cw, ch) = (
                (f32::from(cell.width) * scale).round() as u32,
                (f32::from(cell.height) * scale).round() as u32,
            );
            if let Some(link) = &self.link {
                // The holder orders resize acknowledgements against output.
                // Resizing this mirror early could reflow a partial frame.
                if link.resize(Size(cols, rows, cw as u16, ch as u16)) {
                    self.told = (cols, rows);
                }
            } else {
                self.vt().resize(cols, rows, cw, ch);
                if let Some(pty) = &self.pty {
                    pty.resize(cols, rows, cw as u16, ch as u16);
                }
                self.told = (cols, rows);
            }
        }
        self.cell = cell;
        // Rows rarely fill the height exactly: what's left goes above and below.
        let spare = f32::from(inner.height) - f32::from(cell.height) * rows as f32;
        let snap = |v: f32| (v * scale).round() / scale;
        self.origin = point(
            px(snap(f32::from(bounds.origin.x + pad))),
            px(snap(
                f32::from(bounds.origin.y + pad) + (spare / 2.).floor(),
            )),
        );

        let focused = self.focus.is_focused(window);
        if focused != self.was_focused {
            self.was_focused = focused;
            let bytes = self.vt().focus_bytes(focused);
            self.write(&bytes);
        }

        let frame = self.vt().frame();
        let mut runs = Vec::new();
        let mut sprites = Vec::new();
        for (y, row) in frame.rows.iter().enumerate() {
            self.shape_row(y, row, window, &mut runs, &mut sprites);
        }
        let cursor = frame.cursor.map(|c| {
            let at = self.origin + point(cell.width * c.x as f32, cell.height * c.y as f32);
            let wide = frame
                .rows
                .get(c.y as usize)
                .and_then(|r| r.get(c.x as usize))
                .is_some_and(|cell| cell.wide);
            let b = Bounds::new(
                at,
                size(if wide { cell.width * 2. } else { cell.width }, cell.height),
            );
            let glyph = frame
                .rows
                .get(c.y as usize)
                .and_then(|r| r.get(c.x as usize))
                .filter(|c| !c.text.is_empty())
                .map(|cell| {
                    let style = self.font(cell.bold, cell.italic);
                    let run = TextRun {
                        len: cell.text.len(),
                        font: style,
                        color: color(self.theme.bg),
                        ..Default::default()
                    };
                    window.text_system().shape_line(
                        cell.text.clone().into(),
                        self.font_size,
                        &[run],
                        None,
                    )
                });
            (b, c, glyph)
        });
        self.cursor_bounds = cursor.as_ref().map(|(b, _, _)| *b);
        let marked = self.marked.clone().filter(|m| !m.is_empty()).map(|text| {
            let run = TextRun {
                len: text.len(),
                font: self.font(false, false),
                color: color(self.theme.fg),
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(color(self.theme.fg)),
                    wavy: false,
                }),
                ..Default::default()
            };
            window
                .text_system()
                .shape_line(text.into(), self.font_size, &[run], None)
        });
        let scrollbar = {
            let (total, offset, len) = self.vt().scrollbar();
            (total > len && offset + len < total).then(|| {
                let track = bounds.size.height - pad * 2.;
                let h = (track * (len as f32 / total as f32)).max(px(12.));
                let y = (track - h) * (offset as f32 / (total - len) as f32);
                Bounds::new(
                    point(
                        bounds.origin.x + bounds.size.width - px(5.),
                        bounds.origin.y + pad + y,
                    ),
                    size(px(3.), h),
                )
            })
        };
        let _ = cx;
        Prepared {
            frame,
            cell,
            origin: self.origin,
            bounds,
            runs,
            sprites,
            cursor,
            focused,
            marked,
            scrollbar,
            theme: self.theme.clone(),
        }
    }

    /// One row's text as few shaped lines as its styles allow. Cells in a
    /// run are forced onto the grid (`force_width`), so a font whose advance
    /// is not a whole number of pixels cannot drift across a long line. Wide
    /// characters are shaped alone: forcing would give them one cell. Box
    /// drawing and blocks are not shaped at all; see `sprites`.
    fn shape_row(
        &self,
        y: usize,
        row: &[Cell],
        window: &mut Window,
        out: &mut Vec<Run>,
        sprites: &mut Vec<(u16, u16, Sprite, Hsla)>,
    ) {
        let mut x = 0;
        while x < row.len() {
            let c = &row[x];
            if c.text.is_empty() && !c.underline && !c.strike {
                x += 1;
                continue;
            }
            if let Some(sprite) = sprites::of(&c.text) {
                let fg = if c.faint {
                    color(c.fg).opacity(0.6)
                } else {
                    color(c.fg)
                };
                sprites.push((x as u16, y as u16, sprite, fg));
                x += 1;
                continue;
            }
            if c.wide {
                let line = self.shape(&c.text, c, None, window);
                out.push(Run {
                    x: x as u16,
                    y: y as u16,
                    line,
                });
                x += 2;
                continue;
            }
            let start = x;
            let mut text = String::new();
            while x < row.len() {
                let d = &row[x];
                if d.wide || !same_style(c, d) || sprites::of(&d.text).is_some() {
                    break;
                }
                text.push_str(if d.text.is_empty() { " " } else { &d.text });
                x += 1;
            }
            let trimmed = if c.underline || c.strike {
                text.as_str()
            } else {
                text.trim_end_matches(' ')
            };
            if !trimmed.trim().is_empty() || c.underline || c.strike {
                let line = self.shape(trimmed, c, Some(self.cell.width), window);
                out.push(Run {
                    x: start as u16,
                    y: y as u16,
                    line,
                });
            }
        }
    }

    fn shape(
        &self,
        text: &str,
        c: &Cell,
        force_width: Option<Pixels>,
        window: &mut Window,
    ) -> ShapedLine {
        let fg = if c.faint {
            color(c.fg).opacity(0.6)
        } else {
            color(c.fg)
        };
        let run = TextRun {
            len: text.len(),
            font: self.font(c.bold, c.italic),
            color: fg,
            background_color: None,
            underline: c.underline.then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(fg),
                wavy: false,
            }),
            strikethrough: c.strike.then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(fg),
            }),
        };
        window.text_system().shape_line(
            SharedString::from(text.to_owned()),
            self.font_size,
            &[run],
            force_width,
        )
    }
}

fn same_style(a: &Cell, b: &Cell) -> bool {
    a.fg == b.fg
        && a.bold == b.bold
        && a.italic == b.italic
        && a.faint == b.faint
        && a.underline == b.underline
        && a.strike == b.strike
}

fn color(c: Rgb) -> Hsla {
    Rgba {
        r: c.0 as f32 / 255.,
        g: c.1 as f32 / 255.,
        b: c.2 as f32 / 255.,
        a: 1.,
    }
    .into()
}

struct Run {
    x: u16,
    y: u16,
    line: ShapedLine,
}

pub struct Prepared {
    frame: Frame,
    cell: CellMetrics,
    origin: Point<Pixels>,
    bounds: Bounds<Pixels>,
    runs: Vec<Run>,
    sprites: Vec<(u16, u16, Sprite, Hsla)>,
    cursor: Option<(Bounds<Pixels>, vt::Cursor, Option<ShapedLine>)>,
    focused: bool,
    marked: Option<ShapedLine>,
    scrollbar: Option<Bounds<Pixels>>,
    theme: Theme,
}

fn paint(p: Prepared, window: &mut Window, cx: &mut App) {
    let Prepared {
        frame,
        cell,
        origin,
        bounds,
        runs,
        sprites,
        cursor,
        focused,
        marked,
        scrollbar,
        theme,
        ..
    } = p;
    window.paint_quad(fill(bounds, color(frame.bg)));
    let at = |x: usize, y: usize| origin + point(cell.width * x as f32, cell.height * y as f32);

    // Backgrounds, coalesced into one quad per run of the same colour.
    for (y, row) in frame.rows.iter().enumerate() {
        let mut x = 0;
        while x < row.len() {
            let bg = if row[x].selected {
                Some(theme.selection_bg)
            } else {
                row[x].bg
            };
            let Some(bg) = bg else {
                x += 1;
                continue;
            };
            let start = x;
            while x < row.len()
                && (if row[x].selected {
                    Some(theme.selection_bg)
                } else {
                    row[x].bg
                }) == Some(bg)
            {
                x += 1;
            }
            window.paint_quad(fill(
                Bounds::new(
                    at(start, y),
                    size(cell.width * (x - start) as f32, cell.height),
                ),
                color(bg),
            ));
        }
    }

    for (x, y, sprite, fg) in sprites {
        sprites::paint(
            sprite,
            Bounds::new(at(x as usize, y as usize), size(cell.width, cell.height)),
            fg,
            window,
        );
    }
    for run in &runs {
        let _ = run.line.paint(
            at(run.x as usize, run.y as usize),
            cell.height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }

    if let Some((b, c, glyph)) = &cursor
        && marked.is_none()
    {
        let (b, col) = (*b, color(c.color));
        match (focused, c.shape) {
            (true, CursorShape::Block) => {
                window.paint_quad(fill(b, col));
                if let Some(glyph) = glyph {
                    let _ = glyph.paint(b.origin, cell.height, TextAlign::Left, None, window, cx);
                }
            }
            (true, CursorShape::Bar) => window.paint_quad(fill(
                Bounds::new(b.origin, size(px(2.), b.size.height)),
                col,
            )),
            (true, CursorShape::Underline) => window.paint_quad(fill(
                Bounds::new(
                    point(b.origin.x, b.origin.y + b.size.height - px(2.)),
                    size(b.size.width, px(2.)),
                ),
                col,
            )),
            _ => window.paint_quad(outline(b, col, BorderStyle::Solid)),
        }
    }

    if let (Some(line), Some((b, _, _))) = (marked, &cursor) {
        window.paint_quad(fill(
            Bounds::new(b.origin, size(line.width.max(cell.width), cell.height)),
            color(theme.bg),
        ));
        let _ = line.paint(b.origin, cell.height, TextAlign::Left, None, window, cx);
    }

    if let Some(thumb) = scrollbar {
        window.paint_quad(fill(thumb, color(theme.fg).opacity(0.35)));
    }
}

impl Render for TerminalView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .track_focus(&self.focus)
            .key_context("Terminal")
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up_out))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_scroll(cx.listener(Self::scroll))
            .child(TerminalElement { view: cx.entity() })
    }
}

struct TerminalElement {
    view: Entity<TerminalView>,
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<Prepared>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Prepared> {
        Some(
            self.view
                .update(cx, |view, cx| view.prepare(bounds, window, cx)),
        )
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _: &mut (),
        prepared: &mut Option<Prepared>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(p) = prepared.take() else { return };
        paint(p, window, cx);
        let focus = self.view.read(cx).focus.clone();
        window.handle_input(
            &focus,
            TerminalInput {
                view: self.view.clone(),
            },
            cx,
        );
    }
}

/// The platform's text input, pointed at the terminal. Written out rather
/// than GPUI's `ElementInputHandler` for one method: press-and-hold. Left
/// on, macOS answers a held `j` with the accent menu instead of repeating
/// it, and a terminal is where people hold `j`.
pub(crate) struct TerminalInput {
    pub(crate) view: Entity<TerminalView>,
}

impl InputHandler for TerminalInput {
    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        // The caret sits at the end of whatever is being composed.
        let len = self
            .view
            .read(cx)
            .marked
            .as_ref()
            .map_or(0, |m| m.encode_utf16().count());
        Some(UTF16Selection {
            range: len..len,
            reversed: false,
        })
    }

    fn marked_text_range(&mut self, _window: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        self.view
            .read(cx)
            .marked
            .as_ref()
            .filter(|m| !m.is_empty())
            .map(|m| 0..m.encode_utf16().count())
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        let marked = self.view.read(cx).marked.clone()?;
        let utf16: Vec<u16> = marked.encode_utf16().collect();
        let range = range.start.min(utf16.len())..range.end.min(utf16.len());
        *adjusted = Some(range.clone());
        Some(String::from_utf16_lossy(&utf16[range]))
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut App,
    ) {
        self.view.update(cx, |view, cx| {
            view.marked = None;
            // A typed newline is Enter: the program expects CR.
            let bytes = text.replace('\n', "\r").into_bytes();
            view.input(&bytes, cx);
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        _sel: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut App,
    ) {
        self.view.update(cx, |view, cx| {
            view.marked = (!new_text.is_empty()).then(|| new_text.to_owned());
            cx.notify();
        });
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut App) {
        self.view.update(cx, |view, cx| {
            view.marked = None;
            cx.notify();
        });
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        // Where the input method puts its candidate window: at the cursor.
        self.view.read(cx).cursor_bounds
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<usize> {
        None
    }

    fn apple_press_and_hold_enabled(&mut self) -> bool {
        false
    }

    fn prefers_ime_for_printable_keys(&mut self, window: &mut Window, cx: &mut App) -> bool {
        // With a CJK or Vietnamese input method active, letters compose. With
        // an Option that means Alt they are commands, and must not get there.
        !(window.modifiers().alt && self.view.read(cx).option_is_alt)
    }
}
