//! Workspace actions for one terminal. Display names never change the
//! destination, and the search string never crosses the PTY boundary.
use super::*;
use omassh_terminal::{Direction, FindStatus, LoginChanged, Output, TerminalView};
use unicode_segmentation::UnicodeSegmentation;

pub fn valid_name(name: &str) -> bool {
    !name.contains(char::is_control) && name.graphemes(true).count() <= 64 && name.len() <= 1024
}

impl Shell {
    pub fn bind_session(&mut self, id: Id, view: Entity<TerminalView>, cx: &mut Context<Self>) {
        cx.subscribe(&view, move |s, _, _: &Output, cx| {
            if s.record_output(id)
                || (s.overlay == Some(Overlay::Activity) && s.activity.peeking(id))
            {
                cx.notify()
            }
        })
        .detach();
        cx.subscribe(&view, move |s, _, _: &FindStatus, cx| {
            if s.overlay == Some(Overlay::Find(id)) {
                cx.notify()
            }
        })
        .detach();
        cx.subscribe(&view, |_, _, _: &LoginChanged, cx| cx.notify())
            .detach();
        view.update(cx, |t, _| t.use_option_as_alt(self.prefs.option_as_alt));
        self.terminals.insert(id, view);
    }

    pub fn record_output(&mut self, id: Id) -> bool {
        if self.window_active && self.ws.active() == Some(id) {
            return false;
        }
        self.ws
            .sessions
            .get_mut(&id)
            .is_some_and(|session| !std::mem::replace(&mut session.unread, true))
    }

    pub fn mark_read(&mut self) {
        if let Some(session) = self.active_mut() {
            session.unread = false
        }
    }

    pub fn can_reconnect(&self, id: Id, cx: &App) -> bool {
        self.resume.is_some()
            && !self.ending.contains(&id)
            && matches!(
                self.session_state(id, cx),
                Some(State::Ended(_) | State::Lost)
            )
    }

    pub fn review_target(
        &self,
        overlay: Option<Overlay>,
    ) -> Option<(Id, Option<Axis>, Option<Id>)> {
        match overlay? {
            Overlay::Review(host, axis) => Some((host, axis, None)),
            Overlay::Recover(id) => Some((self.ws.sessions.get(&id)?.host?, None, Some(id))),
            _ => None,
        }
    }

    pub fn recovery(&self, id: Id, cx: &App) -> Option<Cmd> {
        // Starting a shell again is a new pane, not a review of a host.
        if self.ws.is_local(id) {
            return None;
        }
        if self.can_reconnect(id, cx) {
            Some(Cmd::Show(Overlay::Recover(id)))
        } else if self.session_state(id, cx) == Some(State::Unavailable)
            && !self.ending.contains(&id)
        {
            Some(Cmd::Reattach(id))
        } else {
            None
        }
    }

    pub fn update_find(&mut self, id: Id, step: Option<Direction>, cx: &mut Context<Self>) {
        if let Some(t) = self.terminals.get(&id) {
            t.update(cx, |view, cx| view.find(&self.query, step, cx));
        }
    }
    pub fn close_find(&mut self, id: Id, cx: &mut Context<Self>) {
        if let Some(session) = self.ws.sessions.get_mut(&id) {
            session.last_find = std::mem::take(&mut self.query);
        }
        self.update_find(id, None, cx);
    }

    pub fn save_name(&mut self, id: Id, cx: &mut Context<Self>) {
        let name = self.query.trim();
        if !valid_name(name) {
            return;
        }
        let Some(session) = self.ws.sessions.get_mut(&id) else {
            return;
        };
        let label = if name == session.connection.name {
            String::new()
        } else {
            name.into()
        };
        let previous = std::mem::replace(&mut session.name, label);
        if self
            .resume
            .as_mut()
            .is_some_and(|file| file.save(&self.ws).is_err())
        {
            self.ws.sessions.get_mut(&id).unwrap().name = previous;
            self.connect_error = Some("Could not save the name. Check folder permissions.");
            cx.notify();
            return;
        }
        self.dispatch(Cmd::Dismiss, cx);
    }

    pub fn session_choices(&self, cx: &App, items: &mut Vec<(usize, Choice)>) {
        for (&id, s) in self.ws.sessions.iter().rev() {
            let h = &s.connection;
            let location = match self.ws.location(id) {
                Some((space, i)) if self.ws.spaces.items.len() > 1 => {
                    format!("{} · Tab {}", self.ws.spaces.items[space].name, i + 1)
                }
                Some((_, i)) => format!("Tab {}", i + 1),
                None => "Detached".into(),
            };
            let status = self.session_label(id, cx).unwrap_or("Session");
            let hint = format!(
                "{}{} · {}",
                if s.unread { "Unread · " } else { "" },
                status,
                location
            );
            let searchable = format!(
                "{} #{id} {} {} {} {hint}",
                s.title(),
                h.name,
                h.addr,
                h.user
            );
            let Some(score) = workspace::score(&searchable, &self.query) else {
                continue;
            };
            let detail = if s.name.is_empty() { &h.addr } else { &h.name };
            items.push((
                score,
                Choice {
                    label: format!("{}   #{id}   ·   {detail}", s.title()),
                    hint,
                    icon: Icon::Term,
                    cmd: Cmd::Focus(id),
                },
            ));
        }
    }
}

impl Shell {
    pub(crate) fn query_field(&self, placeholder: &'static str, cx: &Context<Self>) -> Div {
        use theme::*;
        let c = self.prefs.colors();
        row()
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(28.))
            .px(px(8.))
            .rounded(px(6.))
            .bg(rgb(c.base))
            .border_1()
            .border_color(rgb(c.blue))
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_size(px(13.))
                    .when(self.query_selected, |d| {
                        d.bg(rgb(c.selected)).text_color(rgb(c.blue))
                    })
                    .when(self.query.is_empty(), |d| d.text_color(rgb(c.dim)))
                    .child(if self.query.is_empty() {
                        placeholder.to_owned()
                    } else if self.query_selected {
                        self.query.clone()
                    } else {
                        format!("{}▏", self.query)
                    }),
            )
            .child(self.input_target(cx))
    }

    pub fn find_bar(&self, id: Id, width: f32, cx: &mut Context<Self>) -> Div {
        use omassh_terminal::Direction::*;
        use theme::*;
        let c = self.prefs.colors();
        let result = self.terminals[&id].read(cx).find_status;
        let label = if self.query.is_empty() {
            String::new()
        } else if result.failed {
            "Unavailable".into()
        } else if result.pending {
            "Searching…".into()
        } else if result.total == 0 {
            "No matches".into()
        } else {
            format!("{} / {}", result.current, result.total)
        };
        row()
            .flex_none()
            .h(px(38.))
            .px(px(6.))
            .gap(px(3.))
            .bg(rgb(c.raised))
            .when(width > 410., |d| {
                d.child(icon(Icon::Search).mx(px(5.)).text_color(rgb(c.blue)))
            })
            .child(self.query_field("Find in terminal", cx))
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .mx(px(4.))
                    .text_color(rgb(if !result.pending && result.total == 0 {
                        c.amber
                    } else {
                        c.muted
                    }))
                    .child(label),
            )
            .when(width > 270., |d| {
                d.child(self.tool("older", "Older match", Icon::Up, Cmd::Step(Older), cx))
                    .child(self.tool("newer", "Newer match", Icon::Down, Cmd::Step(Newer), cx))
            })
            .child(self.tool("close-find", "Close search", Icon::Close, Cmd::Dismiss, cx))
    }

    pub fn rename_dialog(&self, id: Id, cx: &mut Context<Self>) -> Div {
        use theme::*;
        let c = self.prefs.colors();
        let s = &self.ws.sessions[&id];
        let valid = valid_name(self.query.trim());
        let message = if !valid {
            "Use at most 64 characters."
        } else {
            self.connect_error
                .unwrap_or("Clear the name to use the host name again.")
        };
        col()
            .w(px(408.))
            .p(px(18.))
            .gap(px(12.))
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(Icon::Term).text_color(rgb(c.blue)))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .child("Rename session"),
                    )
                    .child(spacer())
                    .child(self.tool("close-rename", "Close", Icon::Close, Cmd::Dismiss, cx)),
            )
            .child(div().truncate().text_color(rgb(c.muted)).child(format!(
                "#{}   ·   {}   ·   {}",
                id, s.connection.name, s.connection.addr
            )))
            .child(row().child(self.query_field("Session name", cx)))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(if valid && self.connect_error.is_none() {
                        c.muted
                    } else {
                        c.amber
                    }))
                    .child(message),
            )
            .child(
                row()
                    .gap(px(8.))
                    .child(spacer())
                    .child(
                        self.button("cancel-name", "Cancel", Cmd::Dismiss, cx)
                            .h(px(30.))
                            .px(px(10.))
                            .child("Cancel"),
                    )
                    .child(
                        self.button("save-name", "Save name", Cmd::SaveName(id), cx)
                            .h(px(30.))
                            .px(px(10.))
                            .gap(px(8.))
                            .bg(rgb(c.selected))
                            .text_color(rgb(c.blue))
                            .when(!valid, |d| d.opacity(0.45))
                            .child("Save name")
                            .child(key("↵", c)),
                    ),
            )
    }
}
