use super::{Action, Entry, Filter, Level, Source};
use crate::{Cmd, Shell, theme::*, ui::Tip};
use gpui::{prelude::*, *};

impl Filter {
    fn name(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Attention => "Needs attention",
            Self::Tunnels => "Tunnels",
            Self::Transfers => "Transfers",
            Self::Runs => "Runs",
            Self::Sessions => "Sessions",
        }
    }
}

impl Source {
    fn icon(self) -> Icon {
        match self {
            Self::Tunnel(_) => Icon::Route,
            Self::Files | Self::Transfer(_) => Icon::Folder,
            Self::Run(_) => Icon::Script,
            Self::Session(_) => Icon::Term,
        }
    }
    fn action(self) -> &'static str {
        match self {
            Self::Tunnel(_) => "Open tunnels",
            Self::Files | Self::Transfer(_) => "Open Files",
            Self::Run(_) => "Open results",
            Self::Session(_) => "Open session",
        }
    }
    fn has_output(self) -> bool {
        matches!(self, Self::Run(_) | Self::Session(_))
    }
}
impl Level {
    fn color(self, c: Colors) -> u32 {
        match self {
            Self::Decision | Self::Problem => c.amber,
            Self::Active | Self::Unread => c.blue,
            Self::Finished => c.green,
            Self::Detached | Self::Quiet => c.muted,
        }
    }
}

fn label(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(color))
        .child(text.into())
}

impl Shell {
    pub fn activity_return(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let c = self.prefs.colors();
        self.activity
            .returning(self.overlay, self.ws.active())
            .then(|| {
                self.button(
                    "activity-return",
                    "Return from activity",
                    Cmd::ActivityAction(Action::Toggle),
                    cx,
                )
                .text_size(px(12.))
                .text_color(rgb(c.blue))
                .gap_1()
                .px_2()
                .h(px(26.))
                .child(icon(Icon::Left))
                .child("Return")
                .child(key(self.hint(crate::Shortcut::Activity).to_owned(), c))
            })
    }

    pub fn activity_indicator(&self, w: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let shortcut = self.hint(crate::Shortcut::Activity).to_owned();
        let c = self.prefs.colors();
        let count = self.activity_feed(false, cx).attention;
        let back = self.activity.returning(self.overlay, self.ws.active());
        let title = if back {
            "Return to workspace"
        } else {
            "Activity"
        };
        let color = if back {
            c.blue
        } else if count > 0 {
            c.amber
        } else {
            c.muted
        };
        self.button(
            "activity-status",
            title,
            Cmd::ActivityAction(Action::Toggle),
            cx,
        )
        .h(px(24.))
        .px_2()
        .gap_1()
        .flex_none()
        .text_color(rgb(color))
        .child(
            icon(if back { Icon::Left } else { Icon::Activity })
                .size(px(15.))
                .text_color(rgb(color)),
        )
        .when(w >= 900. || back, |d| {
            d.child(if back { "Return" } else { "Activity" })
        })
        .when(back && w >= 900., |d| {
            d.child(key(self.hint(crate::Shortcut::Activity).to_owned(), c))
        })
        .when(!back && count > 0, |d| d.child(count.to_string()))
        .tooltip(move |_, cx| cx.new(|_| Tip(format!("{title}  ·  {shortcut}"), c)).into())
    }

    fn activity_detail(&self, row_data: &Entry, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let d = &row_data.detail;
        let color = row_data.level.color(c);
        let source = row_data.source;
        let mut body = col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .p_4()
            .gap_2()
            .bg(rgb(c.base))
            .child(
                row()
                    .gap_2()
                    .child(icon(source.icon()).text_color(rgb(c.muted)))
                    .child(label(d.subtitle.clone(), c.muted).min_w_0().truncate())
                    .child(spacer())
                    .child(dot(color))
                    .child(label(row_data.status, color).flex_none()),
            )
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(d.title.clone()),
            );
        let mut detail = col()
            .id("activity-detail")
            .track_scroll(&self.activity.detail)
            .overflow_x_scroll()
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(
                label(d.route.clone(), c.muted)
                    .whitespace_nowrap()
                    .flex_none(),
            )
            .child(
                label(
                    d.message.clone(),
                    if row_data.level.attention() {
                        c.amber
                    } else {
                        c.muted
                    },
                )
                .flex_none()
                .line_height(px(18.)),
            );
        if let Some(percent) = d.progress {
            detail = detail.child(
                div()
                    .flex_none()
                    .h(px(4.))
                    .bg(rgb(c.line))
                    .rounded_full()
                    .child(
                        div()
                            .h_full()
                            .w(relative(percent))
                            .bg(rgb(c.blue))
                            .rounded_full(),
                    ),
            );
        }
        if source.has_output() {
            if self.activity.revealed {
                // Read a single visible screen on demand. No input, PTY
                // resize, scrollback search or inspection of prompt text.
                let output = match source {
                    Source::Run(i) => self.snippets.peek_output(i),
                    Source::Session(id) => {
                        self.terminals.get(&id).map(|v| v.read(cx).visible_text())
                    }
                    _ => None,
                }
                .unwrap_or_default();
                let text = output.trim_end();
                let start = text.rmatch_indices('\n').nth(23).map_or(0, |(i, _)| i + 1);
                let excerpt = if text.is_empty() {
                    "No output available".to_string()
                } else {
                    text[start..].replace('\t', "    ")
                };
                let mono = if cfg!(target_os = "macos") {
                    "Menlo"
                } else if cfg!(windows) {
                    "Consolas"
                } else {
                    "DejaVu Sans Mono"
                };
                detail = detail.child(
                    div()
                        .border_t_1()
                        .border_color(rgb(c.line))
                        .pt_2()
                        .flex_none()
                        .text_size(px(12.))
                        .font_family(mono)
                        .line_height(px(18.))
                        .whitespace_nowrap()
                        .child(excerpt),
                );
            } else {
                detail = detail.child(
                    row()
                        .pt_2()
                        .gap_2()
                        .child(key("Space", c))
                        .child(label("Peek at output", c.muted)),
                );
            }
        }
        body = body.child(detail);
        body
    }

    pub fn activity_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let (attention, rows) = self.activity_rows(cx);
        let index = rows
            .iter()
            .position(|e| Some(e.source) == self.activity.selected)
            .unwrap_or(0);
        self.activity.select(&rows, index, &self.picker);
        let head = row()
            .px_4()
            .gap_2()
            .flex_none()
            .h(px(46.))
            .border_b_1()
            .border_color(rgb(c.line))
            .child(icon(Icon::Activity).text_color(rgb(c.blue)))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Activity"),
            )
            .child(label(
                if attention == 0 {
                    "No issues".into()
                } else {
                    format!("Needs attention · {attention}")
                },
                if attention == 0 { c.muted } else { c.amber },
            ))
            .child(spacer())
            .child(key(self.hint(crate::Shortcut::Activity).to_owned(), c))
            .child(self.tool(
                "activity-close",
                "Close activity",
                Icon::Close,
                Cmd::ActivityAction(Action::Close),
                cx,
            ));
        let search = row()
            .flex_none()
            .h(px(40.))
            .px_4()
            .gap_2()
            .bg(rgb(c.base))
            .border_b_1()
            .border_color(rgb(c.line))
            .child(icon(Icon::Search).text_color(rgb(c.dim)))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(if self.query.is_empty() { c.dim } else { c.text }))
                    .child(if self.query.is_empty() {
                        "Filter by host, name or status…".to_owned()
                    } else {
                        format!("{}▏", self.query)
                    }),
            )
            .child(self.input_target(cx));
        let mut filters = row()
            .flex_none()
            .h(px(42.))
            .px_3()
            .gap_1()
            .border_b_1()
            .border_color(rgb(c.line));
        for (i, filter) in Filter::ALL.into_iter().enumerate() {
            let selected = filter == self.activity.filter;
            filters = filters.child(
                self.button(
                    ("activity-filter", i),
                    filter.name(),
                    Cmd::ActivityAction(Action::Filter(filter)),
                    cx,
                )
                .h(px(26.))
                .px_2()
                .text_size(px(12.))
                .text_color(rgb(c.muted))
                .when(selected, |d| {
                    d.bg(rgb(c.selected))
                        .text_color(rgb(c.blue))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .child(filter.name()),
            );
        }
        filters = filters.child(spacer()).child(key("Tab", c));
        let mut foot = row()
            .flex_none()
            .h(px(46.))
            .border_t_1()
            .border_color(rgb(c.line))
            .px_3()
            .gap_2()
            .child(key("Esc", c))
            .child(label("Close", c.muted));
        let body = if let Some(selected) = rows.get(index) {
            let mut list = col()
                .id("activity-list")
                .w(px(309.))
                .p_2()
                .gap_1()
                .overflow_y_scroll()
                .track_scroll(&self.picker)
                .border_r_1()
                .border_color(rgb(c.line));
            for (i, r) in rows.iter().enumerate() {
                let color = r.level.color(c);
                let active = i == index;
                let name = format!("Peek {} {}", r.detail.subtitle, r.detail.title);
                list = list.child(
                    self.button(
                        ("activity-row", i),
                        name,
                        Cmd::ActivityAction(Action::Peek(r.source)),
                        cx,
                    )
                    .h(px(42.))
                    .flex_none()
                    .w_full()
                    .pr_2()
                    .gap_2()
                    .when(active, |d| d.bg(rgb(c.selected)))
                    .child(
                        div()
                            .w(px(2.))
                            .h(px(30.))
                            .when(active, |d| d.bg(rgb(c.blue))),
                    )
                    .child(icon(r.source.icon()).text_color(rgb(if active {
                        c.blue
                    } else {
                        c.muted
                    })))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(r.detail.title.clone()),
                            )
                            .child(label(r.detail.subtitle.clone(), c.muted).truncate()),
                    )
                    .child(label(r.status, color).flex_none()),
                );
            }
            if selected.source.has_output() {
                foot = foot.child(key("Space", c)).child(label(
                    if self.activity.revealed {
                        "Hide output"
                    } else {
                        "Peek"
                    },
                    c.muted,
                ));
            }
            let title = selected.source.action();
            foot = foot
                .child(spacer())
                .child(label(format!("{} / {}", index + 1, rows.len()), c.dim))
                .child(
                    self.button(
                        "activity-jump",
                        title,
                        Cmd::ActivityAction(Action::Open(selected.source)),
                        cx,
                    )
                    .px_3()
                    .h(px(30.))
                    .gap_2()
                    .bg(rgb(c.selected))
                    .text_size(px(12.))
                    .text_color(rgb(c.blue))
                    .child(title)
                    .child(key("↵", c)),
                );
            row()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .child(list)
                .child(self.activity_detail(selected, cx))
        } else {
            let (title, hint) = if !self.query.is_empty() {
                ("No matches", "Try a different name or clear the filter.")
            } else if self.activity.filter == Filter::Attention {
                ("You’re caught up", "No failures or pending decisions.")
            } else if self.activity.filter == Filter::All {
                (
                    "No activity yet",
                    "Tunnels, transfers, runs and detached sessions appear here.",
                )
            } else {
                (
                    "Nothing in this view",
                    "Choose All to see the rest of your activity.",
                )
            };
            col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .bg(rgb(c.base))
                .child(icon(Icon::Activity).size(px(23.)).text_color(rgb(c.dim)))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(label(hint, c.muted))
        };
        col()
            .w(px(690.))
            .h(px(416.))
            .text_color(rgb(c.text))
            .text_size(px(13.))
            .child(head)
            .child(search)
            .child(filters)
            .child(body)
            .child(foot)
    }
}
