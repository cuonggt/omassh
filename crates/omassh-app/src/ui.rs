use super::*;
use crate::{frame::Frame, mock::Ink, theme::*, workspace::Layout};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
pub(crate) struct Tip(pub String, pub Colors);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .font_family(omassh_terminal::sans())
            .bg(rgb(self.1.raised))
            .text_color(rgb(self.1.text))
            .text_size(px(12.))
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(self.1.line))
            .shadow_md()
            .child(self.0.clone())
    }
}

const TOP: f32 = 46.;
const FOOT: f32 = 31.;
#[derive(Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
impl Rect {
    fn element(self) -> Div {
        div()
            .absolute()
            .left(px(self.x))
            .top(px(self.y))
            .w(px(self.w))
            .h(px(self.h))
    }
}
impl Shell {
    pub(crate) fn button(
        &self,
        id: impl Into<ElementId>,
        name: impl Into<String>,
        cmd: Cmd,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = self.prefs.colors();
        let name = name.into();
        row()
            .debug_selector(|| name.clone())
            .id(id)
            .role(Role::Button)
            .aria_label(name)
            .cursor_pointer()
            .rounded(px(6.))
            .hover(move |d| d.bg(rgb(c.hover)).text_color(rgb(c.text)))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.dispatch(cmd, cx);
            }))
    }

    pub(crate) fn tool(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        icon_id: Icon,
        cmd: Cmd,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = self.prefs.colors();
        self.button(id, name, cmd, cx)
            .size(px(26.))
            .justify_center()
            .text_color(rgb(c.muted))
            .child(icon(icon_id).text_color(rgb(c.muted)))
            .tooltip(move |_, cx| cx.new(|_| Tip(name.into(), c)).into())
    }

    fn drag_area(&self, cx: &mut Context<Self>) -> Div {
        let area = spacer()
            .h_full()
            .window_control_area(WindowControlArea::Drag);
        if cfg!(any(target_os = "macos", windows)) {
            return area.on_mouse_down(MouseButton::Left, |ev, w, _| {
                if ev.click_count == 2 {
                    w.titlebar_double_click()
                } else {
                    w.start_window_move()
                }
            });
        }
        area.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, w, _| {
                if ev.click_count == 2 {
                    w.zoom_window()
                } else {
                    // A Linux desktop takes the mouse away the moment a move
                    // starts, and with it the second click.
                    this.drag = Some(Drag::Window)
                }
            }),
        )
        .on_mouse_down(MouseButton::Right, |ev, w, _| {
            w.show_window_menu(ev.position)
        })
    }

    fn window_buttons(&self, buttons: Vec<WindowButton>) -> impl Iterator<Item = Stateful<Div>> {
        let c = self.prefs.colors();
        buttons.into_iter().map(move |button| {
            let (name, symbol, area) = match button {
                WindowButton::Minimize => ("Minimize", Icon::Minus, WindowControlArea::Min),
                WindowButton::Maximize => ("Maximize", Icon::Square, WindowControlArea::Max),
                WindowButton::Close => ("Close window", Icon::Close, WindowControlArea::Close),
            };
            let element = row()
                .id(name)
                .role(Role::Button)
                .aria_label(name)
                .debug_selector(|| name.into())
                .window_control_area(area)
                .justify_center()
                .hover(move |s| s.bg(rgb(c.hover)))
                .child(icon(symbol).text_color(rgb(c.muted)))
                .on_click(move |_, w, _| match button {
                    WindowButton::Minimize => w.minimize_window(),
                    WindowButton::Maximize => w.zoom_window(),
                    WindowButton::Close => w.remove_window(),
                });
            if cfg!(windows) {
                element.w(px(36.)).h_full()
            } else {
                element.size(px(26.)).rounded_full()
            }
        })
    }

    fn titlebar(&self, width: f32, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let [before, after] = self.frame.buttons(window, cx);
        let start = if cfg!(target_os = "macos") && !window.is_fullscreen() {
            86.
        } else {
            12.
        };
        let pad = start + 26. * before.len() as f32;
        let mut left = row()
            .w(px(if width > 0. { width } else { pad + 72. }))
            .h_full()
            .flex_none()
            .pl(px(start))
            .pr(px(10.))
            .children(self.window_buttons(before))
            .child(self.space_switcher(width - pad - 68., cx))
            .child(self.drag_area(cx).min_w(px(3.)))
            .child(self.tool("toggle", "Toggle sidebar", Icon::Panel, Cmd::Sidebar, cx));
        if width > 0. {
            left = left.child(self.tool(
                "search",
                "Search hosts and sessions",
                Icon::Search,
                Cmd::Show(Overlay::Hosts),
                cx,
            ))
        }
        let mut bar = row()
            .h(px(TOP))
            .w_full()
            .pr(px(10.))
            .gap(px(4.))
            .child(left);
        let mut tabs = row()
            .id("tabs")
            .min_w_0()
            .h_full()
            .overflow_x_scroll()
            .track_scroll(&self.tabs)
            .gap(px(3.));
        for (i, tab) in self.ws.space().tabs.iter().enumerate() {
            let active = i == self.ws.space().current;
            let ids = tab.layout.ids();
            let name = self.ws.sessions[&tab.focus].title();
            let unread = ids.iter().any(|id| self.ws.sessions[id].unread);
            let label = if ids.len() == 1 {
                name.to_owned()
            } else {
                format!("{} +{}", name, ids.len() - 1)
            };
            let item = self
                .button(("tab", i), label.clone(), Cmd::Select(i), cx)
                .flex_none()
                .h(px(36.))
                .mt(px(10.))
                .rounded_b_none()
                .px(px(10.))
                .gap(px(9.))
                .text_size(px(13.))
                .text_color(rgb(if active { c.text } else { c.muted }))
                .when(active, |d| {
                    d.bg(rgb(c.base)).font_weight(FontWeight::MEDIUM)
                })
                .child(dot(if unread {
                    c.blue
                } else if let Some(t) = self.terminals.get(&tab.focus) {
                    if t.read(cx).state != State::Live {
                        c.dim
                    } else {
                        c.green
                    }
                } else {
                    c.dim
                }))
                .child(
                    div()
                        .max_w(px(175.))
                        .truncate()
                        .when(unread, |d| {
                            d.text_color(rgb(c.blue)).font_weight(FontWeight::SEMIBOLD)
                        })
                        .child(label),
                )
                .child(
                    self.tool(
                        ("close-tab", i),
                        "Detach tab",
                        Icon::Close,
                        Cmd::CloseTab(i),
                        cx,
                    )
                    .size(px(19.)),
                );
            tabs = tabs.child(item);
        }
        bar = bar
            .child(tabs)
            .child(self.tool(
                "plus",
                "New session",
                Icon::Plus,
                Cmd::Show(Overlay::New),
                cx,
            ))
            .child(self.drag_area(cx).min_w(px(16.)))
            .child(
                self.button(
                    "ssh-open",
                    "Connect with OpenSSH",
                    Cmd::Show(Overlay::SshHosts),
                    cx,
                )
                .flex_none()
                .h(px(28.))
                .px(px(9.))
                .gap(px(5.))
                .text_size(px(12.))
                .bg(rgb(c.selected))
                .text_color(rgb(c.blue))
                .child(icon(Icon::Term))
                .child("SSH"),
            )
            .when(!self.demo(), |bar| {
                bar.child(self.tool(
                    "snippets",
                    "Snippets",
                    Icon::Script,
                    Cmd::Show(Overlay::Snippets),
                    cx,
                ))
                .child(self.tool(
                    "files",
                    "Files and transfers",
                    Icon::Folder,
                    Cmd::File(files::Action::Toggle),
                    cx,
                ))
                .child(self.tool(
                    "tunnels",
                    "SSH tunnels",
                    Icon::Route,
                    Cmd::Show(Overlay::Tunnels),
                    cx,
                ))
                .child(self.tool(
                    "history",
                    "Connection history",
                    Icon::History,
                    Cmd::Show(Overlay::History),
                    cx,
                ))
            })
            .child(self.tool(
                "commands",
                "Command palette",
                Icon::Palette,
                Cmd::Show(Overlay::Commands),
                cx,
            ))
            .child(self.tool(
                "settings",
                "Settings",
                Icon::Settings,
                Cmd::Show(Overlay::Settings),
                cx,
            ));
        bar = bar.children(self.window_buttons(after));
        bar
    }

    fn finish_drag(&mut self) {
        match self.drag.take() {
            Some(Drag::Sidebar) => self.save(),
            Some(Drag::Divider { .. }) => {
                self.checkpoint();
            }
            _ => (),
        }
    }

    fn heading(&self, name: &'static str, count: usize) -> Div {
        let c = self.prefs.colors();
        row()
            .h(px(32.))
            .px(px(10.))
            .text_color(rgb(c.dim))
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(11.))
            .child(name)
            .child(spacer())
            .child(count.to_string())
    }

    fn sidebar(&self, b: Rect, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let mut tree = col()
            .id("host-tree")
            .track_scroll(&self.tree_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(2.));
        let data = &self.ws.catalog;
        for (kind, i, depth) in self.ws.tree() {
            let label = match kind {
                Kind::Group => &data.groups[&i].name,
                Kind::Host => &data.hosts[&i].name,
                Kind::Credential | Kind::Tunnel => unreachable!(),
            };
            let edit_name = format!("Edit {} {label}", kind.label());
            let edit = self
                .tool(
                    ("edit", i),
                    if kind == Kind::Group {
                        "Edit group"
                    } else {
                        "Edit host"
                    },
                    Icon::Edit,
                    Cmd::Edit(kind, Some(i)),
                    cx,
                )
                .aria_label(edit_name.clone())
                .debug_selector(|| edit_name)
                .size(px(23.))
                .flex_none()
                .when(kind == Kind::Group || self.ws.host() != Some(i), |d| {
                    d.invisible().group_hover("tree-row", |d| d.visible())
                });
            let indent = (depth as f32 * 16.).min(b.w - 146.);
            if kind == Kind::Group {
                let group = &data.groups[&i];
                let closed = self.ws.collapsed.contains(&i);
                tree = tree.child(
                    self.button(("group", i), data.path(Some(i)), Cmd::ToggleGroup(i), cx)
                        .group("tree-row")
                        .h(px(31.))
                        .pl(px(6. + indent))
                        .pr(px(5.))
                        .gap(px(6.))
                        .flex_none()
                        .text_color(rgb(c.muted))
                        .child(icon(if closed { Icon::Right } else { Icon::Down }).size(px(13.)))
                        .child(icon(Icon::Folder).text_color(rgb(c.muted)))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .child(group.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.dim))
                                .child(data.host_count(i).to_string()),
                        )
                        .child(edit),
                );
                continue;
            }
            let h = &data.hosts[&i];
            let current = self.ws.host() == Some(i);
            let live = self.terminals.iter().any(|(id, t)| {
                self.ws.sessions[id].host == Some(i)
                    && self.ws.available_here(*id)
                    && t.read(cx).state == State::Live
            });
            let label = col()
                .min_w_0()
                .flex_1()
                .child(div().truncate().child(h.name.clone()))
                // A host from the SSH config has one name for both.
                .when(self.prefs.show_addresses && h.addr != h.name, |d| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.dim))
                            .truncate()
                            .child(h.addr.clone()),
                    )
                });
            tree = tree.child(
                self.button(("host", i), h.name.clone(), Cmd::Visit(i), cx)
                    .group("tree-row")
                    .h(px(if self.prefs.show_addresses { 46. } else { 32. }))
                    .pl(px(11. + indent))
                    .pr(px(5.))
                    .gap(px(8.))
                    .flex_none()
                    .when(current, |d| {
                        d.bg(rgb(c.selected))
                            .text_color(rgb(c.blue))
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .child(icon(Icon::Server).text_color(rgb(if current { c.blue } else { c.dim })))
                    .child(label)
                    .when_some(self.tunnel_badge(i), |d, color| {
                        d.child(icon(Icon::Route).size(px(14.)).text_color(rgb(color)))
                    })
                    .when(live, |d| d.child(dot(c.green)))
                    .child(edit),
            );
        }
        let mut live = col()
            .id("sessions")
            .max_h(px(b.h * 0.32))
            .overflow_y_scroll()
            .gap(px(2.));
        let mut visible_sessions = 0;
        for (&id, s) in &self.ws.sessions {
            if !self.ws.available_here(id) {
                continue;
            }
            visible_sessions += 1;
            let h = &s.connection;
            let active = self.ws.active() == Some(id);
            let detached = self.ws.location(id).is_none();
            let ssh = self.session_label(id, cx);
            live = live.child(
                self.button(
                    ("session", id),
                    format!("Switch to {} session {id}", s.title()),
                    Cmd::Focus(id),
                    cx,
                )
                .h(px(43.))
                .flex_none()
                .px(px(10.))
                .gap(px(10.))
                .when(active, |d| d.bg(rgb(c.hover)))
                .child(icon(Icon::Term).text_color(rgb(if detached {
                    c.amber
                } else if self.session_state(id, cx) == Some(State::Live)
                    && !self.ending.contains(&id)
                {
                    c.green
                } else {
                    c.dim
                })))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            row()
                                .gap(px(6.))
                                .when(s.unread, |r| r.child(dot(c.blue)))
                                .child(
                                    div()
                                        .truncate()
                                        .when(s.unread, |d| {
                                            d.text_color(rgb(c.blue))
                                                .font_weight(FontWeight::SEMIBOLD)
                                        })
                                        .child(s.title().to_owned()),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(rgb(c.dim))
                                .child(if let Some(status) = ssh {
                                    format!(
                                        "{} · {}",
                                        status,
                                        if detached { "Detached" } else { &h.addr }
                                    )
                                } else if detached {
                                    "Detached".into()
                                } else {
                                    format!("{} · {}", h.user, s.path)
                                }),
                        ),
                )
                .when(active, |d| {
                    d.child(self.tool(
                        ("rename", id),
                        "Rename session",
                        Icon::Edit,
                        Cmd::Show(Overlay::Rename(id)),
                        cx,
                    ))
                })
                .when(!active, |d| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(if s.unread { c.blue } else { c.dim }))
                            .child(if s.unread {
                                "New".to_string()
                            } else {
                                format!("#{id}")
                            }),
                    )
                }),
            );
        }
        b.element()
            .flex()
            .flex_col()
            .px(px(9.))
            .pb(px(6.))
            .child(
                self.button(
                    "find",
                    "Find host or session",
                    Cmd::Show(Overlay::Hosts),
                    cx,
                )
                .h(px(33.))
                .flex_none()
                .mb(px(12.))
                .mt(px(4.))
                .gap(px(7.))
                .px(px(9.))
                .bg(rgb(c.base))
                .text_color(rgb(c.dim))
                .text_size(px(12.))
                .child(icon(Icon::Search).size(px(14.)))
                .child(div().truncate().child("Find host or session"))
                .child(spacer())
                .child(key(self.hint(Shortcut::Hosts).to_owned(), c)),
            )
            .child(
                row()
                    .h(px(32.))
                    .flex_none()
                    .gap(px(2.))
                    .child(
                        div()
                            .pl(px(10.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(c.dim))
                            .child(format!("HOSTS    {}", data.hosts.len())),
                    )
                    .child(spacer())
                    .child(self.tool(
                        "credentials",
                        "Credentials",
                        Icon::Key,
                        Cmd::Show(Overlay::Credentials),
                        cx,
                    ))
                    .child(self.tool(
                        "new-group",
                        "New group",
                        Icon::NewFolder,
                        Cmd::Edit(Kind::Group, None),
                        cx,
                    ))
                    .child(self.tool(
                        "new-host",
                        "New host",
                        Icon::Plus,
                        Cmd::Edit(Kind::Host, None),
                        cx,
                    )),
            )
            .child(tree)
            .child(div().h(px(1.)).bg(rgb(c.line)).my(px(8.)))
            .child(
                self.heading("SESSIONS", visible_sessions)
                    .cursor_pointer()
                    .hover(|d| d.text_color(rgb(c.text)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, _, cx| s.dispatch(Cmd::Show(Overlay::Sessions), cx)),
                    ),
            )
            .child(live)
            .child(
                div()
                    .absolute()
                    .right_0()
                    .w(px(5.))
                    .h_full()
                    .cursor_col_resize()
                    .hover(move |d| d.bg(rgb(c.blue)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.drag = Some(Drag::Sidebar);
                            cx.stop_propagation()
                        }),
                    ),
            )
    }
    pub(super) fn input_target(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let entity = cx.entity();
        let focus = self.focus.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                w.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx)
            },
        )
        .absolute()
        .size_full()
    }

    /// A session that is gone and left nothing to read has a message in place
    /// of its terminal. Keys sent to a terminal nobody sees reach no one, not
    /// even the shortcuts.
    fn terminal_replaced(&self, id: Id, cx: &App) -> bool {
        matches!(
            self.session_state(id, cx),
            Some(State::Ended(_) | State::Lost | State::Unavailable | State::Outdated)
        ) && self
            .terminals
            .get(&id)
            .is_none_or(|t| t.read(cx).visible_text().trim().is_empty())
    }

    /// Over the terminal rather than under it: taking a row away would resize
    /// the remote shell just as it starts.
    fn waiting_snippet(&self, id: Id, cx: &mut Context<Self>) -> Option<Div> {
        let c = self.prefs.colors();
        let (text, color) = {
            let login = self.terminals.get(&id)?.read(cx).at_login()?;
            if let Some(problem) = login.problem {
                (problem.to_owned(), c.amber)
            } else if login.overtaken {
                let text = format!("“{}” did not run, because you started typing.", login.name);
                (text, c.muted)
            } else {
                (
                    format!("“{}” runs at the first prompt.", login.name),
                    c.muted,
                )
            }
        };
        let action = |name: &'static str, cmd, cx: &mut Context<Self>| {
            self.button((name, id), name, cmd, cx)
                .flex_none()
                .h(px(24.))
                .px(px(7.))
                .text_color(rgb(c.blue))
                .child(name)
        };
        Some(
            row()
                .absolute()
                .bottom(px(8.))
                .left(px(8.))
                .right(px(8.))
                .gap(px(6.))
                .pl(px(10.))
                .pr(px(4.))
                .py(px(4.))
                .rounded(px(7.))
                .border_1()
                .border_color(rgb(c.line))
                .bg(rgb(c.raised))
                .text_size(px(12.))
                .occlude()
                .child(icon(Icon::Script).size(px(14.)).text_color(rgb(c.dim)))
                .child(div().flex_1().min_w_0().text_color(rgb(color)).child(text))
                .child(action("Run now", Cmd::TypeSnippet(id), cx))
                .child(action("Skip", Cmd::DropSnippet(id), cx)),
        )
    }

    fn pane(&self, id: Id, b: Rect, split: bool, zoom: bool, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let s = &self.ws.sessions[&id];
        let local = s.host.is_none();
        let h = &s.connection;
        let active = self.ws.active() == Some(id);
        let state = self.session_state(id, cx);
        let empty_terminal = self.terminal_replaced(id, cx);
        let compact = b.w < 480.;
        let mut header = row()
            .h(px(38.))
            .px(px(if compact { 8. } else { 10. }))
            .gap(px(if compact { 2. } else { 5. }))
            .bg(rgb(c.raised))
            .flex_none()
            .child(icon(Icon::Term).text_color(rgb(if active { c.blue } else { c.dim })))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(if h.user.is_empty() {
                        h.name.clone()
                    } else {
                        format!("{}@{}", h.user, h.name)
                    }),
            )
            .when(b.w > 410., |d| {
                d.child(
                    div()
                        .ml(px(5.))
                        .text_color(rgb(c.dim))
                        .text_size(px(12.))
                        .truncate()
                        .child(match (h.addr != h.name, h.jump.is_empty()) {
                            (true, true) => h.addr.clone(),
                            (true, false) => format!("{}   via {}", h.addr, h.jump),
                            (false, true) => String::new(),
                            (false, false) => format!("via {}", h.jump),
                        }),
                )
            })
            .child(spacer());
        if let Some(status) = self.session_label(id, cx) {
            let exited = matches!(state, Some(State::Ended(_) | State::Lost));
            let retry = state == Some(State::Unavailable);
            let live = state == Some(State::Live) && !self.ending.contains(&id);
            if b.w > 345. || live {
                header = header.child(
                    row()
                        .flex_none()
                        .gap(px(6.))
                        .px(px(6.))
                        .text_size(px(11.))
                        .text_color(rgb(if live { c.green } else { c.amber }))
                        .child(dot(if live { c.green } else { c.amber }))
                        .child(status),
                );
            }
            if b.w > 512. && !empty_terminal && self.terminals.contains_key(&id) {
                header = header.child(self.tool(
                    ("find-terminal", id),
                    "Find in terminal",
                    Icon::Search,
                    Cmd::Show(Overlay::Find(id)),
                    cx,
                ));
            }
            if (retry || (exited && !local))
                && !empty_terminal
                && b.w > 300.
                && !self.ending.contains(&id)
            {
                let action = if retry { "Reattach" } else { "Reconnect" };
                header = header.child(
                    self.button(
                        ("retry", id),
                        action,
                        if retry {
                            Cmd::Reattach(id)
                        } else {
                            Cmd::Show(Overlay::Recover(id))
                        },
                        cx,
                    )
                    .px(px(7.))
                    .h(px(24.))
                    .text_color(rgb(c.blue))
                    .child(action),
                );
            }
            header = header.child(self.tool(
                ("end-ssh", id),
                if exited {
                    "Close ended session"
                } else if local {
                    "End local shell"
                } else {
                    "End SSH session"
                },
                Icon::Square,
                if exited {
                    Cmd::End(id)
                } else {
                    Cmd::Show(Overlay::Disconnect(id))
                },
                cx,
            ));
        } else if b.w > 320.
            && let Some(host) = s.host
        {
            header = header.child(
                self.button(
                    ("connect", id),
                    "Connect via SSH",
                    Cmd::Show(Overlay::Review(host, None)),
                    cx,
                )
                .flex_none()
                .px(px(8.))
                .h(px(24.))
                .text_size(px(12.))
                .gap(px(5.))
                .text_color(rgb(c.blue))
                .child("Connect")
                .child(icon(Icon::Right).size(px(12.))),
            );
        }
        if b.w > 300. {
            header = header
                .child(self.tool(
                    ("right", id),
                    "Split right",
                    Icon::SplitRight,
                    Cmd::Split(Axis::Right),
                    cx,
                ))
                .child(self.tool(
                    ("down", id),
                    "Split down",
                    Icon::SplitDown,
                    Cmd::Split(Axis::Down),
                    cx,
                ));
        }
        if split {
            header = header.child(self.tool(
                ("zoom", id),
                "Zoom or restore pane",
                if zoom { Icon::Restore } else { Icon::Zoom },
                Cmd::Zoom,
                cx,
            ))
        }
        header = header.child(self.tool(
            ("detach", id),
            "Detach session",
            Icon::Close,
            Cmd::Detach(id),
            cx,
        ));
        if self.overlay == Some(Overlay::Find(id)) {
            header = self.find_bar(id, b.w, cx);
        }
        let pane = b
            .element()
            .flex()
            .flex_col()
            .bg(rgb(c.base))
            .rounded(px(9.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(if active && split { c.blue } else { c.base }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if this.ws.active() != Some(id) || this.overlay == Some(Overlay::Files) {
                        this.dispatch(Cmd::Focus(id), cx);
                    }
                }),
            )
            .child(header);
        if let Some(state) = state
            && empty_terminal
        {
            let (message, action, cmd) = match state {
                State::Unavailable => {
                    ("Cannot reach this terminal.", "Reattach", Cmd::Reattach(id))
                }
                State::Outdated => (
                    "Another version of Omassh started this session, so it cannot be shown here. It is still running.",
                    "End session",
                    Cmd::End(id),
                ),
                // A shell on this computer has no connection to review, and
                // starting one again is a pane of its own.
                _ if local => (
                    if matches!(state, State::Lost) {
                        "The session process is gone."
                    } else {
                        "The shell exited."
                    },
                    "Close pane",
                    Cmd::End(id),
                ),
                State::Lost => (
                    "The session process is gone.",
                    "Review connection",
                    Cmd::Show(Overlay::Recover(id)),
                ),
                State::Ended(Some(255)) => (
                    "OpenSSH disconnected.",
                    "Review connection",
                    Cmd::Show(Overlay::Recover(id)),
                ),
                _ => (
                    "The SSH connection ended.",
                    "Review connection",
                    Cmd::Show(Overlay::Recover(id)),
                ),
            };
            return pane.child(
                col()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .gap(px(10.))
                    .text_color(rgb(c.muted))
                    .child(message)
                    .child(
                        self.button(("recover", id), action, cmd, cx)
                            .h(px(28.))
                            .px(px(9.))
                            .text_color(rgb(c.blue))
                            .bg(rgb(c.selected))
                            .child(action),
                    ),
            );
        }
        if let Some(view) = self.terminals.get(&id) {
            return pane
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .child(view.clone()),
                )
                .children(self.waiting_snippet(id, cx));
        }
        let font = self.prefs.font as f32;
        let family = omassh_terminal::mono();
        let system = cx.text_system();
        let cell = system
            .em_advance(system.resolve_font(&gpui::font(family)), px(font))
            .map(f32::from)
            .unwrap_or(font * 0.62)
            .max(1.);
        let columns = (((b.w - 38.) / cell) as usize).max(1);
        let scroll = &self.screens[&id];
        if scroll.offset().y + scroll.max_offset().y <= px(1.) {
            scroll.scroll_to_bottom();
        }
        let mut body = col()
            .id(("screen", id))
            .track_scroll(&self.screens[&id])
            .overflow_y_scroll()
            .overflow_x_scroll()
            .flex_1()
            .min_h_0()
            .pt(px(14.))
            .pb(px(18.))
            .px(px(18.))
            .font_family(family)
            .text_size(px(font))
            .line_height(px((font * 1.56).round()))
            .whitespace_nowrap();
        let mut prompt = s.prompt();
        if active && self.overlay.is_none() {
            prompt.push((Ink::Blue, "▎".into()))
        }
        for line in s.lines.iter().chain(std::iter::once(&prompt)) {
            let mut value = String::new();
            let mut spans = vec![];
            let mut column = 0;
            for (ink, segment) in line {
                if segment.is_empty() {
                    continue;
                }
                let start = value.len();
                // Mock output reflows in terminal cells, even when a colored field
                // crosses the edge of a pane or a grapheme spans several bytes.
                for cluster in segment.graphemes(true) {
                    let width = cluster.width();
                    if column > 0 && column + width > columns {
                        value.push('\n');
                        column = 0;
                    }
                    value.push_str(cluster);
                    column += width;
                }
                let color = match ink {
                    Ink::Text => c.text,
                    Ink::Dim => c.dim,
                    Ink::Accent => c.accent,
                    Ink::Blue => c.blue,
                    Ink::Success => c.green,
                    Ink::Warn => c.amber,
                };
                spans.push((
                    start..value.len(),
                    HighlightStyle {
                        color: Some(rgb(color).into()),
                        ..Default::default()
                    },
                ));
            }
            if value.is_empty() {
                value.push(' ')
            }
            body = body.child(
                div()
                    .flex_none()
                    .relative()
                    .child(StyledText::new(value).with_highlights(spans)),
            );
        }
        pane.child(body)
            .when(active && self.overlay.is_none(), |d| {
                d.child(self.input_target(cx))
            })
    }
    fn layout(&self, node: &Layout, b: Rect, root: &mut Vec<Div>, cx: &mut Context<Self>) {
        match node {
            Layout::Leaf(id) => root.push(self.pane(*id, b, true, false, cx)),
            Layout::Pair {
                key,
                axis,
                ratio,
                first,
                second,
            } => {
                let horizontal = *axis == Axis::Right;
                let (span, origin) = if horizontal { (b.w, b.x) } else { (b.h, b.y) };
                let span = span.max(8.);
                let min = first.minimum(*axis) + 3.;
                let max = span - second.minimum(*axis) - 3.;
                let pos = (span * ratio).clamp(min, max.max(min)).round();
                let (a, bar, z) = if horizontal {
                    (
                        Rect { w: pos - 3., ..b },
                        Rect {
                            x: b.x + pos - 3.,
                            w: 6.,
                            ..b
                        },
                        Rect {
                            x: b.x + pos + 3.,
                            w: b.w - pos - 3.,
                            ..b
                        },
                    )
                } else {
                    (
                        Rect { h: pos - 3., ..b },
                        Rect {
                            y: b.y + pos - 3.,
                            h: 6.,
                            ..b
                        },
                        Rect {
                            y: b.y + pos + 3.,
                            h: b.h - pos - 3.,
                            ..b
                        },
                    )
                };
                self.layout(first, a, root, cx);
                self.layout(second, z, root, cx);
                let drag = Drag::Divider {
                    key: *key,
                    axis: *axis,
                    origin,
                    span,
                };
                let c = self.prefs.colors();
                root.push(
                    bar.element()
                        .when(horizontal, |d| d.cursor_col_resize())
                        .when(!horizontal, |d| d.cursor_row_resize())
                        .hover(move |d| d.bg(rgb(c.blue)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.drag = Some(drag);
                                cx.stop_propagation();
                            }),
                        ),
                );
            }
        }
    }

    fn modal(&mut self, overlay: Overlay, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let mut base = self
            .frame
            .round(div().absolute().inset_0())
            .flex()
            .justify_center()
            .items_start()
            .pt(px(42.))
            .occlude()
            .bg(rgba(0x06080f88))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.dispatch(Cmd::Dismiss, cx)),
            );
        let frame = div()
            .rounded(px(13.))
            .overflow_hidden()
            .shadow_lg()
            .border_1()
            .border_color(rgb(c.line))
            .bg(rgb(c.raised))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if let Overlay::Spaces(page) = overlay {
            return base
                .pt_0()
                .items_center()
                .child(frame.child(self.spaces_panel(page, cx)));
        }
        if overlay == Overlay::Activity {
            return base
                .pt_0()
                .items_center()
                .child(frame.child(self.activity_panel(cx)));
        }
        if overlay == Overlay::Snippets {
            return base
                .pt_0()
                .items_center()
                .child(frame.child(self.snippet_panel(cx)));
        }
        if overlay == Overlay::Import {
            return base
                .pt_0()
                .items_center()
                .child(frame.child(self.import_panel(cx)));
        }
        if let Overlay::FileReview(id) = overlay {
            return base
                .pt_0()
                .items_center()
                .child(frame.child(self.file_review(id, cx)));
        }
        if let Overlay::Rename(id) = overlay {
            return base
                .pt_0()
                .items_center()
                .child(frame.child(self.rename_dialog(id, cx)));
        }
        if let Some((host, axis, _)) = self.review_target(Some(overlay)) {
            return base
                .pt_0()
                .items_center()
                .child(frame.child(self.review(host, axis, cx)));
        }
        if let Overlay::Disconnect(id) = overlay {
            let local = self.ws.is_local(id);
            let name = &self.ws.sessions[&id].connection.name;
            return base.pt_0().items_center().child(frame.child(col().w(px(410.)).p(px(20.)).gap(px(16.))
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).truncate().child(if local { "End the local shell?".to_owned() } else { format!("End SSH session on {name}?") }))
                .child(div().text_color(rgb(c.muted)).child(if local { "This ends the shell and removes its scrollback. Detach or quit Omassh to keep it running." } else { "This closes the connection and removes its scrollback. Detach or quit Omassh to keep it running." }))
                .child(row().gap(px(8.)).child(spacer())
                    .child(self.button("cancel-end","Cancel",Cmd::Dismiss,cx).px(px(10.)).h(px(30.)).child("Cancel"))
                    .child(self.button("end-now","End session",Cmd::End(id),cx).px(px(10.)).h(px(30.)).bg(rgb(c.selected)).text_color(rgb(c.amber)).child("End session")))));
        }
        if overlay == Overlay::Tunnels {
            return base
                .pt_0()
                .items_center()
                .child(frame.child(self.tunnel_panel(cx)));
        }
        if let Overlay::TunnelReview(id) = overlay {
            return base
                .pt_0()
                .items_center()
                .child(frame.child(self.tunnel_review(id, cx)));
        }
        if overlay == Overlay::ClearHistory {
            return base
                .pt_0()
                .items_center()
                .child(frame.child(self.clear_history_dialog(cx)));
        }
        if overlay == Overlay::Diagnostics {
            return base
                .pt_0()
                .items_center()
                .child(frame.child(self.diagnostics(cx)));
        }
        if overlay == Overlay::Settings {
            return base
                .pt_0()
                .items_center()
                .child(frame.child(self.settings(cx)));
        }
        let (title, action) = match overlay {
            Overlay::History => ("Search connection history", "Review"),
            Overlay::Commands => ("Search commands", "Run"),
            Overlay::Sessions => ("Find session by host, address or number", "Switch"),
            Overlay::FileHosts => ("Choose a host for SFTP", "Review"),
            Overlay::SshHosts => ("Choose a host for SSH", "Review"),
            Overlay::New if self.demo() => ("New demo session", "Open new"),
            Overlay::New => ("New SSH session", "Review"),
            Overlay::Credentials => ("Search credentials", "Edit"),
            _ => ("Find hosts, sessions, addresses or tags", "Open"),
        };
        let choices = self.choices(cx);
        let mut body = col()
            .id("picker")
            .max_h(px(262.))
            .overflow_y_scroll()
            .track_scroll(&self.picker)
            .gap(px(2.))
            .p(px(6.));
        if choices.is_empty() {
            body = body.child(div().p_4().text_color(rgb(c.dim)).child(
                if overlay == Overlay::FileHosts && self.ws.catalog.hosts.is_empty() {
                    "Create a host before browsing remote files."
                } else if overlay == Overlay::Sessions && self.ws.sessions.is_empty() {
                    "No sessions yet."
                } else if overlay == Overlay::History && self.history.is_empty() {
                    "No SSH launches yet. New connections will appear here."
                } else {
                    "No results. Try a shorter search."
                },
            ))
        }
        for (i, item) in choices.into_iter().enumerate() {
            body = body.child(
                self.button(("item", i), item.label.clone(), item.cmd, cx)
                    .h(px(34.))
                    .flex_none()
                    .px(px(10.))
                    .gap(px(10.))
                    .when(i == self.choice, |d| {
                        d.bg(rgb(c.selected)).text_color(rgb(c.blue))
                    })
                    .child(icon(item.icon).text_color(rgb(c.blue)))
                    .child(div().min_w_0().max_w(px(244.)).truncate().child(item.label))
                    .child(spacer())
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(c.muted))
                            .min_w_0()
                            .truncate()
                            .child(item.hint),
                    ),
            );
        }
        let search = row()
            .relative()
            .px(px(18.))
            .gap(px(10.))
            .h(px(51.))
            .border_b_1()
            .border_color(rgb(c.line))
            .child(icon(Icon::Search).text_color(rgb(c.blue)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(15.))
                    .truncate()
                    .text_color(rgb(if self.query.is_empty() { c.dim } else { c.text }))
                    .child(if self.query.is_empty() {
                        title.into()
                    } else {
                        format!("{}▏", self.query)
                    }),
            )
            .child(key("Esc", c))
            .child(self.input_target(cx));
        base = base.child(
            frame.child(
                col().w(px(530.)).child(search).child(body).child(
                    row()
                        .h(px(34.))
                        .px(px(14.))
                        .border_t_1()
                        .border_color(rgb(c.line))
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(rgb(c.dim))
                        .child(match overlay {
                            Overlay::History => "Recent launches".to_owned(),
                            Overlay::Commands => title.to_owned(),
                            Overlay::Sessions => "Sessions".to_owned(),
                            Overlay::Credentials => "Credentials".to_owned(),
                            _ => format!(
                                "{}  Edit     Shift ↵  Right     Alt ↵  Down",
                                self.hint(Shortcut::EditHost)
                            ),
                        })
                        .child(spacer())
                        .when(
                            overlay == Overlay::History && !self.history.is_empty(),
                            |d| {
                                d.child(
                                    self.button(
                                        "clear-history",
                                        "Clear connection history",
                                        Cmd::Show(Overlay::ClearHistory),
                                        cx,
                                    )
                                    .px_2()
                                    .h(px(24.))
                                    .text_color(rgb(c.muted))
                                    .child("Clear history"),
                                )
                            },
                        )
                        .child(key("↑ ↓", c))
                        .child("Select")
                        .child(key("↵", c))
                        .child(action),
                ),
            ),
        );
        base
    }
}
impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.frame = Frame::of(window);
        let size = window.viewport_size();
        let w = f32::from(size.width) - self.frame.left - self.frame.right;
        let h = f32::from(size.height) - self.frame.top - self.frame.bottom;
        let files_open = self.overlay == Some(Overlay::Files) && self.files.is_some();
        let sidebar = self.prefs.sidebar && (!files_open || w >= 960.);
        let sw = if sidebar {
            self.prefs.width.min((w * 0.43).max(194.))
        } else {
            8.
        };
        let c = self.prefs.colors();
        let focus = self
            .keygen
            .as_ref()
            .and_then(keys::Generator::terminal)
            .or_else(|| {
                let id = self.ws.active()?;
                let shown = self.overlay.is_none() && !self.terminal_replaced(id, cx);
                self.terminals.get(&id).filter(|_| shown)
            })
            .map(|t| t.read(cx).focus_handle())
            .unwrap_or_else(|| self.focus.clone());
        if !focus.is_focused(window) {
            window.focus(&focus, cx);
        }
        for &id in self.ws.sessions.keys() {
            self.screens.entry(id).or_default();
        }
        let mut content = div()
            .relative()
            .bg(rgb(c.chrome))
            .font_family(omassh_terminal::sans())
            .text_color(rgb(c.text))
            .text_size(px(13.))
            .track_focus(&self.focus)
            // A held Enter that opened a source must not reach the new
            // destination, especially a live terminal with a pending command.
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, window, cx| {
                if !e.is_held {
                    s.guard_enter = false;
                }
                if (s.guard_enter && e.keystroke.key == "enter") || s.workspace_shortcut(e, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                if !e.dragging() {
                    return;
                }
                let x = f32::from(e.position.x) - this.frame.left;
                let y = f32::from(e.position.y) - this.frame.top;
                match this.drag {
                    Some(Drag::Window) => {
                        this.drag = None;
                        window.start_window_move();
                    }
                    Some(Drag::SelectText(field)) => {
                        let index = this.field_index(field, e.position.x);
                        if let Some(editor) = &mut this.editor
                            && editor.focus == field
                        {
                            editor.selection.move_to(index, true);
                        }
                    }
                    Some(Drag::Sidebar) => this.prefs.width = x.clamp(194., 420.),
                    Some(Drag::Divider {
                        key,
                        axis,
                        origin,
                        span,
                    }) => {
                        if let Some(t) = this.ws.space_mut().current_mut() {
                            let at = if axis == Axis::Right { x } else { y };
                            t.layout.resize(key, (at - origin) / span);
                        }
                    }
                    None => return,
                }
                cx.notify()
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.finish_drag()),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.finish_drag()),
            )
            .child(self.titlebar(if sidebar { sw } else { 0. }, window, cx));
        if sidebar {
            content = content.child(self.sidebar(
                Rect {
                    x: 0.,
                    y: TOP,
                    w: sw,
                    h: h - TOP - FOOT,
                },
                cx,
            ));
        }
        let mut b = Rect {
            x: sw,
            y: TOP,
            w: w - sw - 8.,
            h: h - TOP - FOOT,
        };
        if files_open {
            let docked = b.w >= 880. && self.ws.active().is_some();
            let width = if docked {
                (b.w * 0.59).clamp(538., 800.)
            } else {
                b.w
            };
            content = content.child(
                Rect {
                    x: b.x + b.w - width,
                    y: b.y,
                    w: width,
                    h: b.h,
                }
                .element()
                .child(self.files_view(width, b.h, cx)),
            );
            b.w -= width + 6.;
        }
        if b.w <= 0. {
            // At compact widths Files occupies the whole work area.
        } else if let Some(t) = self.ws.space().tabs.get(self.ws.space().current) {
            let split = matches!(t.layout, Layout::Pair { .. });
            let fits = b.w >= t.layout.minimum(Axis::Right) && b.h >= t.layout.minimum(Axis::Down);
            if t.zoom || !split || !fits {
                content = content.child(self.pane(t.focus, b, split, t.zoom, cx))
            } else {
                let mut nodes = vec![];
                self.layout(&t.layout, b, &mut nodes, cx);
                content = content.children(nodes);
            }
        } else {
            content = content.child(
                b.element()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .bg(rgb(c.base))
                    .rounded_lg()
                    .child(self.start_page(b.w, cx)),
            );
        }
        let mut footer = row()
            .absolute()
            .bottom_0()
            .h(px(FOOT))
            .w_full()
            .px(px(12.))
            .gap(px(8.))
            .text_size(px(12.))
            .text_color(rgb(c.dim))
            .child(icon(Icon::Layers))
            .child("Omassh")
            .child(
                if let Some(status) = self.ws.active().and_then(|id| self.session_label(id, cx)) {
                    let live = self.ws.active().is_some_and(|id| {
                        self.session_state(id, cx) == Some(State::Live)
                            && !self.ending.contains(&id)
                    });
                    div()
                        .text_color(rgb(if live { c.green } else { c.amber }))
                        .child(if status == "SSH" { "OpenSSH" } else { status })
                } else if self.demo() {
                    div().text_color(rgb(c.amber)).child("Demo")
                } else if matches!(self.database, library::Database::Unavailable(_)) {
                    div().text_color(rgb(c.amber)).child("Storage unavailable")
                } else {
                    div().text_color(rgb(c.green)).child("Local")
                },
            );
        if let Some(msg) = self.resume_warning {
            footer = footer.child(div().truncate().text_color(rgb(c.amber)).child(msg))
        } else if let Some(msg) = self.preferences.warning() {
            footer = footer.child(
                self.button(
                    "check-preferences",
                    "Check preferences",
                    Cmd::Show(Overlay::Settings),
                    cx,
                )
                .min_w_0()
                .text_color(rgb(c.amber))
                .child(div().truncate().child(msg.to_owned())),
            )
        } else if let Some(msg) = &self.warning {
            footer = footer.child(div().truncate().child(msg.clone()))
        } else if let Some(Overlay::Find(id)) = self.overlay {
            let h = &self.ws.sessions[&id].connection;
            let identity = if h.user.is_empty() {
                h.addr.clone()
            } else {
                format!("{}@{}", h.user, h.addr)
            };
            footer = footer.child(div().min_w_0().truncate().child(identity));
            if w > 900. {
                footer = footer
                    .child(key("↵", c))
                    .child("Older")
                    .child(key("⇧ ↵", c))
                    .child("Newer")
                    .child(key("Esc", c))
                    .child("Close");
            }
        } else if let Some(i) = self.ws.host() {
            footer = footer.child(
                div().ml(px(12.)).min_w_0().truncate().child(
                    self.ws
                        .catalog
                        .path(self.ws.catalog.hosts[&i].profile.group),
                ),
            )
        }
        if let Some(found) = &self.newer_version {
            footer = footer.child(
                self.button(
                    "newer-version",
                    "Open the downloads page",
                    Cmd::Downloads,
                    cx,
                )
                .min_w_0()
                .text_color(rgb(c.blue))
                .child(div().truncate().child(format!("Omassh {found} is out"))),
            )
        }
        if self.snippets.busy() && self.overlay != Some(Overlay::Snippets) {
            footer = footer.child(
                self.button(
                    "run-status",
                    "Show snippet results",
                    Cmd::Show(Overlay::Snippets),
                    cx,
                )
                .gap_1()
                .px_2()
                .text_color(rgb(c.blue))
                .child(icon(Icon::Script))
                .child("Running"),
            );
        }
        if let Some(files) = &self.files
            && !files_open
        {
            footer = footer.child(self.files_indicator(files, cx));
        }
        footer = footer
            .child(spacer())
            .child(self.activity_indicator(w, cx))
            .child(
                self.button(
                    "ssh-status",
                    "Show SSH status",
                    Cmd::Show(Overlay::Diagnostics),
                    cx,
                )
                .px(px(8.))
                .gap(px(6.))
                .child(
                    icon(Icon::Key)
                        .size(px(13.))
                        .text_color(rgb(self.agent_color())),
                )
                .child(self.ssh_status()),
            )
            .child(
                self.button(
                    "palette",
                    "Command palette",
                    Cmd::Show(Overlay::Commands),
                    cx,
                )
                .px_2()
                .gap_2()
                .child("Commands")
                .child(key(self.hint(Shortcut::Palette).to_owned(), c)),
            )
            .child(self.tool(
                "appearance",
                "Switch theme",
                if self.prefs.palette.is_some_and(|p| p.light()) {
                    Icon::Sun
                } else {
                    Icon::Moon
                },
                Cmd::Show(Overlay::Settings),
                cx,
            ));
        content = content.child(footer);
        if let Some(generator) = &self.keygen {
            content = content.child(self.keygen_modal(generator, cx));
        } else if let Some(e) = &self.editor {
            content = content.child(self.editor_modal(e, w, h, cx));
        } else if let Some(o) = self.overlay
            && !matches!(o, Overlay::Find(_) | Overlay::Files)
        {
            content = content.child(self.modal(o, cx))
        }
        if self.saving && !self.connecting {
            content = content.child(
                self.frame
                    .round(div().absolute().inset_0())
                    .occlude()
                    .bg(rgba(0x06080f88))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().rounded_md().bg(rgb(c.raised)).px_4().py_2().child(
                        if self.tunnels.changing {
                            "Updating tunnel…"
                        } else if self.handing_off {
                            "Opening external terminal…"
                        } else if matches!(
                            self.overlay,
                            Some(Overlay::Review(..) | Overlay::Recover(_))
                        ) {
                            "Checking keychain…"
                        } else {
                            "Saving…"
                        },
                    )),
            );
        }
        self.frame.around(content, c)
    }
}
