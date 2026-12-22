use super::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

impl Shell {
    fn edit_selected(&self, cx: &App) -> Option<Cmd> {
        if matches!(
            self.overlay,
            Some(
                Overlay::Hosts
                    | Overlay::History
                    | Overlay::New
                    | Overlay::SshHosts
                    | Overlay::Sessions
            )
        ) {
            match self.choices(cx).get(self.choice)?.cmd {
                Cmd::Focus(id) => Some(Cmd::Edit(Kind::Host, Some(self.ws.sessions[&id].host))),
                Cmd::Visit(i) | Cmd::Open(i) | Cmd::Show(Overlay::Review(i, _)) => {
                    Some(Cmd::Edit(Kind::Host, Some(i)))
                }
                _ => None,
            }
        } else {
            self.ws.host().map(|id| Cmd::Edit(Kind::Host, Some(id)))
        }
    }
    fn field(&mut self) -> Option<&mut String> {
        if self.keygen.is_some() {
            return None;
        }
        match self.overlay {
            Some(Overlay::Snippets) => {
                if self.snippets.searchable() {
                    Some(&mut self.query)
                } else {
                    Some(&mut self.snippets.draft.as_mut()?.current_mut().text)
                }
            }
            Some(Overlay::Editor) => {
                let e = self.editor.as_mut()?;
                if e.focus == Field::Method || e.deleting {
                    return None;
                }
                Some(e.values.entry(e.focus).or_default())
            }
            Some(
                Overlay::Settings
                | Overlay::Spaces(spaces::Page::Remove(_))
                | Overlay::Import
                | Overlay::Diagnostics
                | Overlay::Review(..)
                | Overlay::Recover(_)
                | Overlay::Files
                | Overlay::FileReview(_)
                | Overlay::TunnelReview(_)
                | Overlay::ClearHistory
                | Overlay::Disconnect(_),
            ) => None,
            None if !self.demo() || self.terminal().is_some() => None,
            Some(_) => Some(&mut self.query),
            None => self.active_mut().map(|s| &mut s.input),
        }
    }
    fn edited(&mut self, cx: &mut Context<Self>) {
        if matches!(self.overlay, Some(Overlay::Spaces(_))) {
            return self.space_edited(cx);
        }
        if self.overlay == Some(Overlay::Activity) {
            self.activity.reset_selection();
            self.picker.scroll_to_item(0);
            cx.notify();
            return;
        }
        if self.overlay == Some(Overlay::Snippets) {
            self.snippets.error = None;
            self.snippet_action(snippets::Action::Select(0), cx);
            return;
        }
        if self.editor.is_some() {
            self.revalidate();
            cx.notify();
            return;
        }
        if let Some(Overlay::Find(id)) = self.overlay {
            self.update_find(id, None, cx);
            cx.notify();
            return;
        }
        self.choice = 0;
        self.picker.scroll_to_item(0);
        if let Some(id) = self.ws.active()
            && let Some(screen) = self.screens.get(&id)
        {
            screen.scroll_to_bottom();
        }
        cx.notify();
    }
    pub fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        use Cmd::*;
        use Overlay::*;
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let mac = cfg!(target_os = "macos");
        let shortcut = if mac {
            m.platform
        } else {
            m.control && m.shift
        };
        if self.saving {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if let Some(generator) = &self.keygen {
            if key == "escape" || key == "w" && shortcut || key == "enter" && generator.done() {
                self.dispatch(Dismiss, cx);
                cx.stop_propagation();
                window.prevent_default();
            } else if key == "c" && m.secondary(cx) && generator.done() {
                self.dispatch(CopyPublicKey, cx);
                cx.stop_propagation();
                window.prevent_default();
            }
            return;
        }
        if let Some(Spaces(page)) = self.overlay {
            if self.space_key(page, e, window, cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if shortcut && m.shift && self.marked.is_none() && self.overlay.is_none() {
            let command = match key {
                "space" => Some(spaces::Page::Browse.show()),
                "[" | "{" | "]" | "}" if self.ws.spaces.items.len() > 1 => {
                    Some(Space(spaces::Action::Cycle(matches!(key, "[" | "{"))))
                }
                _ => None,
            };
            if let Some(command) = command {
                if !e.is_held {
                    self.dispatch(command, cx);
                }
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
        }
        if key == "a"
            && shortcut
            && m.shift
            && self.marked.is_none()
            && (matches!(self.overlay, None | Some(Activity | Commands | Files))
                || self.activity.returning(self.overlay, self.ws.active()))
        {
            if !e.is_held {
                self.dispatch(ActivityAction(activity::Action::Toggle), cx);
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.overlay == Some(Activity) {
            if m.secondary(cx) && key == "v" {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.replace_text_in_range(None, &text, window, cx);
                }
            } else if !self.activity_key(e, cx) {
                return;
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if let Some(FileReview(id)) = self.overlay {
            match key {
                "escape" => self.dispatch(Dismiss, cx),
                "enter" => self.dispatch(File(files::Action::Connect(id)), cx),
                "w" if shortcut => self.dispatch(Dismiss, cx),
                _ => return,
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.overlay == Some(Files) {
            if key == "u" && shortcut && m.shift {
                self.dispatch(Dismiss, cx);
            } else if (m.control || m.platform || m.alt)
                && !(m.secondary(cx) && matches!(key, "enter" | "w" | "r"))
            {
                // Let the application handle modified keys such as Quit.
                // Never turn a clipboard shortcut into a file operation.
                return;
            } else {
                self.files_key(key, m.secondary(cx), cx);
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.overlay == Some(Snippets) {
            if self.snippet_key(e, window, cx) {
                cx.stop_propagation();
                window.prevent_default();
            }
            return;
        }
        if let Some(TunnelReview(id)) = self.overlay {
            match key {
                "escape" => self.dispatch(Dismiss, cx),
                "enter" => self.dispatch(TunnelStart(id), cx),
                "e" if m.secondary(cx) => self.dispatch(Edit(Kind::Tunnel, Some(id)), cx),
                _ => return,
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.overlay == Some(ClearHistory) {
            match key {
                "escape" => self.dispatch(Show(History), cx),
                "enter" if m.secondary(cx) => self.dispatch(EraseHistory, cx),
                _ => return,
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.overlay == Some(Import) {
            match key {
                "escape" => self.dispatch(Dismiss, cx),
                "i" if m.secondary(cx) => self.dispatch(IncludeSnippets, cx),
                "o" if m.secondary(cx) => self.dispatch(ChooseDatabase, cx),
                "enter" if m.secondary(cx) => self.dispatch(ApplyImport, cx),
                _ => return,
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.editor.is_some() {
            if self.editor_key(e, window, cx) {
                cx.stop_propagation();
                window.prevent_default();
            }
            return;
        }
        if let Some(dialog @ (Review(..) | Recover(_) | Disconnect(_))) = self.overlay {
            match (key, dialog) {
                ("u", Review(id, _)) if m.secondary(cx) && !self.demo() => {
                    self.dispatch(File(files::Action::Review(id)), cx)
                }
                ("j", Review(..)) if m.secondary(cx) && !self.demo() => {
                    self.dispatch(Edit(Kind::Tunnel, None), cx)
                }
                ("p", Review(..) | Recover(_)) if !m.secondary(cx) => self.dispatch(Probe, cx),
                ("e", Review(..)) if m.secondary(cx) => self.dispatch(External, cx),
                ("enter", Review(..) | Recover(_)) if m.secondary(cx) => {
                    self.dispatch(SavedLogin, cx)
                }
                ("enter", Review(..) | Recover(_)) => self.dispatch(ConfirmConnect, cx),
                ("enter", Disconnect(id)) => self.dispatch(End(id), cx),
                ("escape", _) => self.dispatch(Dismiss, cx),
                ("w", _) if shortcut => self.dispatch(Dismiss, cx),
                _ => return,
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.overlay == Some(Diagnostics) {
            match key {
                "escape" | "enter" => self.dispatch(Dismiss, cx),
                "w" if shortcut => self.dispatch(Dismiss, cx),
                "r" if m.secondary(cx) => self.dispatch(RefreshSsh, cx),
                _ => return,
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        let active = self.ws.active();
        let finding = matches!(self.overlay, Some(Find(_)));
        let renaming = matches!(self.overlay, Some(Rename(_)));
        if (finding || renaming) && self.marked.is_some() {
            return;
        }
        if (finding || renaming) && key == "a" && m.secondary(cx) {
            self.query_selected = !self.query.is_empty();
            cx.notify();
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        let command = match key {
            "x" if shortcut && m.shift && !self.demo() => Some(Show(Snippets)),
            "u" if shortcut && m.shift && !self.demo() => Some(File(files::Action::Toggle)),
            "j" if shortcut && m.shift && !self.demo() => Some(Show(Tunnels)),
            "n" if self.overlay == Some(Tunnels) && m.secondary(cx) => Some(Edit(
                if self.ws.catalog.hosts.is_empty() {
                    Kind::Host
                } else {
                    Kind::Tunnel
                },
                None,
            )),
            "e" if self.overlay == Some(Tunnels) && m.secondary(cx) => self
                .tunnel_ids()
                .get(self.choice)
                .map(|id| Edit(Kind::Tunnel, Some(*id))),
            "r" if self.overlay == Some(Tunnels) && m.secondary(cx) => Some(RefreshTunnels),
            "s" if self.overlay == Some(Tunnels) && m.secondary(cx) => self
                .tunnel_ids()
                .get(self.choice)
                .filter(|id| self.held_tunnel(**id).is_some())
                .map(|id| TunnelStop(*id)),
            "enter" if renaming => {
                if let Some(Rename(id)) = self.overlay {
                    Some(SaveName(id))
                } else {
                    None
                }
            }
            "enter" | "up" | "down" | "f3" if finding => Some(Step(if m.shift || key == "up" {
                omassh_terminal::Direction::Newer
            } else {
                omassh_terminal::Direction::Older
            })),
            "g" if mac
                && shortcut
                && !renaming
                && (finding || self.overlay.is_none())
                && self.terminal().is_some() =>
            {
                Some(Step(if m.shift {
                    omassh_terminal::Direction::Newer
                } else {
                    omassh_terminal::Direction::Older
                }))
            }
            "f" if shortcut && self.terminal().is_some() => active.map(|id| Show(Find(id))),
            "m" if shortcut && m.shift => active.map(|id| Show(Rename(id))),
            "r" if shortcut && self.overlay.is_none() => {
                active.and_then(|id| self.recovery(id, cx))
            }
            "escape" if self.overlay.is_some() => Some(Dismiss),
            "escape"
                if self.terminal().is_none()
                    && active.is_some()
                    && self.ws.space().tabs[self.ws.space().current].zoom =>
            {
                Some(Zoom)
            }
            "," if m.secondary(cx) => Some(Show(Settings)),
            "n" if shortcut && mac && m.shift => Some(Edit(Kind::Group, None)),
            "g" if shortcut && !mac => Some(Edit(Kind::Group, None)),
            "n" if shortcut => Some(Edit(Kind::Host, None)),
            "o" if shortcut && m.shift => Some(Show(SshHosts)),
            "y" if shortcut && !self.demo() => Some(Show(History)),
            "backspace"
                if m.secondary(cx)
                    && m.shift
                    && self.overlay == Some(History)
                    && !self.history.is_empty() =>
            {
                Some(Show(ClearHistory))
            }
            "s" if shortcut && m.shift => Some(Show(Sessions)),
            "i" if shortcut && m.shift => Some(Show(Diagnostics)),
            "l" if shortcut && m.shift => Some(Show(Credentials)),
            "e" if shortcut && mac => self.edit_selected(cx),
            "h" if shortcut && !mac => self.edit_selected(cx),
            "k" if shortcut => Some(Show(Hosts)),
            "p" if shortcut && m.shift => Some(Show(Commands)),
            "t" if shortcut => Some(Show(New)),
            "b" if shortcut => Some(Sidebar),
            "w" if shortcut && self.overlay.is_some() => Some(Dismiss),
            "w" if shortcut => active.map(Detach),
            "d" if shortcut && mac && m.shift => Some(Split(Axis::Down)),
            "d" if shortcut => Some(Split(Axis::Right)),
            "e" if shortcut && !mac => Some(Split(Axis::Down)),
            "enter" if shortcut && m.shift => Some(Zoom),
            "left" | "right" if m.alt => Some(NextPane(key == "left")),
            "tab" if m.control => Some(NextTab(m.shift)),
            "l" if m.control && self.terminal().is_none() && self.overlay.is_none() => Some(Clear),
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" if m.secondary(cx) => {
                Some(Select(key.parse::<usize>().unwrap() - 1))
            }
            _ => None,
        };
        if let Some(cmd) = command {
            self.dispatch(cmd, cx);
        } else if (self.overlay.is_none()
            && (self.terminal().is_some() || (!self.demo() && active.is_some())))
            || self.overlay == Some(Settings)
            || self.marked.is_some()
        {
            return;
        } else if shortcut && key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                self.replace_text_in_range(None, &text, window, cx);
            }
        } else if key == "backspace" || (key == "u" && m.control) {
            let all = std::mem::take(&mut self.query_selected);
            if let Some(field) = self.field() {
                if all || m.secondary(cx) || key == "u" {
                    field.clear()
                } else if let Some((i, _)) = field.grapheme_indices(true).next_back() {
                    field.truncate(i)
                }
            }
            self.edited(cx);
        } else if matches!(key, "up" | "down") {
            if self.overlay.is_some() {
                self.choice = workspace::wrap(self.choice, self.choices(cx).len(), key == "up");
                self.picker.scroll_to_item(self.choice);
            } else if let Some(s) = self.active_mut() {
                s.recall(key == "up");
            }
            cx.notify()
        } else if key == "enter" {
            if self.overlay.is_some() {
                if let Some(choice) = self.choices(cx).get(self.choice) {
                    let action = match choice.cmd {
                        Focus(id) if m.alt && self.overlay == Some(Hosts) => {
                            SplitHost(self.ws.sessions[&id].host, Axis::Down)
                        }
                        Focus(id) if m.shift && self.overlay == Some(Hosts) => {
                            SplitHost(self.ws.sessions[&id].host, Axis::Right)
                        }
                        Show(Review(host, _)) if m.alt => Show(Review(host, Some(Axis::Down))),
                        Show(Review(host, _)) if m.shift => Show(Review(host, Some(Axis::Right))),
                        Visit(host) | Open(host) if m.alt => SplitHost(host, Axis::Down),
                        Visit(host) | Open(host) if m.shift => SplitHost(host, Axis::Right),
                        cmd => cmd,
                    };
                    self.dispatch(action, cx)
                }
            } else if let Some(id) = active {
                let s = self.ws.sessions.get_mut(&id).unwrap();
                if s.input.trim() == "exit" {
                    self.dispatch(End(id), cx)
                } else {
                    s.submit();
                    self.edited(cx);
                }
            } else {
                self.dispatch(Show(Hosts), cx)
            }
        } else {
            return;
        }
        cx.stop_propagation();
        window.prevent_default();
    }
}

// IMEs address text by UTF-16 code unit. Never slice a Rust string using that offset.
fn byte(text: &str, unit: usize) -> usize {
    let mut len = 0;
    for (index, c) in text.char_indices() {
        if len >= unit {
            return index;
        }
        len += c.len_utf16();
    }
    text.len()
}
fn range(text: &str, r: Range<usize>) -> Range<usize> {
    byte(text, r.start)..byte(text, r.end)
}
impl EntityInputHandler for Shell {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let field = self.field()?;
        Some(field[range(field, r)].into())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if let Some(draft) = &self.snippets.draft {
            let buffer = draft.current();
            let r = buffer.selection.range();
            return Some(UTF16Selection {
                range: buffer.text[..r.start].encode_utf16().count()
                    ..buffer.text[..r.end].encode_utf16().count(),
                reversed: buffer.selection.anchor > buffer.selection.caret,
            });
        }
        if let Some(e) = &self.editor {
            if e.focus == Field::Method || e.deleting {
                return None;
            }
            let value = e.text(e.focus);
            let range = e.selection.range();
            return Some(UTF16Selection {
                range: value[..range.start].encode_utf16().count()
                    ..value[..range.end].encode_utf16().count(),
                reversed: e.selection.anchor > e.selection.caret,
            });
        }
        let end = self.field()?.encode_utf16().count();
        Some(UTF16Selection {
            range: if self.query_selected {
                0..end
            } else {
                end..end
            },
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone()
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify()
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_and_mark_text_in_range(r, text, None, window, cx);
        self.marked = None;
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving || self.keygen.is_some() {
            return;
        }
        let replace = r.or(self.marked.take());
        if let Some(draft) = &mut self.snippets.draft {
            let field = draft.current();
            let span = replace
                .map(|r| range(&field.text, r))
                .unwrap_or_else(|| field.selection.range());
            let start = field.text[..span.start].encode_utf16().count();
            let insert = text.replace("\r\n", "\n");
            self.snippets.error = draft.replace(span, &insert).err();
            if self.snippets.error.is_none() {
                let units = insert.encode_utf16().count();
                self.marked = (units > 0).then_some(start..start + units);
                if let Some(r) = selected {
                    let field = draft.current_mut();
                    let span = range(
                        &field.text,
                        start + r.start.min(units)..start + r.end.min(units),
                    );
                    field.selection.anchor = span.start;
                    field.selection.caret = span.end;
                    draft.reveal();
                }
            }
            window.notify_text_input_changed(&self.focus);
            cx.notify();
            return;
        }
        if let Some(e) = &mut self.editor {
            if e.focus == Field::Method || e.deleting {
                return;
            }
            let value = e.text(e.focus);
            let r = replace
                .map(|r| range(value, r))
                .unwrap_or_else(|| e.selection.range());
            let start = value[..r.start].encode_utf16().count();
            let text = text.trim_end_matches(['\n', '\r']);
            if text.contains(char::is_control) || text.contains("PRIVATE KEY-----") {
                e.errors
                    .insert(e.focus, "Paste a single line without key material.");
                cx.notify();
                return;
            }
            if value.len() - r.len()
                + if e.focus == Field::Password {
                    text.chars().count() * 3
                } else {
                    text.len()
                }
                > 2048
            {
                e.errors.insert(e.focus, "Use a shorter value.");
                cx.notify();
                return;
            }
            e.replace(r, text);
            let units = if e.focus == Field::Password {
                text.chars().count()
            } else {
                text.encode_utf16().count()
            };
            self.marked = (units > 0).then_some(start..start + units);
            if let Some(selected) = selected {
                let value = e.text(e.focus);
                let r = range(
                    value,
                    start + selected.start.min(units)..start + selected.end.min(units),
                );
                e.selection.anchor = r.start;
                e.selection.caret = r.end;
            }
            window.notify_text_input_changed(&self.focus);
            self.edited(cx);
            return;
        }
        if matches!(
            self.overlay,
            Some(Overlay::Spaces(
                spaces::Page::New(_) | spaces::Page::Rename(_)
            ))
        ) && (text.contains(char::is_control) || text.len() > 1024 || text.chars().count() > 256)
        {
            self.connect_error = Some("Use a single line of up to 64 characters.");
            cx.notify();
            return;
        }
        let all = std::mem::take(&mut self.query_selected);
        let Some(field) = self.field() else { return };
        let r = replace.map(|r| range(field, r)).unwrap_or(if all {
            0..field.len()
        } else {
            field.len()..field.len()
        });
        let insert: String = text.chars().filter(|c| !c.is_control()).take(256).collect();
        if field.len() - r.len() + insert.len() > 1024 {
            return;
        }
        let start = field[..r.start].encode_utf16().count();
        field.replace_range(r, &insert);
        self.marked = (!insert.is_empty()).then(|| start..start + insert.encode_utf16().count());
        window.notify_text_input_changed(&self.focus);
        self.edited(cx)
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        b: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(e) = &self.editor
            && let Some((bounds, line)) = self.field_layouts.get(&e.focus)
            && line.text.as_ref() == e.text(e.focus)
        {
            let span = range(&line.text, r);
            return Some(Bounds::from_corners(
                point(bounds.left() + line.x_for_index(span.start), bounds.top()),
                point(bounds.left() + line.x_for_index(span.end), bounds.bottom()),
            ));
        }
        Some(b)
    }
    fn character_index_for_point(
        &mut self,
        pos: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let e = self.editor.as_ref()?;
        let index = self.field_index(e.focus, pos.x);
        Some(e.text(e.focus)[..index].encode_utf16().count())
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn a_composition_after_an_emoji_replaces_the_marked_text() {
    let s = "🚀a";
    assert_eq!(&s[range(s, 2..3)], "a");
}
