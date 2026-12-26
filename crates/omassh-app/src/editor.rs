//! All editor events, including shortcut dispatch, stay inside the modal.
use super::*;
use crate::catalog::{Method, Resolved};
use crate::theme::*;
use omassh_core::tunnel::Forward;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormAction {
    Save,
    AddCredential,
    BrowseKey,
    GenerateKey,
    Cancel,
    Toggle(Field),
    Choose(usize),
    Method(Method),
    Forward(Forward),
    Delete,
    Confirm,
}

impl Shell {
    pub(crate) fn scroll_field(&self) {
        if let Some(e) = &self.editor
            && let Some(index) = e.rows().iter().position(|r| r.contains(&e.focus))
        {
            self.form_scroll.scroll_to_item(index);
        }
    }

    pub fn revalidate(&mut self) {
        if let Some(e) = &mut self.editor
            && !e.errors.is_empty()
        {
            let errors = e.candidate(&self.ws.catalog).err().unwrap_or_default();
            e.errors.retain(|field, _| errors.contains_key(field));
            for (field, msg) in &mut e.errors {
                *msg = errors[field];
            }
        }
    }

    pub fn form_action(&mut self, action: FormAction, cx: &mut Context<Self>) {
        use FormAction::*;
        self.key_task = None;
        let Some(e) = &mut self.editor else { return };
        self.marked = None;
        let data = &self.ws.catalog;
        match action {
            Cancel if e.deleting || e.blocked.is_some() => {
                e.deleting = false;
                e.blocked = None;
            }
            Cancel if e.picker.is_some() => e.picker = None,
            Cancel => return self.dispatch(Cmd::Dismiss, cx),
            BrowseKey | GenerateKey => return self.choose_key(action == GenerateKey, cx),
            AddCredential => {
                let mut child = Editor::new(data, Kind::Credential, None);
                let name = e.value(Field::Credential);
                if !name.is_empty() && data.named(Kind::Credential, name).is_none() {
                    child.values.insert(Field::Name, name.to_string());
                    child.focus_on(Field::Method);
                }
                self.parent_editor = self.editor.replace(child);
                self.field_layouts.clear();
            }
            Delete => {
                e.picker = None;
                e.deleting = true;
                if e.kind == Kind::Tunnel
                    && e.id.is_some_and(|id| {
                        self.resume
                            .as_ref()
                            .is_some_and(|w| w.tunnels.contains_key(&id))
                    })
                {
                    e.blocked = Some("Stop the tunnel or clear its failure before deleting it.");
                }
                if e.kind == Kind::Host
                    && self
                        .resume
                        .as_ref()
                        .is_some_and(|file| file.tunnels.values().any(|h| Some(h.host) == e.id))
                {
                    e.blocked = Some("Stop or clear this host’s tunnels before deleting it.");
                }
                if e.kind == Kind::Host && self.files.as_ref().is_some_and(|f| Some(f.host) == e.id)
                {
                    e.blocked = Some("Disconnect Files before deleting this host.");
                }
                if e.kind == Kind::Host && self.ws.sessions.values().any(|s| s.host == e.id) {
                    e.blocked = Some("End this host’s sessions before deleting it.");
                }
            }
            Confirm => {
                if let Some(id) = e.id
                    && e.deleting
                    && e.blocked.is_none()
                {
                    let mut next = data.clone();
                    match next.remove(e.kind, id) {
                        Ok(()) => {
                            return self.persist(next, id, cx);
                        }
                        Err(reason) => e.blocked = Some(reason),
                    }
                }
            }
            Save => match e.candidate(data) {
                Ok((next, id)) => {
                    return self.persist(next, id, cx);
                }
                Err(errors) => {
                    let field = e.fields().find(|f| errors.contains_key(f)).unwrap();
                    e.errors = errors;
                    e.focus_on(field);
                    e.selection.anchor = 0;
                }
            },
            Toggle(f) => {
                let open = e.focus != f || e.picker.is_none();
                e.focus_on(f);
                if open {
                    let choices = e.choices(data);
                    let current = choices
                        .iter()
                        .position(|v| !v.is_empty() && v == e.text(f))
                        .unwrap_or(0);
                    e.picker = Some(current);
                    self.picker.scroll_to_item(current);
                    if f == Field::Key {
                        self.scan_keys(cx);
                    }
                }
            }
            Choose(i) => e.choose(data, i),
            Forward(kind) => {
                e.forward = kind;
                e.errors.remove(&Field::Destination);
                e.focus_on(Field::Method);
            }
            Method(method) => e.set_method(method),
        }
        self.revalidate();
        self.scroll_field();
        cx.notify()
    }

    pub fn editor_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use FormAction::*;
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let shortcut = m.secondary(cx);
        let e = self.editor.as_mut().unwrap();
        if self.marked.is_some() {
            if key == "escape" {
                self.marked = None;
                cx.notify();
                return true;
            }
            return false;
        }
        let field = e.focus;
        let action = if e.deleting {
            match key {
                "escape" => Cancel,
                "enter" if e.blocked.is_none() => Confirm,
                "enter" => Cancel,
                _ => return true,
            }
        } else if key == "escape" {
            Cancel
        } else if shortcut && key == "o" && field == Field::Key {
            BrowseKey
        } else if (shortcut || m.control) && key == "g" && field == Field::Key {
            GenerateKey
        } else if shortcut && key == "n" && field == Field::Credential {
            AddCredential
        } else if shortcut && (key == "s" || key == "enter") {
            Save
        } else if shortcut && key == "backspace" && m.shift && e.id.is_some() {
            Delete
        } else if key == "tab" {
            if let Err(errors) = e.candidate(&self.ws.catalog)
                && let Some(msg) = errors.get(&field)
            {
                e.errors.insert(field, *msg);
            }
            e.advance(m.shift);
            self.scroll_field();
            cx.notify();
            return true;
        } else if field == Field::Method
            && matches!(key, "left" | "right" | "up" | "down" | "space")
        {
            let next = |index| workspace::wrap(index, 3, matches!(key, "left" | "up"));
            if e.kind == Kind::Tunnel {
                let all = omassh_core::tunnel::Forward::ALL;
                Forward(all[next(all.iter().position(|v| *v == e.forward).unwrap())])
            } else {
                let all = catalog::Method::ALL;
                Method(all[next(all.iter().position(|v| *v == e.method).unwrap())])
            }
        } else if field.offers_choices() && matches!(key, "down" | "up") {
            if let Some(i) = e.picker {
                let count = e.choices(&self.ws.catalog).len();
                let next = workspace::wrap(i, count, key == "up");
                e.picker = Some(next);
                self.picker.scroll_to_item(next);
                cx.notify();
                return true;
            }
            Toggle(field)
        } else if let Some(i) = e.picker
            && (key == "enter" || key == "space" && field == Field::Tags)
        {
            if field == Field::Tags && key == "enter" {
                Cancel
            } else {
                Choose(i)
            }
        } else if key == "enter" {
            Save
        } else if field == Field::Method {
            return true;
        } else {
            match key {
                "a" if shortcut => {
                    e.selection.anchor = 0;
                    e.selection.caret = e.text(field).len();
                }
                "v" if shortcut => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.replace_text_in_range(None, &text, window, cx);
                    }
                    return true;
                }
                "c" | "x" if shortcut => {
                    let range = e.selection.range();
                    if field != Field::Password && !range.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            e.text(field)[range.clone()].to_owned(),
                        ));
                        if key == "x" {
                            e.replace(range, "");
                        }
                    }
                }
                "left" | "right" | "home" | "end" => {
                    let left = matches!(key, "left" | "home");
                    let range = e.selection.range();
                    let edge = shortcut || matches!(key, "home" | "end");
                    let pos = if !edge && !m.shift && !range.is_empty() {
                        if left { range.start } else { range.end }
                    } else {
                        e.step(left, edge)
                    };
                    e.selection.move_to(pos, m.shift);
                }
                "u" if m.control => e.replace(0..e.text(field).len(), ""),
                "backspace" | "delete" => {
                    if e.selection.range().is_empty() {
                        let pos = e.step(key == "backspace", shortcut);
                        e.selection.move_to(pos, true);
                    }
                    e.replace(e.selection.range(), "");
                }
                _ => return false,
            }
            e.picker = None;
            self.revalidate();
            window.notify_text_input_changed(&self.focus);
            cx.notify();
            return true;
        };
        self.form_action(action, cx);
        true
    }

    pub fn field_index(&self, field: Field, x: Pixels) -> usize {
        let Some(e) = &self.editor else { return 0 };
        let value = e.text(field);
        if let Some((bounds, line)) = self.field_layouts.get(&field)
            && line.text.as_ref() == value
        {
            return line.closest_index_for_x(x - bounds.left());
        }
        value.len()
    }

    fn field_mouse(
        &mut self,
        f: Field,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = self.field_index(f, ev.position.x);
        let Some(e) = &mut self.editor else { return };
        if e.focus != f {
            e.focus_on(f);
        }
        e.picker = None;
        self.marked = None;
        if ev.click_count > 1 {
            e.selection.anchor = 0;
            e.selection.caret = e.text(f).len();
        } else {
            e.selection.move_to(pos, ev.modifiers.shift);
            self.drag = Some(Drag::SelectText(f));
        }
        window.notify_text_input_changed(&self.focus);
        cx.stop_propagation();
        cx.notify();
    }
}

// Measure the text once for painting and mouse selection together. Byte counts
// alone can't place a caret in proportional text, especially after an emoji.
impl Shell {
    fn text_line(
        &self,
        e: &Editor,
        field: Field,
        placeholder: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let c = self.prefs.colors();
        let active = e.focus == field;
        let caret = e.selection.caret;
        let selection = e.selection.range();
        let empty = e.text(field).is_empty();
        let text: SharedString = if empty {
            placeholder.into()
        } else {
            e.text(field).to_owned().into()
        };
        let focus = self.focus.clone();
        let entity = cx.entity();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let style = window.text_style();
                let run = TextRun {
                    len: text.len(),
                    font: style.font(),
                    color: rgb(if empty { c.dim } else { c.text }).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(text, px(13.), &[run], None);
                let x = if empty || !active {
                    px(0.)
                } else {
                    line.x_for_index(caret)
                };
                let shift = (x + px(3.) - bounds.size.width).max(px(0.));
                let origin = point(bounds.left() - shift, bounds.top());
                window.with_content_mask(Some(ContentMask { bounds }), |w| {
                    if active && !selection.is_empty() && !empty {
                        let left = origin.x + line.x_for_index(selection.start);
                        let right = origin.x + line.x_for_index(selection.end);
                        w.paint_quad(fill(
                            Bounds::from_corners(
                                point(left, bounds.top()),
                                point(right, bounds.bottom()),
                            ),
                            rgb(c.selected),
                        ));
                    }
                    let _ = line.paint(origin, bounds.size.height, TextAlign::Left, None, w, cx);
                    if active && selection.is_empty() {
                        w.paint_quad(fill(
                            Bounds::new(
                                point(origin.x + x, bounds.top() + px(1.)),
                                size(px(1.5), bounds.size.height - px(2.)),
                            ),
                            rgb(c.blue),
                        ));
                    }
                });
                if active {
                    window.handle_input(
                        &focus,
                        ElementInputHandler::new(bounds, entity.clone()),
                        cx,
                    );
                }
                entity.update(cx, |shell, _| {
                    shell
                        .field_layouts
                        .insert(field, (Bounds::new(origin, bounds.size), line));
                });
            },
        )
        .flex_1()
        .min_w_0()
        .h(px(19.))
    }

    fn placeholder(&self, e: &Editor, f: Field, r: &Resolved) -> String {
        use Field::*;
        let inherited = match f {
            Credential => Some(&r.credential),
            User => Some(&r.user),
            Key => Some(&r.key),
            Jump => Some(&r.jump),
            AtLogin => Some(&r.at_login),
            _ => None,
        };
        if let Some(v) = inherited
            && v.from.is_some()
        {
            return v.text.clone();
        }
        match f {
            Name => match e.kind {
                Kind::Tunnel => "Tunnel",
                Kind::Host => "web-03",
                Kind::Group => "Infrastructure",
                Kind::Credential => "Release engineer",
            },
            TunnelHost => "Choose a saved host",
            Listen if e.forward == Forward::Dynamic => "1080",
            Listen => "5432 or 127.0.0.1:5432",
            Destination if e.forward == Forward::Remote => "localhost:3000",
            Destination => "db.internal:5432",
            Address => "Hostname or IP address",
            Port => "22",
            Group if e.kind == Kind::Group => "Top level",
            Group => "Choose or create",
            Tags => "api, nginx",
            Credential => "None",
            User if e.kind == Kind::Credential && e.method != catalog::Method::Key => "Username",
            User => "Default user",
            Key => "~/.ssh/id_ed25519",
            Jump => "Direct connection",
            AtLogin => "No snippet",
            Password if e.existing_password(&self.ws.catalog) => {
                "Leave blank to keep the saved password"
            }
            Password => "Save in the system keychain",
            Method => "",
        }
        .into()
    }

    fn editor_field(
        &self,
        e: &Editor,
        f: Field,
        r: &Resolved,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = self.prefs.colors();
        let active = e.focus == f;
        let error = e.errors.get(&f);
        let accent = if error.is_some() {
            c.amber
        } else if active {
            c.blue
        } else {
            c.line
        };
        let label = f.label(e.kind);
        let mut field = col()
            .min_w_0()
            .gap(px(if compact { 3. } else { 5. }))
            .when(f == Field::Port, |d| d.w(px(100.)).flex_none())
            .when(f != Field::Port, |d| d.flex_1());
        let mut caption = row()
            .text_size(px(12.))
            .h(px(16.))
            .gap(px(5.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(if error.is_some() || active {
                accent
            } else {
                c.muted
            }))
            .child(label);
        if matches!(
            f,
            Field::Name | Field::Listen | Field::Destination | Field::TunnelHost
        ) || f == Field::Address
            || e.kind == Kind::Credential
                && (f == Field::Key
                    || f == Field::User && e.method != Method::Key
                    || f == Field::Password && !e.existing_password(&self.ws.catalog))
        {
            caption = caption.child(div().text_color(rgb(c.dim)).child("*"));
        }
        if f == Field::Group
            && e.kind == Kind::Host
            && !e.value(f).is_empty()
            && self.ws.catalog.named(Kind::Group, e.value(f)).is_none()
        {
            caption = caption.child(div().text_color(rgb(c.green)).child("· New group"));
        }
        if f == Field::Key {
            caption = caption
                .child(spacer())
                .child(
                    self.button(
                        "browse-key",
                        "Browse for private key",
                        Cmd::Form(FormAction::BrowseKey),
                        cx,
                    )
                    .px(px(4.))
                    .text_color(rgb(c.blue))
                    .child(if active && !compact {
                        if cfg!(target_os = "macos") {
                            "Browse  ⌘O"
                        } else {
                            "Browse  Ctrl O"
                        }
                    } else {
                        "Browse"
                    }),
                )
                .child(
                    self.button(
                        "generate-key",
                        "Generate Ed25519 key",
                        Cmd::Form(FormAction::GenerateKey),
                        cx,
                    )
                    .px(px(4.))
                    .text_color(rgb(c.blue))
                    .child(if active && !compact {
                        if cfg!(target_os = "macos") {
                            "Generate  ⌘G"
                        } else {
                            "Generate  Ctrl G"
                        }
                    } else {
                        "Generate"
                    }),
                );
        }
        field = field.child(caption);
        if f == Field::Method {
            let mut selector = row()
                .gap(px(2.))
                .w_full()
                .h(px(if compact { 30. } else { 34. }))
                .p(px(2.))
                .bg(rgb(c.base))
                .border_1()
                .border_color(rgb(accent))
                .rounded(px(7.));
            for index in 0..3 {
                let (label, picked, action) = if e.kind == Kind::Tunnel {
                    let f = Forward::ALL[index];
                    (f.label(), e.forward == f, FormAction::Forward(f))
                } else {
                    let m = Method::ALL[index];
                    (m.label(), e.method == m, FormAction::Method(m))
                };
                selector = selector.child(
                    self.button(label, label, Cmd::Form(action), cx)
                        .flex_1()
                        .h_full()
                        .justify_center()
                        .text_size(px(12.))
                        .text_color(rgb(if picked { c.blue } else { c.muted }))
                        .when(picked, |d| {
                            d.bg(rgb(c.selected)).font_weight(FontWeight::MEDIUM)
                        })
                        .child(label),
                );
            }
            return field.child(selector);
        }
        let mut input = row()
            .w_full()
            .h(px(if compact { 30. } else { 34. }))
            .rounded(px(6.))
            .bg(rgb(c.base))
            .border_1()
            .border_color(rgb(accent))
            .pl(px(10.))
            .pr(px(if f.offers_choices() { 4. } else { 10. }))
            .gap(px(4.))
            .child(
                row()
                    .id(("field", f as usize))
                    .debug_selector(|| label.into())
                    .role(if f == Field::Password {
                        Role::PasswordInput
                    } else {
                        Role::TextInput
                    })
                    .aria_label(label)
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev, w, cx| this.field_mouse(f, ev, w, cx)),
                    )
                    .child(self.text_line(e, f, self.placeholder(e, f, r), cx)),
            );
        if f.offers_choices() {
            let opened = active && e.picker.is_some();
            let title = format!("Choose {}", label.to_lowercase());
            input = input.child(
                self.button(
                    ("choose", f as usize),
                    title,
                    Cmd::Form(FormAction::Toggle(f)),
                    cx,
                )
                .size(px(24.))
                .justify_center()
                .flex_none()
                .when(opened, |d| d.bg(rgb(c.selected)))
                .child(icon(Icon::Down).size(px(14.)).text_color(rgb(if opened {
                    c.blue
                } else {
                    c.dim
                }))),
            );
        }
        field = field.child(input);
        if let Some(message) = error {
            field = field.child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(c.amber))
                    .child(*message),
            );
        }
        field
    }

    fn preview_row(&self, ic: Icon, label: &'static str, value: &str, source: Option<&str>) -> Div {
        let c = self.prefs.colors();
        col()
            .gap(px(3.))
            .flex_none()
            .child(
                row()
                    .gap(px(7.))
                    .text_color(rgb(c.dim))
                    .text_size(px(12.))
                    .child(icon(ic).size(px(14.)).text_color(rgb(c.dim)))
                    .child(label)
                    .when_some(source, |d, source| {
                        d.child(spacer()).child(
                            div()
                                .truncate()
                                .text_color(rgb(c.blue))
                                .min_w_0()
                                .child(format!("← {source}")),
                        )
                    }),
            )
            .child(div().pl(px(21.)).truncate().child(value.to_owned()))
    }

    fn editor_preview(
        &self,
        e: &Editor,
        r: &Resolved,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = self.prefs.colors();
        let data = &self.ws.catalog;
        let mut pane = col()
            .min_h_0()
            .w(px(272.))
            .flex_none()
            .bg(rgb(c.chrome))
            .border_l_1()
            .border_color(rgb(c.line))
            .p(px(if compact { 12. } else { 19. }))
            .gap(px(if compact { 8. } else { 16. }));
        let heading = |label: &str| {
            div()
                .text_color(rgb(c.dim))
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(11.))
                .child(label.to_owned())
        };
        let note = |text: String| {
            div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(rgb(c.muted))
                .child(text)
        };
        if let Some(index) = e.picker {
            let tags = crate::form::tags(e.text(Field::Tags));
            let options = e.choices(data);
            let mut list = col()
                .id("suggestions")
                .track_scroll(&self.picker)
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .gap(px(2.));
            for (i, value) in options.iter().enumerate() {
                let selected = if e.focus == Field::Tags {
                    tags.iter().any(|tag| catalog::same(tag, value))
                } else if e.focus == Field::Key {
                    e.value(e.focus) == value
                } else {
                    catalog::same(e.value(e.focus), value)
                };
                let name = if value.is_empty() {
                    "Clear field"
                } else {
                    value.as_str()
                };
                list = list.child(
                    self.button(
                        ("suggestion", i),
                        name,
                        Cmd::Form(FormAction::Choose(i)),
                        cx,
                    )
                    .h(px(32.))
                    .flex_none()
                    .gap(px(4.))
                    .px(px(8.))
                    .when(i == index, |d| {
                        d.bg(rgb(c.selected)).text_color(rgb(c.blue))
                    })
                    .child(div().min_w_0().flex_1().truncate().child(name.to_owned()))
                    .when(selected, |d| {
                        d.child(icon(Icon::Check).size(px(14.)).text_color(rgb(c.green)))
                    }),
                );
            }
            if options.is_empty() {
                list = list.child(note("Enter tags separated by commas.".into()));
            }
            if e.focus == Field::AtLogin && data.snippets.is_empty() {
                list = list.child(note(
                    "Save a script under Snippets first. Then choose it here.".into(),
                ));
            }
            return pane
                .child(heading(&e.focus.label(e.kind).to_uppercase()))
                .child(list)
                .when(e.focus == Field::Credential, |d| {
                    d.child(
                        self.button(
                            "inline-credential",
                            "New credential",
                            Cmd::Form(FormAction::AddCredential),
                            cx,
                        )
                        .h(px(32.))
                        .flex_none()
                        .px(px(8.))
                        .gap(px(7.))
                        .text_color(rgb(c.blue))
                        .child(icon(Icon::Plus).size(px(14.)).text_color(rgb(c.blue)))
                        .child("New credential")
                        .child(spacer())
                        .child(key(
                            if cfg!(target_os = "macos") {
                                "⌘ N"
                            } else {
                                "Ctrl N"
                            },
                            c,
                        )),
                    )
                })
                .child(note(
                    if e.focus == Field::Tags {
                        "Space toggles a tag. Enter finishes."
                    } else {
                        "↑ ↓  Select      ↵  Apply      Esc  Back"
                    }
                    .into(),
                ));
        }
        let mut details = col()
            .id("profile-details")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(if compact { 6. } else { 10. }));
        if e.kind == Kind::Tunnel {
            details = details
                .child(heading("TUNNEL PREVIEW"))
                .child(note(e.forward.explanation().into()));
            if let Ok(rule) = e.tunnel(data) {
                details = details
                    .child(self.preview_row(
                        Icon::Server,
                        "Via",
                        &data.hosts[&rule.host].name,
                        None,
                    ))
                    .child(self.preview_row(Icon::Route, "Listen", &rule.listen_text(), None))
                    .child(self.preview_row(Icon::Right, "Destination", &rule.destination(), None));
                if rule.exposed() {
                    details = details.child(
                        div()
                            .text_color(rgb(c.amber))
                            .child("Other machines may reach this port."),
                    );
                }
            }
            return pane.child(details).child(note(
                "Save the rule first. Start or restart it from Tunnels.".into(),
            ));
        } else if e.kind == Kind::Credential {
            let mut refs = Vec::new();
            if let Some(id) = e.id {
                refs.extend(
                    data.groups
                        .values()
                        .filter(|g| g.profile.credential == Some(id))
                        .map(|g| g.name.as_str()),
                );
                refs.extend(
                    data.hosts
                        .values()
                        .filter(|h| h.profile.credential == Some(id))
                        .map(|h| h.name.as_str()),
                );
            }
            let assigned = if refs.is_empty() {
                "No hosts or groups".to_owned()
            } else {
                refs.join(", ")
            };
            let hint = match e.method {
                Method::Key => "Enter a file path. OpenSSH reads the key when you connect.",
                Method::Agent => self.agent_hint(),
                Method::Password => "Stored in the system keychain.",
            };
            details = details
                .child(heading("CREDENTIAL"))
                .child(self.preview_row(Icon::Key, "Method", e.method.label(), None))
                .child(self.preview_row(Icon::Layers, "Assigned to", &assigned, None))
                .child(note(hint.into()));
        } else {
            let show = |value: &catalog::Value, fallback: &str| {
                if value.text.is_empty() {
                    fallback.to_owned()
                } else {
                    value.text.clone()
                }
            };
            details = details.child(heading(if e.kind == Kind::Host {
                "CONNECTION PREVIEW"
            } else {
                "GROUP DEFAULTS"
            }));
            if e.kind == Kind::Host {
                let addr = e.value(Field::Address);
                let port = if e.value(Field::Port).is_empty() {
                    "22"
                } else {
                    e.value(Field::Port)
                };
                let dest = if addr.is_empty() {
                    "No address yet".into()
                } else if addr.contains(':') && !addr.starts_with('[') {
                    format!("[{addr}]:{port}")
                } else {
                    format!("{addr}:{port}")
                };
                details = details.child(self.preview_row(Icon::Server, "Destination", &dest, None));
            } else {
                let count = e.id.map_or(0, |id| data.host_count(id));
                details = details.child(self.preview_row(
                    Icon::Folder,
                    "Members",
                    &format!(
                        "{count} {} including subgroups",
                        if count == 1 { "host" } else { "hosts" }
                    ),
                    None,
                ));
            }
            details = details
                .child(self.preview_row(
                    Icon::User,
                    "Username",
                    &show(&r.user, "Default user"),
                    r.user.from.as_deref(),
                ))
                .child(self.preview_row(
                    Icon::Layers,
                    "Credential",
                    &match r.method {
                        Some(method) => format!("{} · {}", r.credential.text, method.label()),
                        None => "None".to_owned(),
                    },
                    r.credential.from.as_deref(),
                ))
                .child(
                    self.preview_row(
                        Icon::Key,
                        "Private key",
                        &match r.method {
                            Some(Method::Password) => "Password login".to_owned(),
                            Some(Method::Agent) => show(&r.key, "SSH agent"),
                            _ => show(&r.key, "Default identity"),
                        },
                        r.key
                            .from
                            .as_deref()
                            .filter(|_| r.method != Some(Method::Password)),
                    ),
                )
                .child(self.preview_row(
                    Icon::Route,
                    "Jump host",
                    &show(&r.jump, "Direct connection"),
                    r.jump.from.as_deref(),
                ))
                .child(self.preview_row(
                    Icon::Script,
                    "Run at login",
                    &show(&r.at_login, "No snippet"),
                    r.at_login.from.as_deref(),
                ));
        }
        pane = pane.child(details);
        let (status, color) = if self.demo() {
            ("Demo workspace", c.amber)
        } else {
            ("Local storage", c.green)
        };
        if compact {
            return pane.child(
                row()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(color))
                    .child(dot(color))
                    .child(status),
            );
        }
        pane.child(
            col()
                .gap(px(6.))
                .pt(px(12.))
                .border_t_1()
                .border_color(rgb(c.line))
                .child(
                    row()
                        .gap(px(6.))
                        .child(dot(color))
                        .text_size(px(12.))
                        .text_color(rgb(color))
                        .child(status),
                )
                .child(note(
                    if self.demo() {
                        "Demo changes reset when you quit."
                    } else {
                        "Changes are saved on this device and apply to new sessions."
                    }
                    .into(),
                )),
        )
    }

    fn confirm_removal(&self, e: &Editor, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let id = e.id.unwrap();
        let data = &self.ws.catalog;
        let (name, explanation) = match e.kind {
            Kind::Tunnel => (
                &data.hosts[&data.tunnels[&id].host].name,
                format!(
                    "Remove the {} rule for {}.",
                    data.tunnels[&id].kind.label(),
                    data.tunnels[&id].route()
                ),
            ),
            Kind::Host => (
                &data.hosts[&id].name,
                "Remove this host from this device.".to_owned(),
            ),
            Kind::Group => (
                &data.groups[&id].name,
                format!(
                    "Direct members move up one level. This group and its subgroups contain {} host records.",
                    data.host_count(id)
                ),
            ),
            Kind::Credential => (
                &data.credentials[&id].name,
                format!(
                    "This will remove the credential from all linked hosts and groups ({}).",
                    data.profiles().filter(|p| p.credential == Some(id)).count()
                ),
            ),
        };
        col()
            .p(px(22.))
            .w(px(415.))
            .gap(px(15.))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .child(format!("Delete {} “{}”?", e.kind.label(), name)),
            )
            .child(
                div()
                    .text_color(rgb(c.muted))
                    .child(e.blocked.map(str::to_string).unwrap_or(explanation)),
            )
            .child(
                row()
                    .gap(px(10.))
                    .child(spacer())
                    .child(
                        self.button("keep", "Back", Cmd::Form(FormAction::Cancel), cx)
                            .px_3()
                            .py_2()
                            .child("Back"),
                    )
                    .when(e.blocked.is_none(), |d| {
                        d.child(
                            self.button(
                                "remove",
                                "Confirm delete",
                                Cmd::Form(FormAction::Confirm),
                                cx,
                            )
                            .px_3()
                            .py_2()
                            .bg(rgb(c.amber))
                            .text_color(rgb(c.base))
                            .child("Delete"),
                        )
                    }),
            )
    }

    pub fn editor_modal(&self, e: &Editor, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let base = self
            .frame
            .round(div().absolute().inset_0())
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .bg(rgba(0x06080faa))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let frame = col()
            .rounded(px(12.))
            .overflow_hidden()
            .shadow_lg()
            .border_1()
            .border_color(rgb(c.line))
            .bg(rgb(c.raised));
        if e.deleting {
            return base.child(frame.child(self.confirm_removal(e, cx)));
        }
        let title = format!(
            "{} {}",
            if e.id.is_some() { "Edit" } else { "New" },
            e.kind.label()
        );
        let compact = height < 590.;
        let header = row()
            .h(px(if compact { 44. } else { 54. }))
            .flex_none()
            .px(px(19.))
            .gap(px(9.))
            .border_b_1()
            .border_color(rgb(c.line))
            .child(
                icon(match e.kind {
                    Kind::Tunnel => Icon::Route,
                    Kind::Host => Icon::Server,
                    Kind::Group => Icon::Folder,
                    Kind::Credential => Icon::Key,
                })
                .text_color(rgb(c.blue))
                .size(px(18.)),
            )
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(spacer())
            .child(self.tool(
                "close-editor",
                "Close editor",
                Icon::Close,
                Cmd::Dismiss,
                cx,
            ));
        let r = self.ws.catalog.resolve(&e.profile(&self.ws.catalog));
        let mut fields = col()
            .id("editor-fields")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.form_scroll)
            .px(px(21.))
            .py(px(if compact { 9. } else { 18. }))
            .gap(px(if compact { 7. } else { 13. }));
        for group in e.rows() {
            let mut line = row().items_start().w_full().flex_none().gap(px(12.));
            for &f in *group {
                line = line.child(self.editor_field(e, f, &r, compact, cx));
            }
            fields = fields.child(line);
        }
        let max_height: f32 = match e.kind {
            Kind::Host | Kind::Group => 464.,
            Kind::Credential | Kind::Tunnel => 334.,
        };
        let extra = e
            .rows()
            .iter()
            .filter(|row| row.iter().any(|f| e.errors.contains_key(f)))
            .count() as f32
            * 22.;
        let available = height - if compact { 116. } else { 152. };
        let body = div()
            .flex()
            .flex_row()
            .items_stretch()
            .h(px((max_height + extra).min(available)))
            .flex_none()
            .child(fields)
            .child(self.editor_preview(e, &r, compact, cx));
        let mut footer = row()
            .border_t_1()
            .border_color(rgb(c.line))
            .h(px(if compact { 48. } else { 58. }))
            .flex_none()
            .px(px(18.))
            .gap(px(7.))
            .text_size(px(12.))
            .text_color(rgb(c.dim));
        if e.id.is_some() {
            footer = footer.child(
                self.tool(
                    "delete",
                    "Delete",
                    Icon::Trash,
                    Cmd::Form(FormAction::Delete),
                    cx,
                )
                .mr(px(5.)),
            );
        }
        if let Some(reason) = e.save_error {
            footer = footer.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(c.amber))
                    .child(reason),
            );
        } else if e.errors.is_empty() {
            footer = footer.child(key("Tab", c)).child("Next field");
            if e.focus.offers_choices() {
                footer = footer.child(key("↓", c)).child("Suggestions");
            }
            if e.focus == Field::Method {
                footer = footer.child(key("← →", c)).child("Change method");
            }
        } else {
            footer = footer.child(
                div()
                    .text_color(rgb(c.amber))
                    .child(if e.errors.len() == 1 {
                        "Check the highlighted field".into()
                    } else {
                        format!("Check {} highlighted fields", e.errors.len())
                    }),
            );
        }
        footer = footer
            .child(spacer())
            .child(
                self.button("cancel", "Cancel", Cmd::Dismiss, cx)
                    .h(px(32.))
                    .px(px(10.))
                    .gap(px(8.))
                    .text_color(rgb(c.muted))
                    .child("Cancel")
                    .child(key("Esc", c)),
            )
            .child(
                self.button("save", "Save", Cmd::Form(FormAction::Save), cx)
                    .bg(rgb(c.blue))
                    .text_color(rgb(c.base))
                    .font_weight(FontWeight::SEMIBOLD)
                    .h(px(32.))
                    .px(px(14.))
                    .gap(px(10.))
                    .child(format!("Save {}", e.kind.label()))
                    .child(if cfg!(target_os = "macos") {
                        "⌘ S"
                    } else {
                        "Ctrl S"
                    }),
            );
        base.child(
            frame
                .w(px((width - 40.).min(744.)))
                .child(header)
                .child(body)
                .child(footer),
        )
    }
}
