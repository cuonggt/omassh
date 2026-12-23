use super::{Action, Note, Page, Place, Shell};
use crate::{Cmd, theme::*};
use gpui::{prelude::*, *};
use std::path::PathBuf;

fn primary(k: &str) -> String {
    format!(
        "{} {k}",
        if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl"
        }
    )
}
fn shorten(path: PathBuf) -> String {
    match dirs::home_dir().and_then(|home| Some(path.strip_prefix(home).ok()?.to_owned())) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}
fn hosts(n: usize) -> String {
    format!("{n} host{}", if n == 1 { "" } else { "s" })
}
fn caption(text: impl Into<SharedString>, c: Colors) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(px(12.))
        .text_color(rgb(c.muted))
        .child(text.into())
}
fn title(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .truncate()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

impl Shell {
    fn import_button(
        &self,
        label: impl Into<String>,
        keys: impl Into<SharedString>,
        action: Action,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = self.prefs.colors();
        let label = label.into();
        self.button(
            SharedString::from(label.clone()),
            label.clone(),
            Cmd::Import(action),
            cx,
        )
        .h(px(30.))
        .px_2()
        .gap_2()
        .flex_none()
        .text_size(px(12.))
        .child(label)
        .child(key(keys, c))
    }

    fn import_list(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.prefs.colors();
        let mut list = col()
            .id("import-hosts")
            .track_scroll(&self.picker)
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .p_2()
            .gap_1();
        for (row_index, index) in self.import_names().into_iter().enumerate() {
            let found = &self.import.found[index];
            let ruled_out = found.ruled_out();
            let ticked = self.import.chosen.contains(&index);
            list = list.child(
                self.button(
                    ("import-host", index),
                    found.name.clone(),
                    Cmd::Import(Action::Toggle(index)),
                    cx,
                )
                .h(px(36.))
                .w_full()
                .flex_none()
                .px_2()
                .gap_2()
                .when(row_index == self.choice, |d| d.bg(rgb(c.selected)))
                .child(
                    row()
                        .size(px(16.))
                        .flex_none()
                        .justify_center()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(if ticked { c.blue } else { c.dim }))
                        .when(ruled_out, |d| d.invisible())
                        .when(ticked, |d| {
                            d.bg(rgb(c.selected))
                                .child(icon(Icon::Check).text_color(rgb(c.blue)))
                        }),
                )
                .child(title(found.name.clone()).when(ruled_out, |d| d.text_color(rgb(c.dim))))
                .when(found.route != found.name, |d| {
                    d.child(caption(found.route.clone(), c))
                })
                .child(spacer())
                .when_some(found.note, |d, note| {
                    let text = match note {
                        Note::Added => "Already added".into(),
                        Note::NameUsed => "Name in use".into(),
                        Note::Unsupported => "Unsupported name".into(),
                        Note::Git => "Git service".into(),
                        Note::SameAddress(id) => {
                            format!("Same address as {}", self.ws.catalog.hosts[&id].name)
                        }
                    };
                    d.child(caption(text, c).flex_none().text_color(rgb(c.dim)))
                }),
            );
        }
        list
    }

    fn import_groups(&self, places: &[Place], cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.prefs.colors();
        let mut list = col()
            .id("import-groups")
            .track_scroll(&self.picker)
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .p_2()
            .gap_1();
        for (i, &place) in places.iter().enumerate() {
            let selected = i == self.choice;
            let (symbol, name) = match place {
                Place::Alone => (Icon::Server, "No group".into()),
                Place::Group(id) => (Icon::Folder, self.ws.catalog.path(Some(id))),
                Place::New => (
                    Icon::NewFolder,
                    format!("New group “{}”", self.query.trim()),
                ),
            };
            list = list.child(
                self.button(
                    ("import-group", i),
                    name.clone(),
                    Cmd::Import(Action::Select(i)),
                    cx,
                )
                .h(px(36.))
                .w_full()
                .flex_none()
                .px_2()
                .gap_2()
                .when(selected, |d| d.bg(rgb(c.selected)))
                .child(icon(symbol).text_color(rgb(if selected { c.blue } else { c.muted })))
                .child(title(name))
                .child(spacer())
                .child(caption(self.group_settings(place), c)),
            );
        }
        list
    }

    pub fn import_panel(&self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let panel = &self.import;
        let choosing = panel.page == Page::Hosts;
        let count = hosts(panel.chosen.len());
        let accent = |b: Stateful<Div>| b.bg(rgb(c.selected)).text_color(rgb(c.blue));
        let mut head = row()
            .flex_none()
            .h(px(48.))
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(rgb(c.line));
        let mut foot = row()
            .flex_none()
            .h(px(48.))
            .px_3()
            .gap_2()
            .border_t_1()
            .border_color(rgb(c.line));
        if !choosing {
            head = head.child(self.tool(
                "import-back",
                "Back",
                Icon::Left,
                Cmd::Import(Action::Back),
                cx,
            ));
        }
        head = head
            .child(icon(Icon::Download).text_color(rgb(c.blue)))
            .child(
                title(if choosing {
                    "Import from SSH config".into()
                } else {
                    format!("Choose a group for {count}")
                })
                .flex_none(),
            )
            .when(choosing, |d| {
                d.children(self.ssh_config().map(|path| caption(shorten(path), c)))
            })
            .child(spacer());
        let note;
        let body = if panel.found.is_empty() {
            note = None;
            let text = match panel.error {
                Some(reason) => reason,
                None if panel.reading.is_some() => "Reading your SSH config…",
                None => "No hosts here. Patterns such as *.example.com only hold settings.",
            };
            foot = foot.child(spacer()).child(
                self.button("import-close", "Close", Cmd::Dismiss, cx)
                    .h(px(30.))
                    .px_2()
                    .gap_2()
                    .text_size(px(12.))
                    .child("Close")
                    .child(key("Esc", c)),
            );
            col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .child(icon(Icon::Document).size(px(24.)).text_color(rgb(c.dim)))
                .child(caption(text, c))
        } else {
            let list = if choosing {
                note = Some(
                    "Omassh saves the name. OpenSSH looks up the rest in your config when you connect.",
                );
                head = head.child(self.import_button("All matches", primary("A"), Action::All, cx));
                foot = foot
                    .child(key("Space", c))
                    .child(caption("Toggle host", c))
                    .child(spacer())
                    .child(caption(format!("{count} selected"), c).flex_none())
                    .child(accent(self.import_button(
                        "Continue",
                        "↵",
                        Action::Next,
                        cx,
                    )));
                self.import_list(cx)
            } else {
                let places = self.import_places();
                let place = places.get(self.choice).copied();
                note = Some(
                    if place.is_some_and(|p| !self.group_settings(p).is_empty()) {
                        "This group’s settings win over the ones in your SSH config."
                    } else {
                        "OpenSSH signs in the way your SSH config says."
                    },
                );
                foot = foot.child(spacer()).when_some(place, |d, place| {
                    let label = match place {
                        Place::Alone => format!("Add {count}"),
                        Place::Group(_) => format!("Add {count} here"),
                        Place::New => format!("Create group and add {count}"),
                    };
                    d.child(accent(self.import_button(
                        label,
                        "↵",
                        Action::Save(place),
                        cx,
                    )))
                });
                self.import_groups(&places, cx)
            };
            col()
                .flex_1()
                .min_h_0()
                .child(
                    row()
                        .flex_none()
                        .h(px(46.))
                        .px_3()
                        .gap_2()
                        .border_b_1()
                        .border_color(rgb(c.line))
                        .child(icon(Icon::Search).text_color(rgb(c.muted)))
                        .child(self.query_field(
                            if choosing {
                                "Filter names, addresses or users…"
                            } else {
                                "Find a group, or name a new one…"
                            },
                            cx,
                        )),
                )
                .child(list)
        };
        head = head.child(self.tool(
            "close-import",
            "Close import",
            Icon::Close,
            Cmd::Dismiss,
            cx,
        ));
        let problem = panel.error.filter(|_| !panel.found.is_empty());
        col()
            .w(px(640.))
            .h(px(414.))
            .text_size(px(13.))
            .text_color(rgb(c.text))
            .child(head)
            .child(body)
            .when_some(problem.or(note), |d, text| {
                d.child(
                    caption(text, c)
                        .flex_none()
                        .px_3()
                        .py_2()
                        .border_t_1()
                        .border_color(rgb(c.line))
                        .when(problem.is_some(), |d| d.text_color(rgb(c.amber))),
                )
            })
            .child(foot)
    }
}
