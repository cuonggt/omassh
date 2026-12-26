use super::{Action as A, Cmd, Page, Shell, State, run};
use crate::theme::*;
use gpui::{prelude::*, *};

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
fn hosts(n: usize) -> String {
    format!("{n} host{}", if n == 1 { "" } else { "s" })
}
fn caption(text: impl Into<SharedString>, c: Colors) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(c.muted))
        .truncate()
        .child(text.into())
}
fn heading(name: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .min_w_0()
        .truncate()
        .child(name.into())
}

/// Laid out for reading. What runs is always the saved script.
pub fn script_text(code: &str) -> String {
    code.replace("\r\n", "\n").replace('\t', "    ")
}

impl Shell {
    fn snippet_button(
        &self,
        label: &'static str,
        command: A,
        keys: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = self.prefs.colors();
        let keys = keys.into();
        self.button(label, label, Cmd::Snip(command), cx)
            .gap_2()
            .h(px(30.))
            .px_2()
            .flex_none()
            .text_size(px(12.))
            .child(label)
            .when(!keys.is_empty(), |b| b.child(key(keys, c)))
    }

    fn snippet_search(&self, cx: &Context<Self>) -> Div {
        let c = self.prefs.colors();
        let placeholder = if self.snippets.page == Page::Library {
            "Find a snippet…"
        } else {
            "Filter hosts, groups or tags…"
        };
        row()
            .h(px(42.))
            .px_4()
            .gap_2()
            .flex_none()
            .border_b_1()
            .border_color(rgb(c.line))
            .child(icon(Icon::Search).text_color(rgb(c.dim)))
            .child(
                div()
                    .h(px(15.))
                    .w(px(1.))
                    .bg(rgb(c.blue))
                    .when(!self.query.is_empty(), |d| d.hidden()),
            )
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .when(self.query.is_empty(), |d| d.text_color(rgb(c.dim)))
                    .child(if self.query.is_empty() {
                        placeholder.to_string()
                    } else {
                        self.query.clone()
                    }),
            )
            .child(self.input_target(cx))
    }

    fn script_preview(&self, code: String) -> Div {
        let c = self.prefs.colors();
        col().flex_1().min_h_0().min_w_0().bg(rgb(c.base)).child(
            sideways(div().id("snippet-preview"))
                .track_scroll(&self.snippets.detail)
                .overflow_y_scroll()
                .size_full()
                .p_3()
                .font_family(omassh_terminal::mono())
                .text_size(px(12.))
                .line_height(px(20.))
                .child(script_text(&code)),
        )
    }

    fn snippet_list(&self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let panel = &self.snippets;
        let items = self.snip_items();
        let mut list = col()
            .id("snippet-options")
            .track_scroll(&self.picker)
            .p_2()
            .min_h_0()
            .flex_1()
            .gap_1()
            .overflow_y_scroll();
        for (i, &id) in items.iter().enumerate() {
            let selected = i == self.choice;
            let mut entry = match panel.page {
                Page::Library => {
                    let snippet = &self.ws.catalog.snippets[&id];
                    let n = snippet.script.lines().count();
                    self.button(
                        ("snippet", i),
                        snippet.name.clone(),
                        Cmd::Snip(A::Select(i)),
                        cx,
                    )
                    .child(icon(Icon::Script).text_color(rgb(if selected {
                        c.blue
                    } else {
                        c.muted
                    })))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(heading(snippet.name.clone()))
                            .child(caption(
                                format!("{n} line{}", if n == 1 { "" } else { "s" }),
                                c,
                            )),
                    )
                }
                Page::Hosts(_) => {
                    let h = &self.ws.catalog.hosts[&id];
                    let checked = panel.selected.contains(&id);
                    let group = h.profile.group.and_then(|k| self.ws.catalog.groups.get(&k));
                    self.button(
                        ("snippet-host", i),
                        h.name.clone(),
                        Cmd::Snip(A::Toggle(id)),
                        cx,
                    )
                    .child(
                        row()
                            .size(px(16.))
                            .justify_center()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(if checked { c.blue } else { c.dim }))
                            .when(checked, |d| {
                                d.bg(rgb(c.selected))
                                    .child(icon(Icon::Check).text_color(rgb(c.blue)))
                            }),
                    )
                    .child(heading(h.name.clone()))
                    .child(caption(h.addr.clone(), c))
                    .child(spacer())
                    .when_some(group, |d, g| d.child(caption(g.name.clone(), c)))
                }
                Page::Results => {
                    let r = &panel.results.as_ref().unwrap().rows[id];
                    let color = match r.state {
                        State::Exit(0) => c.green,
                        State::Running => c.blue,
                        State::Queued | State::Cancelled => c.dim,
                        _ => c.amber,
                    };
                    self.button(
                        ("snippet-result", i),
                        r.name.clone(),
                        Cmd::Snip(A::Select(i)),
                        cx,
                    )
                    .child(dot(color))
                    .child(heading(r.name.clone()))
                    .child(spacer())
                    .child(caption(r.state.label(), c).text_color(rgb(color)))
                }
                _ => unreachable!(),
            };
            entry = entry
                .flex_none()
                .h(px(if panel.page == Page::Library {
                    48.
                } else {
                    36.
                }))
                .w_full()
                .gap_2()
                .px_2()
                .when(selected, |d| d.bg(rgb(c.selected)));
            list = list.child(entry)
        }
        if items.is_empty() {
            let hint = if !self.query.is_empty() {
                "No matches"
            } else if panel.page == Page::Library {
                "Create a snippet to get started"
            } else {
                "Add a host to run scripts"
            };
            return col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .child(icon(Icon::Script).size(px(24.)).text_color(rgb(c.dim)))
                .child(caption(hint, c));
        }
        let mut content = row().flex_1().min_h_0().items_stretch().child(list);
        let Some(&id) = items.get(self.choice) else {
            return content;
        };
        let side = col()
            .w(px(425.))
            .min_h_0()
            .border_l_1()
            .border_color(rgb(c.line));
        let header = row()
            .gap_2()
            .px_3()
            .h(px(40.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(c.line));
        match panel.page {
            Page::Library => {
                let s = &self.ws.catalog.snippets[&id];
                content = content.child(
                    side.child(
                        header
                            .child(heading(s.name.clone()))
                            .child(spacer())
                            .child(self.tool(
                                "snippet-edit",
                                "Edit snippet",
                                Icon::Edit,
                                Cmd::Snip(A::Edit(Some(id))),
                                cx,
                            ))
                            .child(self.tool(
                                "snippet-delete",
                                "Delete snippet",
                                Icon::Trash,
                                Cmd::Snip(A::Delete(id)),
                                cx,
                            )),
                    )
                    .child(self.script_preview(s.script.clone())),
                );
            }
            Page::Results => {
                let r = &panel.results.as_ref().unwrap().rows[id];
                let output = run::display(&r.output);
                let label = if r.state.active() {
                    r.state.label()
                } else {
                    format!("{} · {:.2}s", r.state.label(), r.duration.as_secs_f32())
                };
                let mut detail = side.child(
                    header
                        .child(caption(r.route.clone(), c))
                        .child(spacer())
                        .child(caption(label, c).flex_none()),
                );
                if let State::Failed(msg) = &r.state {
                    detail = detail.child(
                        caption(msg.clone(), c)
                            .mx_3()
                            .my_1()
                            .text_color(rgb(c.amber)),
                    )
                }
                if r.truncated {
                    detail = detail.child(
                        caption("Output truncated at the display limit", c)
                            .mx_3()
                            .my_1()
                            .text_color(rgb(c.amber)),
                    )
                }
                content = content.child(detail.child(if output.is_empty() {
                    col().flex_1().bg(rgb(c.base)).p_3().child(caption(
                        if r.state.active() {
                            "Waiting for output…"
                        } else {
                            "No output"
                        },
                        c,
                    ))
                } else {
                    self.script_preview(output)
                }))
            }
            _ => (),
        }
        content
    }

    pub fn snippet_panel(&self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let p = &self.snippets;
        let data = &self.ws.catalog;
        let mut head = row()
            .gap_2()
            .h(px(48.))
            .flex_none()
            .px_3()
            .border_b_1()
            .border_color(rgb(c.line));
        let mut foot = row()
            .gap_2()
            .h(px(48.))
            .flex_none()
            .px_3()
            .border_t_1()
            .border_color(rgb(c.line));
        let title = match p.page {
            Page::Library => "Snippets".into(),
            Page::Edit => if p.draft.as_ref().unwrap().id.is_some() {
                "Edit snippet"
            } else {
                "New snippet"
            }
            .into(),
            Page::Hosts(id) => format!("Choose hosts  /  {}", data.snippets[&id].name),
            Page::Delete(_) => "Delete snippet?".into(),
            Page::Paste(..) => "Paste into terminal?".into(),
            Page::Review => format!("Review run  /  {}", p.review.as_ref().unwrap().snippet.name),
            Page::Results => format!("Results  /  {}", p.results.as_ref().unwrap().name),
        };
        if p.page != Page::Library {
            head =
                head.child(self.tool("snippet-back", "Back", Icon::Left, Cmd::Snip(A::Back), cx));
        }
        head = head
            .child(icon(Icon::Script).text_color(rgb(c.blue)))
            .child(heading(title))
            .child(spacer());
        let accent = |b: Stateful<Div>| b.bg(rgb(c.selected)).text_color(rgb(c.blue));
        let body = match p.page {
            Page::Library => {
                if p.results.is_some() {
                    head = head.child(self.snippet_button(
                        "Last results",
                        A::Results,
                        primary("R"),
                        cx,
                    ));
                }
                head =
                    head.child(self.snippet_button("New snippet", A::Edit(None), primary("N"), cx));
                if let Some(&id) = self.snip_items().get(self.choice) {
                    foot = foot
                        .child(self.snippet_button("Edit", A::Edit(Some(id)), primary("E"), cx))
                        .child(spacer())
                        .child(self.snippet_button("Paste…", A::Paste(id), primary("P"), cx))
                        .child(accent(self.snippet_button(
                            "Choose hosts",
                            A::Targets(id),
                            "↵",
                            cx,
                        )));
                } else {
                    foot = foot.hidden();
                }
                self.snippet_list(cx)
            }
            Page::Hosts(_) => {
                head = head.child(self.snippet_button("All matches", A::All, primary("A"), cx));
                if self
                    .ws
                    .host()
                    .and_then(|i| data.hosts.get(&i)?.profile.group)
                    .is_some()
                {
                    head =
                        head.child(self.snippet_button("Active group", A::Group, primary("G"), cx));
                }
                foot = foot
                    .child(key("Space", c))
                    .child(caption("Toggle host", c))
                    .child(spacer())
                    .child(caption(format!("{} selected", hosts(p.selected.len())), c))
                    .child(accent(self.snippet_button("Review", A::Review, "↵", cx)));
                self.snippet_list(cx)
            }
            Page::Edit => {
                foot = foot
                    .child(key("Tab", c))
                    .child(caption("Switch field", c))
                    .child(spacer())
                    .child(self.snippet_button("Cancel", A::Back, "Esc", cx))
                    .child(accent(self.snippet_button(
                        "Save snippet",
                        A::Save,
                        primary("S"),
                        cx,
                    )));
                self.snippet_editor(cx)
            }
            Page::Delete(id) | Page::Paste(id, _) => {
                let s = &data.snippets[&id];
                let (info, label, action) = if let Page::Paste(_, session) = p.page {
                    let info = self.ws.sessions.get(&session).map_or_else(
                        || "Terminal disconnected".to_string(),
                        |target| {
                            format!(
                                "{}  ·  {}  ·  Paste without pressing Enter",
                                target.title(),
                                target.connection.addr
                            )
                        },
                    );
                    (info, "Paste", A::Send)
                } else {
                    let used = data.profiles().filter(|p| p.at_login == Some(id)).count();
                    (
                        match used {
                            0 => "Remove this snippet from the desktop library?".into(),
                            1 => "One host or group runs this at login and will stop.".into(),
                            n => format!("{n} hosts and groups run this at login and will stop."),
                        },
                        "Delete",
                        A::Remove(id),
                    )
                };
                foot = foot
                    .child(caption(info, c))
                    .child(spacer())
                    .child(self.snippet_button("Cancel", A::Back, "Esc", cx))
                    .child(accent(self.snippet_button(label, action, primary("↵"), cx)));
                col()
                    .flex_1()
                    .min_h_0()
                    .child(heading(s.name.clone()).px_3().py_2())
                    .child(self.script_preview(s.script.clone()))
            }
            Page::Review => {
                let review = p.review.as_ref().unwrap();
                let mut routes = col().flex_none().min_w_full();
                for t in &review.targets {
                    routes = routes.child(
                        col()
                            .flex_none()
                            .py_2()
                            .px_3()
                            .gap_1()
                            .border_b_1()
                            .border_color(rgb(c.line))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t.name.clone()),
                            )
                            .child(div().text_size(px(12.)).child(t.route.clone()))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(c.muted))
                                    .child(t.auth.clone()),
                            ),
                    );
                }
                head = head.child(key(hosts(review.targets.len()), c));
                foot = foot
                    .child(caption(
                        "New SSH connections  ·  sh -s  ·  Up to 4 at once",
                        c,
                    ))
                    .child(spacer())
                    .child(self.snippet_button("Back", A::Back, "Esc", cx))
                    .child(accent(self.snippet_button(
                        "Run script",
                        A::Run,
                        primary("↵"),
                        cx,
                    )));
                let path = review.targets[0].launch.client.display().to_string();
                col()
                    .flex_1()
                    .min_h_0()
                    .child(
                        row()
                            .px_3()
                            .py_2()
                            .gap_2()
                            .child(caption(format!("OpenSSH  ·  {path}"), c))
                            .child(spacer())
                            .child(key("⇧ ↑ ↓", c))
                            .child(caption("Scroll hosts", c).flex_none()),
                    )
                    .child(
                        row()
                            .flex_1()
                            .min_h_0()
                            .items_stretch()
                            .border_t_1()
                            .border_color(rgb(c.line))
                            .child(self.script_preview(review.snippet.script.clone()))
                            .child(
                                sideways(div().id("snippet-routes"))
                                    .track_scroll(&p.routes)
                                    .w(px(310.))
                                    .overflow_y_scroll()
                                    .border_l_1()
                                    .border_color(rgb(c.line))
                                    .child(routes),
                            ),
                    )
            }
            Page::Results => {
                let batch = p.results.as_ref().unwrap();
                let done = batch.rows.iter().filter(|r| !r.state.active()).count();
                head = head
                    .child(key(format!("{done} / {} finished", batch.rows.len()), c))
                    .children(self.activity_return(cx));
                foot = foot
                    .child(self.snippet_button("Copy output", A::CopyOutput, primary("C"), cx))
                    .child(spacer());
                if p.busy() {
                    foot = foot.child(caption("Remote commands may continue after cancel.", c));
                    if batch.cancelling {
                        foot = foot.child(caption("Cancelling…", c))
                    } else {
                        foot = foot.child(
                            self.snippet_button("Cancel run", A::Cancel, "Esc", cx)
                                .text_color(rgb(c.amber)),
                        )
                    }
                } else {
                    foot = foot.child(accent(self.snippet_button("Library", A::Back, "Esc", cx)))
                }
                self.snippet_list(cx)
            }
        };
        head = head.child(self.tool(
            "snippet-close",
            if p.busy() { "Hide results" } else { "Close" },
            Icon::Close,
            Cmd::Snip(A::Close),
            cx,
        ));
        col()
            .w(px(684.))
            .h(px(414.))
            .text_size(px(13.))
            .text_color(rgb(c.text))
            .child(head)
            .when(p.searchable(), |d| d.child(self.snippet_search(cx)))
            .child(body)
            .when_some(p.error, |d, error| {
                d.child(
                    div()
                        .flex_none()
                        .px_3()
                        .py_1()
                        .text_size(px(12.))
                        .text_color(rgb(c.amber))
                        .child(error),
                )
            })
            .child(foot)
    }
}
