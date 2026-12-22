//! Recent launches belong to the desktop profile, independently of held sessions.
use super::*;
use crate::theme::*;

impl Shell {
    pub fn load_history(&mut self) {
        if let library::Database::Local(store) = &self.database {
            match store.history() {
                Ok(history) => self.history = history,
                Err(_) => self.warning = Some("Could not read connection history.".into()),
            }
        }
    }

    pub fn record_launch(&mut self, host: Id, snapshot: &catalog::Connection, external: bool) {
        if let library::Database::Local(store) = &self.database {
            if store.record_launch(host, snapshot, external).is_err() {
                self.warning = Some("SSH started but history could not be saved.".into());
            } else {
                self.load_history();
            }
        }
    }

    pub fn erase_history(&mut self, previous: Option<Overlay>) {
        if previous != Some(Overlay::ClearHistory) {
            return;
        }
        self.overlay = Some(Overlay::History);
        if let library::Database::Local(store) = &self.database {
            if self.resume.is_none() && self.resume_warning.is_some() {
                self.warning = self.resume_warning.map(Into::into);
            } else if store.clear_history().is_ok() {
                self.history.clear();
            } else {
                self.warning = Some("Could not clear connection history.".into());
            }
        }
    }

    pub fn history_choices(&self) -> Vec<Choice> {
        self.history
            .iter()
            .filter_map(|launch| {
                let current = self.ws.catalog.hosts.get(&launch.host)?;
                let label = format!("{}   ·   {}", launch.name, launch.destination);
                let kind = if launch.external {
                    "External"
                } else {
                    "Omassh"
                };
                let hint = format!("{kind}   ·   {}", launch.local_time);
                workspace::score(&format!("{label} {hint} {}", current.name), &self.query)?;
                Some(Choice {
                    label,
                    hint,
                    icon: if launch.external {
                        Icon::Detach
                    } else {
                        Icon::Term
                    },
                    cmd: Cmd::Show(Overlay::Review(launch.host, None)),
                })
            })
            .collect()
    }

    pub fn clear_history_dialog(&self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let cancel = self
            .button("keep-history", "Cancel", Cmd::Show(Overlay::History), cx)
            .px(px(10.))
            .h(px(30.))
            .child("Cancel");
        let erase = self
            .button("erase-history", "Clear history", Cmd::EraseHistory, cx)
            .gap(px(8.))
            .px(px(10.))
            .h(px(30.))
            .bg(rgb(c.selected))
            .text_color(rgb(c.amber))
            .child("Clear history")
            .child(key(
                if cfg!(target_os = "macos") {
                    "⌘ ↵"
                } else {
                    "Ctrl ↵"
                },
                c,
            ));
        let message = "Remove all recent launches from this desktop profile. Hosts, sessions and terminal scrollback will stay in place.";
        col()
            .w(px(420.))
            .p(px(20.))
            .gap(px(16.))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Clear connection history?"),
            )
            .child(div().text_color(rgb(c.muted)).child(message))
            .child(row().gap(px(8.)).child(spacer()).child(cancel).child(erase))
    }
}
