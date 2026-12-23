use super::{Id, Shell, Snippet};
use crate::{form::Selection, theme::*};
use gpui::{prelude::*, *};
use std::{collections::VecDeque, ops::Range};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub struct Buffer {
    pub text: String,
    pub selection: Selection,
    undo: VecDeque<(String, usize)>,
    redo: VecDeque<(String, usize)>,
}
impl Buffer {
    fn new(text: String) -> Self {
        let mut field = Self {
            text,
            ..Default::default()
        };
        field.selection.move_to(field.text.len(), false);
        field
    }
    fn restore(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some((text, caret)) = from.pop_back() {
            to.push_back((
                std::mem::replace(&mut self.text, text),
                self.selection.caret,
            ));
            self.selection.move_to(caret, false)
        }
    }
    fn edit(&mut self, span: Range<usize>, insert: &str) {
        // Bound the undo history even when editing a large pasted script.
        if self.undo.len() >= (4 * 1024 * 1024 / self.text.len().max(1)).min(64) {
            self.undo.pop_front();
        }
        self.undo
            .push_back((self.text.clone(), self.selection.caret));
        self.redo.clear();
        let next = span.start + insert.len();
        self.text.replace_range(span, insert);
        self.selection.move_to(next, false);
    }
    fn destination(&self, key: &str, primary: bool, extend: bool) -> usize {
        let at = self.selection.caret;
        let r = self.selection.range();
        let before = &self.text[..at];
        let after = &self.text[at..];
        let start = before.rfind('\n').map_or(0, |i| i + 1);
        let end = at + after.find('\n').unwrap_or(after.len());
        let column = || before[start..].graphemes(true).count();
        let at_column = |line: &str| {
            line.grapheme_indices(true)
                .nth(column())
                .map_or(line.len(), |(i, _)| i)
        };
        match key {
            "home" => start,
            "end" => end,
            "left" if primary => start,
            "right" if primary => end,
            "left" if !extend && !r.is_empty() => r.start,
            "right" if !extend && !r.is_empty() => r.end,
            "left" | "backspace" => before
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i),
            "right" | "delete" => at + after.graphemes(true).next().map_or(0, str::len),
            "up" if primary || start == 0 => 0,
            "down" if primary || end == self.text.len() => self.text.len(),
            "up" => {
                let previous = before[..start - 1].rsplit('\n').next().unwrap();
                start - 1 - previous.len() + at_column(previous)
            }
            "down" => end + 1 + at_column(self.text[end + 1..].split('\n').next().unwrap()),
            _ => at,
        }
    }
}

pub struct Draft {
    pub id: Option<Id>,
    name: Buffer,
    body: Buffer,
    is_name: bool,
    scroll: UniformListScrollHandle,
    starts: Vec<usize>,
}
impl Draft {
    pub fn new(id: Option<Id>, value: Snippet) -> Self {
        let mut draft = Self {
            id,
            name: Buffer::new(value.name),
            body: Buffer::new(value.script.replace("\r\n", "\n")),
            is_name: true,
            scroll: Default::default(),
            starts: Vec::new(),
        };
        draft.reindex();
        draft
    }
    fn reindex(&mut self) {
        self.starts.clear();
        self.starts.push(0);
        self.starts
            .extend(self.body.text.match_indices('\n').map(|(i, _)| i + 1));
    }
    fn line(&self) -> usize {
        self.starts
            .partition_point(|&i| i <= self.body.selection.caret)
            - 1
    }
    pub fn reveal(&self) {
        if !self.is_name {
            self.scroll
                .scroll_to_item(self.line(), ScrollStrategy::Nearest)
        }
    }
    pub fn current(&self) -> &Buffer {
        if self.is_name { &self.name } else { &self.body }
    }
    pub fn current_mut(&mut self) -> &mut Buffer {
        if self.is_name {
            &mut self.name
        } else {
            &mut self.body
        }
    }
    pub fn value(&self) -> Snippet {
        Snippet {
            name: self.name.text.trim().into(),
            script: self.body.text.clone(),
        }
    }
    pub fn focus(&mut self, name: bool) {
        self.is_name = name;
        self.reveal();
    }
    pub fn replace(&mut self, span: Range<usize>, insert: &str) -> Result<(), &'static str> {
        let size = self.current().text.len() - span.len() + insert.len();
        if self.is_name && (size > 512 || insert.contains(char::is_control)) {
            return Err("Use a single-line name up to 512 bytes.");
        }
        if size > 1024 * 1024 {
            return Err("Keep scripts under 1 MiB.");
        }
        if insert.contains("PRIVATE KEY-----") {
            return Err("Keep private keys out of snippets.");
        }
        if insert
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n'))
        {
            return Err("Remove control characters from the script.");
        }
        self.current_mut().edit(span, insert);
        if !self.is_name {
            self.reindex();
        }
        self.reveal();
        Ok(())
    }
}

impl Shell {
    pub(super) fn snippet_edit_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(draft) = self.snippets.draft.as_mut() else {
            return false;
        };
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let primary = m.secondary(cx);
        let name = draft.is_name;
        let field = draft.current_mut();
        let r = field.selection.range();
        self.snippets.error = None;
        match key {
            "a" if primary => {
                field.selection.anchor = 0;
                field.selection.caret = field.text.len();
            }
            "c" | "x" if primary => {
                if !r.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(field.text[r.clone()].into()));
                    if key == "x" {
                        field.edit(r, "");
                        draft.reindex();
                    }
                }
            }
            "v" if primary => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.replace_text_in_range(None, &text, window, cx);
                }
                return true;
            }
            "z" if primary => {
                field.restore(m.shift);
                draft.reindex();
            }
            "tab" => draft.focus(!name),
            "enter" if name => draft.focus(false),
            "enter" => self.snippets.error = draft.replace(r, "\n").err(),
            "left" | "right" | "up" | "down" | "home" | "end" => {
                let next = field.destination(key, primary, m.shift);
                field.selection.move_to(next, m.shift);
            }
            "backspace" | "delete" => {
                let at = field.selection.caret;
                let next = field.destination(key, primary, false);
                let span = if r.is_empty() {
                    at.min(next)..at.max(next)
                } else {
                    r
                };
                if !span.is_empty() {
                    field.edit(span, "");
                    draft.reindex();
                }
            }
            _ => return false,
        }
        draft.reveal();
        window.notify_text_input_changed(&self.focus);
        cx.notify();
        true
    }

    fn script_line(&self, name: bool, index: usize, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let draft = self.snippets.draft.as_ref().unwrap();
        let (field, offset, end) = if name {
            (&draft.name, 0, draft.name.text.len())
        } else {
            (
                &draft.body,
                draft.starts[index],
                draft
                    .starts
                    .get(index + 1)
                    .map_or(draft.body.text.len(), |i| i - 1),
            )
        };
        let raw = field.text[offset..end].to_string();
        let caret = field.selection.caret;
        let focused = name == draft.is_name;
        let active = focused && (offset..=end).contains(&caret);
        let range = field.selection.range();
        let local = |x: usize| x.clamp(offset, end) - offset;
        let selection = local(range.start)..local(range.end);
        let caret = local(caret);
        let placeholder = field.text.is_empty();
        let label: SharedString = if placeholder {
            if name {
                "Snippet name".into()
            } else {
                "Enter a shell script…".into()
            }
        } else {
            raw.replace('\t', "    ").into()
        };
        // Hit testing and painting share the same shaped text, even with tabs.
        let layout = std::rc::Rc::new(std::cell::RefCell::new(None::<(Pixels, ShapedLine)>));
        let hit = layout.clone();
        let paint_text = raw.clone();
        let content = canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                let run = TextRun {
                    len: label.len(),
                    font: w.text_style().font(),
                    color: rgb(if placeholder { c.dim } else { c.text }).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = w.text_system().shape_line(label, px(13.), &[run], None);
                let x = |i| line.x_for_index(i + 3 * paint_text[..i].matches('\t').count());
                let shift = if active {
                    (x(caret) + px(3.) - bounds.size.width).max(px(0.))
                } else {
                    px(0.)
                };
                let origin = point(bounds.left() - shift, bounds.top());
                w.with_content_mask(Some(ContentMask { bounds }), |w| {
                    if focused && !selection.is_empty() {
                        w.paint_quad(fill(
                            Bounds::from_corners(
                                point(origin.x + x(selection.start), bounds.top()),
                                point(origin.x + x(selection.end), bounds.bottom()),
                            ),
                            rgb(c.selected),
                        ));
                    }
                    let _ = line.paint(origin, bounds.size.height, TextAlign::Left, None, w, cx);
                    if active && range.is_empty() {
                        w.paint_quad(fill(
                            Bounds::new(
                                point(origin.x + x(caret), origin.y + px(2.)),
                                size(px(1.5), bounds.size.height - px(4.)),
                            ),
                            rgb(c.blue),
                        ));
                    }
                });
                *layout.borrow_mut() = Some((origin.x, line));
            },
        )
        .h(px(22.))
        .flex_1()
        .min_w_0();
        row()
            .h(px(22.))
            .w_full()
            .cursor_text()
            .when(!name, |d| {
                d.child(
                    div()
                        .w(px(42.))
                        .pr_3()
                        .text_right()
                        .text_size(px(11.))
                        .text_color(rgb(if active { c.blue } else { c.dim }))
                        .child((index + 1).to_string()),
                )
            })
            .child(content)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, ev: &MouseDownEvent, w, cx| {
                    let Some(draft) = s.snippets.draft.as_mut() else {
                        return;
                    };
                    let layout = hit.borrow();
                    let Some((left, line)) = layout.as_ref() else {
                        return;
                    };
                    let target = line.closest_index_for_x(ev.position.x - *left);
                    let mut col = 0;
                    let pos = raw
                        .char_indices()
                        .find(|(_, ch)| {
                            col += if *ch == '\t' { 4 } else { ch.len_utf8() };
                            col > target
                        })
                        .map_or(raw.len(), |(i, _)| i);
                    s.marked = None;
                    draft.is_name = name;
                    draft
                        .current_mut()
                        .selection
                        .move_to(offset + pos, ev.modifiers.shift);
                    draft.reveal();
                    w.notify_text_input_changed(&s.focus);
                    cx.notify();
                }),
            )
    }

    pub(super) fn snippet_editor(&self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let draft = self.snippets.draft.as_ref().unwrap();
        col()
            .flex_1()
            .min_h_0()
            .gap_2()
            .p_4()
            .child(self.input_target(cx))
            .child(
                row()
                    .px_3()
                    .py_2()
                    .bg(rgb(c.base))
                    .border_1()
                    .rounded_md()
                    .border_color(rgb(if draft.is_name { c.blue } else { c.line }))
                    .child(self.script_line(true, 0, cx)),
            )
            .child(
                row()
                    .text_color(rgb(c.muted))
                    .text_size(px(12.))
                    .child("Shell script")
                    .child(spacer())
                    .child("Stored locally in plain text"),
            )
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .bg(rgb(c.base))
                    .font_family(omassh_terminal::mono())
                    .py_2()
                    .pr_2()
                    .border_1()
                    .rounded_md()
                    .border_color(rgb(if !draft.is_name { c.blue } else { c.line }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, _, cx| {
                            if let Some(d) = &mut s.snippets.draft {
                                d.focus(false);
                                cx.notify();
                            }
                        }),
                    )
                    .child(
                        uniform_list(
                            "script-body",
                            draft.starts.len(),
                            cx.processor(|s, range: Range<usize>, _, cx| {
                                range.map(|ix| s.script_line(false, ix, cx)).collect()
                            }),
                        )
                        .track_scroll(&draft.scroll)
                        .w_full()
                        .min_h_0()
                        .flex_1(),
                    ),
            )
    }
}
