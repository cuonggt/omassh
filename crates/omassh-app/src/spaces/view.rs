use super::{Action, Page};
use crate::{
    Cmd, Shell,
    theme::*,
    ui::Tip,
    workspace::{Axis, Layout, Space},
};
use gpui::{prelude::*, *};

const SHORTCUT: &str = if cfg!(target_os = "macos") {
    "⇧ ⌘ Space"
} else {
    "Ctrl ⇧ Space"
};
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
fn tabs(space: &Space) -> String {
    let n = space.tabs.len();
    format!("{n} tab{}", if n == 1 { "" } else { "s" })
}

impl Shell {
    fn space_unread(&self, space: &Space) -> bool {
        space
            .tabs
            .iter()
            .any(|t| t.layout.ids().iter().any(|id| self.ws.sessions[id].unread))
    }

    pub fn space_switcher(&self, width: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.prefs.colors();
        let space = self.ws.space();
        let other = self
            .ws
            .spaces
            .items
            .iter()
            .enumerate()
            .any(|(i, s)| i != self.ws.spaces.active && self.space_unread(s));
        let tip = format!("Switch space  ·  {SHORTCUT}\n{}", space.name);
        self.button("space-switcher", "Switch space", Page::Browse.show(), cx)
            .w(px(width.clamp(28., 155.)))
            .h(px(28.))
            .px(px(3.))
            .gap(px(2.))
            .flex_none()
            .text_color(rgb(c.muted))
            .text_size(px(12.))
            .child(icon(Icon::Layers).size(px(15.)).text_color(rgb(if other {
                c.blue
            } else {
                c.muted
            })))
            .when(width >= 76., |b| {
                b.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(space.name.clone()),
                )
                .child(icon(Icon::Down).size(px(11.)).text_color(rgb(c.dim)))
            })
            .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone(), c)).into())
    }

    fn space_button(
        &self,
        label: &'static str,
        keys: impl Into<String>,
        cmd: Cmd,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = self.prefs.colors();
        let keys = keys.into();
        self.button(label, label, cmd, cx)
            .h(px(30.))
            .px_2()
            .gap_2()
            .flex_none()
            .text_size(px(12.))
            .child(label)
            .when(!keys.is_empty(), |b| b.child(key(keys, c)))
    }

    // Draw the split tree from its ratios. Rendering a TerminalView here
    // would change the remote window size just by browsing the picker.
    fn miniature(&self, layout: &Layout, focus: usize, c: Colors) -> Div {
        match layout {
            Layout::Leaf(id) => {
                let active = *id == focus;
                row()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .justify_center()
                    .overflow_hidden()
                    .bg(rgb(if active { c.selected } else { c.raised }))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(if active { c.blue } else { c.line }))
                    .px_1()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(if active { c.blue } else { c.muted }))
                            .child(self.ws.sessions[id].title().to_owned()),
                    )
            }
            Layout::Pair {
                axis,
                ratio,
                first,
                second,
                ..
            } => {
                let horizontal = *axis == Axis::Right;
                let pane = |node: &Layout, portion: f32| {
                    div()
                        .flex_none()
                        .min_w_0()
                        .min_h_0()
                        .p(px(2.))
                        .when(horizontal, |d| d.w(relative(portion)).h_full())
                        .when(!horizontal, |d| d.h(relative(portion)).w_full())
                        .child(self.miniature(node, focus, c))
                };
                div()
                    .size_full()
                    .flex()
                    .when(!horizontal, |d| d.flex_col())
                    .child(pane(first, *ratio))
                    .child(pane(second, 1. - *ratio))
            }
        }
    }

    fn space_preview(&self, index: usize) -> Div {
        let c = self.prefs.colors();
        let s = &self.ws.spaces.items[index];
        let mut body = col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(rgb(c.base))
            .border_l_1()
            .border_color(rgb(c.line))
            .p_3()
            .gap_2();
        let Some(tab) = s.tabs.get(s.current) else {
            return body
                .items_center()
                .justify_center()
                .child(icon(Icon::Layers).size(px(25.)).text_color(rgb(c.dim)))
                .child(title(s.name.clone()))
                .child(caption("No tabs yet", c));
        };
        let mut list = col()
            .id(("space-tabs", index))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for (i, t) in s.tabs.iter().enumerate() {
            let ids = t.layout.ids();
            let active = i == s.current;
            let unread = ids.iter().any(|id| self.ws.sessions[id].unread);
            list = list.child(
                row()
                    .h(px(23.))
                    .flex_none()
                    .gap_2()
                    .child(caption((i + 1).to_string(), c).w(px(17.)))
                    .child(
                        caption(self.ws.sessions[&t.focus].title().to_owned(), c)
                            .when(active, |d| {
                                d.text_color(rgb(c.blue)).font_weight(FontWeight::MEDIUM)
                            }),
                    )
                    .when(unread, |d| d.child(dot(c.blue)))
                    .child(spacer())
                    .when(ids.len() > 1, |d| {
                        d.child(caption(format!("{} panes", ids.len()), c).flex_none())
                    }),
            );
        }
        body = body
            .child(
                row()
                    .gap_2()
                    .child(title(s.name.clone()))
                    .child(spacer())
                    .when(tab.zoom, |d| d.child(key("Zoomed", c)))
                    .child(
                        caption(format!("Tab {} / {}", s.current + 1, s.tabs.len()), c).flex_none(),
                    ),
            )
            .child(div().h(px(110.)).w_full().flex_none().child(self.miniature(
                &tab.layout,
                tab.focus,
                c,
            )))
            .child(list);
        body
    }

    pub fn spaces_panel(&self, page: Page, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let spaces = &self.ws.spaces;
        let label = match page {
            Page::Browse => "Spaces",
            Page::Move(_) => "Move tab to space",
            Page::New(Some(_)) => "Move tab to a new space",
            Page::New(None) => "New space",
            Page::Rename(_) => "Rename space",
            Page::Remove(_) => "Remove space?",
        };
        let mut header = row()
            .flex_none()
            .h(px(48.))
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(rgb(c.line))
            .child(icon(Icon::Layers).text_color(rgb(c.blue)))
            .child(title(label).text_size(px(15.)))
            .child(spacer());
        let mut footer = row()
            .flex_none()
            .h(px(48.))
            .px_3()
            .gap_2()
            .border_t_1()
            .border_color(rgb(c.line));
        let accent = |button: Stateful<Div>| button.text_color(rgb(c.blue)).bg(rgb(c.selected));
        let mut panel = col()
            .w(px(if page.picker() { 654. } else { 486. }))
            .text_size(px(13.))
            .text_color(rgb(c.text));
        let body = if page.picker() {
            panel = panel.h(px(392.));
            let moving = if let Page::Move(id) = page {
                Some(id)
            } else {
                None
            };
            if page == Page::Browse
                && let Some(id) = self.ws.active()
            {
                header = header.child(self.space_button(
                    "Move tab",
                    primary("T"),
                    Page::Move(id).show(),
                    cx,
                ));
            }
            header = header.child(self.space_button(
                "New space",
                primary("N"),
                Cmd::Space(Action::Create),
                cx,
            ));
            let ids = self.space_indices(page);
            let mut list = col()
                .id("spaces-list")
                .track_scroll(&self.picker)
                .overflow_y_scroll()
                .min_h_0()
                .p_2()
                .gap_1()
                .w(px(294.))
                .flex_none();
            for (i, &index) in ids.iter().enumerate() {
                let space = &spaces.items[index];
                let active = index == spaces.active;
                let selected = i == self.choice;
                list = list.child(
                    self.button(
                        ("space", index),
                        format!("Preview space {}", space.name),
                        Cmd::Space(Action::Select(index)),
                        cx,
                    )
                    .h(px(44.))
                    .gap_2()
                    .pr_2()
                    .flex_none()
                    .w_full()
                    .when(selected, |d| d.bg(rgb(c.selected)))
                    .child(
                        div()
                            .w(px(2.))
                            .h(px(27.))
                            .when(selected, |d| d.bg(rgb(c.blue))),
                    )
                    .child(
                        icon(if active { Icon::Check } else { Icon::Layers })
                            .text_color(rgb(if active { c.blue } else { c.muted })),
                    )
                    .child(title(space.name.clone()))
                    .when(self.space_unread(space), |d| d.child(dot(c.blue)))
                    .child(spacer())
                    .child(caption(tabs(space), c).flex_none()),
                );
            }
            let mut content = row().flex_1().min_h_0().items_stretch();
            if let Some(&index) = ids.get(self.choice) {
                content = content.child(list).child(self.space_preview(index));
                if let Some(id) = moving {
                    if let Some(session) = self.ws.sessions.get(&id) {
                        footer = footer.child(caption(
                            format!("{}  ·  All panes move together", session.title()),
                            c,
                        ));
                    }
                } else {
                    footer = footer.child(self.space_button(
                        "Rename",
                        primary("E"),
                        Page::Rename(index).show(),
                        cx,
                    ));
                    if spaces.items.len() > 1 {
                        footer = footer.child(self.space_button(
                            "Remove…",
                            primary("⇧ ⌫"),
                            Page::Remove(index).show(),
                            cx,
                        ));
                    }
                }
                footer = footer.child(spacer()).child(accent(self.space_button(
                    if moving.is_some() {
                        "Move tab"
                    } else {
                        "Switch"
                    },
                    "↵",
                    Cmd::Space(Action::Choose(index)),
                    cx,
                )));
            } else {
                let first = moving.is_some() && spaces.items.len() == 1;
                content = content.justify_center().items_center().child(caption(
                    if first {
                        "Create a second space to move this tab."
                    } else {
                        "No matching spaces"
                    },
                    c,
                ));
                footer = footer.child(spacer()).child(accent(self.space_button(
                    "Create space",
                    "↵",
                    Cmd::Space(Action::Create),
                    cx,
                )));
            }
            col()
                .flex_1()
                .min_h_0()
                .child(
                    row()
                        .px_3()
                        .gap_2()
                        .h(px(46.))
                        .flex_none()
                        .border_b_1()
                        .border_color(rgb(c.line))
                        .child(icon(Icon::Search).text_color(rgb(c.muted)))
                        .child(self.query_field("Find a space…", cx)),
                )
                .child(content)
        } else {
            footer =
                footer
                    .child(spacer())
                    .child(self.space_button("Cancel", "Esc", page.back(), cx));
            let mut form = col().p_4().gap_3();
            if let Page::Remove(index) = page {
                if let Some(target) = spaces.destination(index) {
                    let source = &spaces.items[index];
                    form = form.child(title(source.name.clone())).child(
                        div().text_color(rgb(c.muted)).child(format!(
                            "{} will move to “{}”. All sessions will stay open.",
                            tabs(source),
                            spaces.items[target].name
                        )),
                    );
                    footer = footer.child(
                        self.space_button(
                            "Remove space",
                            primary("↵"),
                            Cmd::Space(Action::Remove(index)),
                            cx,
                        )
                        .bg(rgb(c.selected))
                        .text_color(rgb(c.amber)),
                    );
                }
            } else {
                form = form
                    .child(row().child(self.query_field("Space name", cx)))
                    .child(caption(
                        match page {
                            Page::New(Some(_)) => {
                                "The current tab and all its panes move together."
                            }
                            Page::New(None) => {
                                "Start with an empty tab bar. Hosts and credentials are shared."
                            }
                            _ => "Tabs, panes and connections stay in this space.",
                        },
                        c,
                    ));
                footer = footer.child(accent(self.space_button(
                    match page {
                        Page::New(Some(_)) => "Create and move",
                        Page::New(None) => "Create space",
                        _ => "Rename space",
                    },
                    "↵",
                    Cmd::Space(Action::Save),
                    cx,
                )));
            }
            form
        };
        header = header.child(self.tool(
            "close-spaces",
            "Close spaces",
            Icon::Close,
            Cmd::Dismiss,
            cx,
        ));
        panel
            .child(header)
            .child(body)
            .when_some(self.connect_error, |d, error| {
                d.child(
                    div()
                        .flex_none()
                        .mx_3()
                        .mb_2()
                        .text_size(px(12.))
                        .text_color(rgb(c.amber))
                        .child(error),
                )
            })
            .child(footer)
    }
}
