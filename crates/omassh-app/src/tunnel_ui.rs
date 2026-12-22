use super::*;
use crate::theme::*;
use omassh_terminal::holder::TunnelState::*;

impl Shell {
    pub fn tunnel_ids(&self) -> Vec<Id> {
        let data = &self.ws.catalog;
        data.tunnels
            .iter()
            .filter_map(|(&id, t)| {
                let h = &data.hosts[&t.host];
                let label = format!("{} {} {} {}", h.name, h.addr, t.kind.label(), t.route());
                workspace::score(&label, &self.query).map(|_| id)
            })
            .collect()
    }

    pub fn tunnel_choices(&self) -> Vec<Choice> {
        self.tunnel_ids()
            .into_iter()
            .map(|id| {
                let state = self.tunnel_state(id);
                let changed = state == Running && self.tunnel_changed(id);
                let (hint, cmd) = match state {
                    Running if changed => ("Restart", Cmd::Show(Overlay::TunnelReview(id))),
                    Running | Starting | Unavailable => ("Stop", Cmd::TunnelStop(id)),
                    Failed(_) => ("Retry", Cmd::Show(Overlay::TunnelReview(id))),
                    Stopped => ("Start", Cmd::Show(Overlay::TunnelReview(id))),
                };
                let rule = &self.ws.catalog.tunnels[&id];
                Choice {
                    label: self.ws.catalog.hosts[&rule.host].name.clone(),
                    hint: hint.into(),
                    icon: Icon::Route,
                    cmd,
                }
            })
            .collect()
    }

    pub fn tunnel_badge(&self, host: Id) -> Option<u32> {
        let c = self.prefs.colors();
        let mut color = None;
        for &id in self.resume.as_ref()?.tunnels.keys() {
            let held = self.held_tunnel(id)?;
            if host != held.host {
                continue;
            }
            match self.tunnel_state(id) {
                Running if !self.tunnel_changed(id) => color = Some(c.green),
                Starting => color = color.or(Some(c.blue)),
                Stopped => (),
                _ => return Some(c.amber),
            }
        }
        color
    }

    pub fn tunnel_panel(&self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let ids = self.tunnel_ids();
        let data = &self.ws.catalog;
        let running = data
            .tunnels
            .keys()
            .filter(|&&id| self.tunnel_state(id) == Running)
            .count();
        let create = if data.hosts.is_empty() {
            Kind::Host
        } else {
            Kind::Tunnel
        };
        let new = if create == Kind::Host {
            "New host"
        } else {
            "New tunnel"
        };
        let header = row()
            .h(px(53.))
            .px(px(16.))
            .gap(px(9.))
            .child(icon(Icon::Route).text_color(rgb(c.blue)))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("SSH tunnels"),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .child(format!("{running} running")),
            )
            .child(spacer())
            .children(self.activity_return(cx))
            .child(self.tool(
                "refresh-tunnels",
                "Refresh tunnels",
                Icon::Refresh,
                Cmd::RefreshTunnels,
                cx,
            ))
            .child(
                self.button("new-tunnel", new, Cmd::Edit(create, None), cx)
                    .px(px(10.))
                    .h(px(29.))
                    .gap(px(5.))
                    .bg(rgb(c.selected))
                    .text_color(rgb(c.blue))
                    .child(icon(Icon::Plus))
                    .child(new),
            )
            .child(self.tool(
                "close-tunnels",
                "Close tunnels",
                Icon::Close,
                Cmd::Dismiss,
                cx,
            ));
        let search = row()
            .relative()
            .h(px(38.))
            .px(px(16.))
            .gap(px(10.))
            .bg(rgb(c.base))
            .border_y_1()
            .border_color(rgb(c.line))
            .child(icon(Icon::Search))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(if self.query.is_empty() { c.dim } else { c.text }))
                    .child(if self.query.is_empty() {
                        "Filter by host, type or port".to_owned()
                    } else {
                        format!("{}▏", self.query)
                    }),
            )
            .child(self.input_target(cx));
        let mut rows = col()
            .id("tunnel-list")
            .max_h(px(244.))
            .overflow_y_scroll()
            .p(px(6.))
            .gap(px(2.))
            .track_scroll(&self.picker);
        if ids.is_empty() {
            let message = if data.hosts.is_empty() {
                "Create a host before adding a tunnel."
            } else if data.tunnels.is_empty() {
                "Create a local, remote or dynamic forward. Saved rules start stopped."
            } else {
                "No matching tunnels."
            };
            rows = rows.child(div().p_5().text_color(rgb(c.muted)).child(message));
        }
        let mut detail = None;
        let mut primary = "Action";
        for (index, (id, choice)) in ids.into_iter().zip(self.tunnel_choices()).enumerate() {
            let rule = &data.tunnels[&id];
            let state = self.tunnel_state(id);
            let selected = index == self.choice;
            let changed = state == Running && self.tunnel_changed(id);
            let (label, color) = match state {
                Running if changed => ("Changed", c.amber),
                Running => ("Running", c.green),
                Stopped => ("Stopped", c.dim),
                Starting => ("Starting", c.blue),
                Failed(_) => ("Failed", c.amber),
                Unavailable => ("Unavailable", c.amber),
            };
            if selected {
                primary = match choice.hint.as_str() {
                    "Start" | "Restart" | "Retry" => "Review",
                    _ => "Stop",
                };
                detail = match state {
                    Failed(f) => Some(f.reason().to_owned()),
                    Running if changed => self
                        .held_tunnel(id)
                        .map(|h| format!("Still running  ·  {}", h.route)),
                    Unavailable => Some(
                        "Cannot verify the tunnel. Refresh or stop it before starting another."
                            .into(),
                    ),
                    _ => None,
                };
            }
            let mut actions = row().gap(px(5.)).flex_none();
            if changed || matches!(state, Failed(_)) {
                let action = if changed { "Stop" } else { "Clear" };
                actions = actions.child(
                    self.button(
                        ("stop-tunnel", id),
                        format!("{action} tunnel {}", choice.label),
                        Cmd::TunnelStop(id),
                        cx,
                    )
                    .h(px(27.))
                    .px(px(7.))
                    .text_color(rgb(c.muted))
                    .child(action),
                );
            }
            actions = actions
                .child(
                    self.button(
                        ("run-tunnel", id),
                        format!("{} tunnel {}", choice.hint, choice.label),
                        choice.cmd,
                        cx,
                    )
                    .h(px(27.))
                    .min_w(px(58.))
                    .justify_center()
                    .px(px(8.))
                    .bg(rgb(c.chrome))
                    .text_color(rgb(c.blue))
                    .child(choice.hint),
                )
                .child(self.tool(
                    ("edit-tunnel", id),
                    "Edit tunnel",
                    Icon::Edit,
                    Cmd::Edit(Kind::Tunnel, Some(id)),
                    cx,
                ));
            let line = row()
                .h(px(56.))
                .flex_none()
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(7.))
                .when(selected, |d| d.bg(rgb(c.selected)))
                .child(
                    self.button(
                        ("select-tunnel", id),
                        format!("Select tunnel {id}"),
                        Cmd::SelectTunnel(id),
                        cx,
                    )
                    .min_w_0()
                    .flex_1()
                    .gap(px(10.))
                    .h_full()
                    .child(icon(Icon::Route).text_color(rgb(if selected { c.blue } else { c.dim })))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(choice.label),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(12.))
                                            .text_color(rgb(c.muted))
                                            .child(rule.kind.label()),
                                    ),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(rgb(c.muted))
                                    .child(rule.route()),
                            ),
                    )
                    .child(
                        row()
                            .gap(px(6.))
                            .w(px(96.))
                            .text_color(rgb(color))
                            .text_size(px(12.))
                            .child(dot(color))
                            .child(label),
                    ),
                )
                .child(actions);
            rows = rows.child(line);
        }
        let mut panel = col().w(px(632.)).child(header).child(search).child(rows);
        if let Some(message) = self
            .connect_error
            .or(self.resume_warning.filter(|_| self.resume.is_none()))
            .map(str::to_owned)
            .or(detail)
        {
            panel = panel.child(
                div()
                    .px(px(16.))
                    .py(px(7.))
                    .max_h(px(54.))
                    .id("tunnel-info")
                    .overflow_y_scroll()
                    .text_size(px(12.))
                    .text_color(rgb(c.amber))
                    .child(message),
            );
        }
        panel.child(
            row()
                .h(px(36.))
                .gap(px(6.))
                .border_t_1()
                .border_color(rgb(c.line))
                .px(px(15.))
                .text_size(px(12.))
                .text_color(rgb(c.muted))
                .child(key(
                    if cfg!(target_os = "macos") {
                        "⌘ N"
                    } else {
                        "Ctrl N"
                    },
                    c,
                ))
                .child("New")
                .child(key(
                    if cfg!(target_os = "macos") {
                        "⌘ E"
                    } else {
                        "Ctrl E"
                    },
                    c,
                ))
                .child("Edit")
                .child(key(
                    if cfg!(target_os = "macos") {
                        "⌘ R"
                    } else {
                        "Ctrl R"
                    },
                    c,
                ))
                .child("Refresh")
                .child(spacer())
                .child(key("↑ ↓", c))
                .child("Select")
                .child(key("↵", c))
                .child(primary),
        )
    }

    pub fn tunnel_review(&self, id: Id, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let rule = &self.ws.catalog.tunnels[&id];
        let data = &self.ws.catalog;
        let action = if self.tunnel_state(id) == Running {
            "Restart"
        } else {
            "Start"
        };
        let client = self.client();
        let plan = self.client_plan(rule.host, Some(rule));
        let problem = self
            .connect_error
            .or(self.resume_warning.filter(|_| self.resume.is_none()))
            .or_else(|| client.err())
            .or_else(|| plan.as_ref().err().copied());
        let line = |label: &'static str, value: String| {
            row()
                .gap(px(8.))
                .flex_none()
                .child(
                    div()
                        .w(px(104.))
                        .flex_none()
                        .text_color(rgb(c.muted))
                        .child(label),
                )
                .child(
                    div()
                        .min_w_0()
                        .id(label)
                        .overflow_x_scroll()
                        .whitespace_nowrap()
                        .child(value),
                )
        };
        let mut fields = col()
            .p(px(18.))
            .gap(px(9.))
            .child(line("SSH host", data.hosts[&rule.host].name.clone()))
            .child(line(
                "Forward",
                format!("{}   ·   {}", rule.kind.label(), rule.route()),
            ));
        if let Ok(plan) = plan {
            let dest = plan.connection;
            fields = fields
                .child(line(
                    "Via",
                    if dest.user.is_empty() {
                        dest.addr
                    } else {
                        format!("{}@{}", dest.user, dest.addr)
                    },
                ))
                .child(line(
                    "Sign in with",
                    if plan.saved.is_some() {
                        "Saved password  ·  One attempt".into()
                    } else {
                        plan.auth
                    },
                ));
            if !dest.jump.is_empty() {
                fields = fields.child(line("Jump via", dest.jump))
            }
        }
        if let Ok(path) = client {
            fields = fields.child(line("Client", path.display().to_string()))
        }
        if self.tunnel_state(id) == Running
            && let Some(held) = self.held_tunnel(id)
        {
            fields = fields.child(line("Replaces", held.route.clone()));
        }
        fields = fields.child(
            div()
                .text_color(rgb(c.muted))
                .text_size(px(12.))
                .child(rule.kind.explanation()),
        );
        if rule.exposed() {
            fields = fields.child(
                div()
                    .text_color(rgb(c.amber))
                    .child("This address can expose the port to other machines."),
            );
        }
        let reminder = "Use a verified host and an unlocked key or saved login. The tunnel keeps running when you quit Omassh.";
        fields = fields.child(
            div()
                .text_size(px(12.))
                .text_color(rgb(if problem.is_some() { c.amber } else { c.muted }))
                .child(problem.unwrap_or(reminder)),
        );
        col()
            .w(px(548.))
            .child(
                row()
                    .h(px(50.))
                    .px(px(18.))
                    .gap(px(9.))
                    .border_b_1()
                    .border_color(rgb(c.line))
                    .child(icon(Icon::Route).text_color(rgb(c.blue)))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(16.))
                            .child(format!("{action} SSH tunnel")),
                    ),
            )
            .child(
                div()
                    .id("tunnel-review")
                    .max_h(px(310.))
                    .overflow_y_scroll()
                    .child(fields),
            )
            .child(
                row()
                    .h(px(52.))
                    .border_t_1()
                    .border_color(rgb(c.line))
                    .px(px(15.))
                    .gap(px(9.))
                    .child(
                        self.button(
                            "adjust-rule",
                            "Edit tunnel",
                            Cmd::Edit(Kind::Tunnel, Some(id)),
                            cx,
                        )
                        .h(px(29.))
                        .px(px(9.))
                        .child("Edit rule"),
                    )
                    .child(spacer())
                    .child(
                        self.button("cancel-tunnel", "Cancel", Cmd::Dismiss, cx)
                            .h(px(29.))
                            .px(px(9.))
                            .child("Cancel"),
                    )
                    .child(
                        self.button(
                            "confirm-tunnel",
                            format!("{action} SSH tunnel"),
                            Cmd::TunnelStart(id),
                            cx,
                        )
                        .h(px(30.))
                        .px(px(12.))
                        .gap(px(8.))
                        .bg(rgb(c.selected))
                        .text_color(rgb(c.blue))
                        .child(action)
                        .child(key("↵", c)),
                    ),
            )
    }
}
