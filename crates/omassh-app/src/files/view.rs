use super::{
    Action, Browser, Id, Kind, Shell, Side, Status,
    queue::{Job, State},
    transfer::Outcome,
};
use crate::{Cmd, Cmd::File, theme::*, ui::Tip};
use gpui::{prelude::*, *};

pub(super) fn bytes(value: u64) -> String {
    if value < 1024 {
        return format!("{value} B");
    }
    let mut n = value as f64;
    for unit in ["KB", "MB", "GB", "TB", "PB"] {
        n /= 1024.;
        if n < 1024. {
            return format!("{n:.1} {unit}");
        }
    }
    format!("{value} B")
}

fn direction(side: Side) -> Icon {
    match side {
        Side::Local => Icon::Upload,
        Side::Remote => Icon::Download,
    }
}

fn line(label: &'static str, value: String, c: Colors) -> Div {
    row()
        .gap_2()
        .child(
            div()
                .w(px(84.))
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
}

impl Shell {
    pub fn file_review(&self, id: Id, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let mut details = col().p(px(18.)).gap(px(10.));
        let busy = self.files.as_ref().is_some_and(|b| b.queue.pending() > 0);
        let plan = self.file_plan(id);
        let valid = plan.is_ok();
        if let Ok((launch, plan)) = plan {
            let same = self
                .files
                .as_ref()
                .is_some_and(|f| f.host == id && f.launch == launch);
            details = details
                .child(line("SSH host", plan.connection.name.clone(), c))
                .child(line("Via", super::route(&plan), c))
                .child(line(
                    "Sign in",
                    if plan.saved.is_some() {
                        "Saved password · One attempt".into()
                    } else {
                        plan.auth
                    },
                    c,
                ))
                .child(line("Client", launch.client.display().to_string(), c));
            let (note, tint) = if busy {
                (
                    "Finish or cancel the current transfers before switching hosts.",
                    c.amber,
                )
            } else if self.files.is_some() && !same {
                (
                    "Opening this route will close the previous file browser and clear its transfer history.",
                    c.amber,
                )
            } else {
                (
                    "Files opens a separate SFTP connection. Verify the host key in a terminal first.",
                    c.muted,
                )
            };
            details = details.child(div().text_size(px(12.)).text_color(rgb(tint)).child(note));
        } else if let Err(error) = plan {
            details = details.child(div().text_color(rgb(c.amber)).child(error));
        }
        let label = if busy { "View transfers" } else { "Open files" };
        col()
            .w(px(514.))
            .child(
                row()
                    .h(px(50.))
                    .px(px(18.))
                    .gap(px(9.))
                    .border_b_1()
                    .border_color(rgb(c.line))
                    .child(icon(Icon::Folder).text_color(rgb(c.blue)))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(16.))
                            .child("Browse files"),
                    ),
            )
            .child(details)
            .child(
                row()
                    .px(px(12.))
                    .h(px(52.))
                    .border_t_1()
                    .border_color(rgb(c.line))
                    .gap(px(8.))
                    .child(
                        self.button("choose-files", "Choose SFTP host", File(Action::Choose), cx)
                            .h(px(28.))
                            .px_2()
                            .text_color(rgb(c.muted))
                            .child("Choose host"),
                    )
                    .child(spacer())
                    .child(
                        self.button("cancel-files", "Cancel", Cmd::Dismiss, cx)
                            .h(px(28.))
                            .px_2()
                            .child("Cancel"),
                    )
                    .when(valid || busy, |d| {
                        d.child(
                            self.button("open-files", label, File(Action::Connect(id)), cx)
                                .px(px(10.))
                                .h(px(28.))
                                .gap(px(8.))
                                .bg(rgb(c.selected))
                                .text_color(rgb(c.blue))
                                .child(label)
                                .child(key("↵", c)),
                        )
                    }),
            )
    }

    pub fn files_indicator(&self, b: &Browser, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.prefs.colors();
        let pending = b.queue.pending();
        let (title, tint) = if b.queue.review().is_some() {
            ("Review overwrite".into(), c.amber)
        } else if matches!(b.status, Status::Offline(_)) {
            ("SFTP offline".into(), c.amber)
        } else if pending > 0 {
            (format!("Transfers · {pending}"), c.blue)
        } else if b
            .queue
            .jobs
            .iter()
            .any(|j| matches!(j.state, State::Finished(Outcome::Failed(_))))
        {
            ("Transfer failed".into(), c.amber)
        } else {
            (format!("Files · {}", b.name), c.muted)
        };
        self.button(
            "files-indicator",
            "Return to Files",
            File(Action::Toggle),
            cx,
        )
        .min_w_0()
        .max_w(px(180.))
        .px(px(7.))
        .h(px(24.))
        .gap(px(6.))
        .text_color(rgb(tint))
        .child(icon(Icon::Folder).size(px(14.)).text_color(rgb(tint)))
        .child(div().min_w_0().truncate().child(title))
    }

    pub fn files_view(&self, w: f32, h: f32, cx: &mut Context<Self>) -> Div {
        let b = self.files.as_ref().unwrap();
        let c = self.prefs.colors();
        let (status, tint) = match b.status {
            Status::Connecting => ("Connecting", c.blue),
            Status::Ready => ("SFTP", c.green),
            Status::Offline(_) => ("Offline", c.amber),
        };
        let title = row()
            .flex_none()
            .h(px(48.))
            .px(px(12.))
            .gap(px(7.))
            .border_b_1()
            .border_color(rgb(c.line))
            .bg(rgb(c.raised))
            .child(icon(Icon::Folder).text_color(rgb(c.blue)))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .child("Files"),
            )
            .child(div().text_color(rgb(c.dim)).child("/"))
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(b.name.clone()),
                    )
                    .child(
                        div()
                            .id("files-route")
                            .truncate()
                            .text_color(rgb(c.muted))
                            .text_size(px(11.))
                            .child(b.route.clone())
                            .tooltip({
                                let text = b.route.clone();
                                move |_, cx| cx.new(|_| Tip(text.clone(), c)).into()
                            }),
                    ),
            )
            .child(dot(tint))
            .child(div().text_size(px(11.)).text_color(rgb(tint)).child(status))
            .child(self.tool(
                "change-files",
                "Choose SFTP host",
                Icon::Server,
                File(Action::Choose),
                cx,
            ))
            .child(self.tool(
                "end-files",
                "Disconnect Files",
                Icon::Power,
                File(Action::Disconnect),
                cx,
            ))
            .child(self.tool(
                "hide-files",
                "Hide Files",
                Icon::Close,
                File(Action::Toggle),
                cx,
            ));
        let panes = row()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .child(self.file_pane(b, Side::Local, cx))
            .child(div().flex_none().w(px(1.)).bg(rgb(c.line)))
            .child(self.file_pane(b, Side::Remote, cx));
        let mut panel = col()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(c.base))
            .rounded_lg()
            .border_1()
            .border_color(rgb(c.line))
            .child(title);
        if let Status::Offline(error) = &b.status {
            panel = panel.child(
                row()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .bg(rgb(c.raised))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(rgb(c.amber))
                            .child(error.clone()),
                    )
                    .child(
                        self.button(
                            "reconnect-files",
                            "Reconnect Files",
                            File(Action::Review(b.host)),
                            cx,
                        )
                        .h(px(28.))
                        .px_2()
                        .bg(rgb(c.selected))
                        .text_color(rgb(c.blue))
                        .child("Reconnect"),
                    ),
            );
        }
        panel = panel.child(panes);
        let queue_height = if b.queue.jobs.is_empty() {
            if h < 480. { 34. } else { 70. }
        } else {
            let max_rows = if h < 480. {
                2
            } else if h < 640. {
                3
            } else {
                4
            };
            let row_height = if h < 480. { 40. } else { 49. };
            36. + row_height * b.queue.jobs.len().min(max_rows) as f32
        };
        panel = panel.child(self.transfers(b, queue_height, h < 480., cx));
        let mut hints = row()
            .flex_none()
            .h(px(33.))
            .gap(px(6.))
            .px(px(10.))
            .border_t_1()
            .border_color(rgb(c.line))
            .text_size(px(11.))
            .text_color(rgb(c.muted))
            .bg(rgb(c.raised));
        if let Some(message) = &b.notice {
            hints = hints.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(c.amber))
                    .child(message.clone()),
            );
        } else if b.in_queue {
            hints = hints
                .child(key("↑ ↓", c))
                .child("Select")
                .child(key("X", c))
                .child("Cancel")
                .child(key("R", c))
                .child("Retry")
                .child(key("Tab", c))
                .child("Files");
        } else {
            hints = hints
                .child(key("Tab", c))
                .child("Pane")
                .child(key("↵", c))
                .child("Open")
                .child(key("C", c))
                .child(b.active.action())
                .child(key("Q", c))
                .child("Queue")
                .when(w > 650., |d| d.child(key("⌫", c)).child("Parent"));
        }
        panel = panel.child(hints.child(spacer()).child(key("Esc", c)).child("Hide"));
        if let Some(job) = b.queue.review() {
            panel = panel.child(self.overwrite(job, cx))
        }
        panel
    }

    fn file_pane(&self, b: &Browser, side: Side, cx: &mut Context<Self>) -> Div {
        let pane = b.pane(side);
        let c = self.prefs.colors();
        let active = b.active == side && !b.in_queue;
        let tint = if active { c.blue } else { c.muted };
        let i = side as usize;
        let (label, glyph) = match side {
            Side::Local => ("Local", Icon::Panel),
            Side::Remote => ("Remote", Icon::Server),
        };
        let header = row()
            .flex_none()
            .h(px(36.))
            .px(px(8.))
            .gap(px(3.))
            .child(
                self.button(
                    ("pane", i),
                    format!("Focus {label}"),
                    File(Action::Focus(side)),
                    cx,
                )
                .h(px(26.))
                .px(px(4.))
                .gap(px(6.))
                .text_color(rgb(tint))
                .child(icon(glyph).text_color(rgb(tint)))
                .child(label),
            )
            .child(spacer())
            .child(self.tool(
                ("home", i),
                "Home folder",
                Icon::Home,
                File(Action::Home(side)),
                cx,
            ))
            .child(self.tool(
                ("parent", i),
                "Parent folder",
                Icon::Up,
                File(Action::Up(side)),
                cx,
            ))
            .child(self.tool(
                ("refresh", i),
                "Refresh folder",
                Icon::Refresh,
                File(Action::Refresh(side)),
                cx,
            ));
        let path = if pane.path.is_empty() {
            if pane.loading {
                "Loading…".to_string()
            } else {
                "—".to_string()
            }
        } else {
            pane.path.clone()
        };
        let breadcrumb = row()
            .flex_none()
            .px(px(12.))
            .gap(px(6.))
            .h(px(28.))
            .border_b_1()
            .border_color(rgb(if active { c.blue } else { c.line }))
            .text_size(px(12.))
            .text_color(rgb(c.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .id(("path", i))
                    .overflow_x_scroll()
                    .whitespace_nowrap()
                    .child(path.clone())
                    .tooltip(move |_, cx| cx.new(|_| Tip(path.clone(), c)).into()),
            )
            .when(pane.loading, |d| d.child(dot(c.blue)));
        let n = pane.rows.entries.len();
        let mut items = col()
            .min_h_0()
            .flex_1()
            .overflow_hidden()
            .px(px(5.))
            .py(px(4.));
        if let Some(reason) = &pane.error {
            items = items.child(
                div()
                    .px_2()
                    .py_1()
                    .text_size(px(12.))
                    .text_color(rgb(c.amber))
                    .child(reason.clone()),
            );
        }
        if n > 0 {
            items = items.child(
                uniform_list(
                    ("files-list", i),
                    n,
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        range.filter_map(|ix| s.file_row(side, ix, cx)).collect()
                    }),
                )
                .track_scroll(&pane.scroll)
                .min_h_0()
                .flex_1()
                .w_full(),
            );
        } else if pane.error.is_none() {
            items = items.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(rgb(c.dim))
                    .child(icon(Icon::Folder).size(px(21.)).text_color(rgb(c.dim)))
                    .child(if pane.loading || matches!(b.status, Status::Connecting) {
                        "Loading…"
                    } else if !b.ready() {
                        "Disconnected"
                    } else {
                        "Empty folder"
                    }),
            );
        }
        let count = if pane.rows.skipped > 0 {
            format!("{n} · {} skipped", pane.rows.skipped)
        } else if n == 1 {
            "1 item".into()
        } else {
            format!("{n} items")
        };
        let enabled = b.ready()
            && !pane.loading
            && pane.error.is_none()
            && !b.pane(side.other()).loading
            && b.pane(side.other()).error.is_none()
            && !b.pane(side.other()).path.is_empty()
            && pane
                .entry()
                .is_some_and(|e| matches!(e.info.kind, Kind::Folder | Kind::File));
        let bottom = row()
            .flex_none()
            .h(px(39.))
            .gap_1()
            .px(px(10.))
            .border_t_1()
            .border_color(rgb(c.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(rgb(c.dim))
                    .child(count),
            )
            .child(
                self.button(("transfer", i), side.action(), File(Action::Copy(side)), cx)
                    .h(px(26.))
                    .px(px(9.))
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(if enabled { c.blue } else { c.dim }))
                    .when(enabled, |d| d.bg(rgb(c.selected)))
                    .child(
                        icon(direction(side))
                            .size(px(14.))
                            .text_color(rgb(if enabled { c.blue } else { c.dim })),
                    )
                    .child(side.action()),
            );
        col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(header)
            .child(breadcrumb)
            .child(items)
            .child(bottom)
    }
    fn file_row(&self, side: Side, ix: usize, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let c = self.prefs.colors();
        let b = self.files.as_ref()?;
        let pane = b.pane(side);
        let e = pane.rows.entries.get(ix)?;
        let picked = ix == pane.selected;
        let focused = b.active == side && !b.in_queue;
        let (glyph, tint, detail) = match e.info.kind {
            Kind::Folder => (Icon::Folder, c.blue, String::new()),
            Kind::File => (Icon::Document, c.muted, bytes(e.info.size)),
            Kind::Link => (Icon::Route, c.amber, "Link".into()),
            Kind::Special => (Icon::Document, c.dim, "Special".into()),
        };
        let name = e.name.clone();
        Some(
            row()
                .id(ix)
                .w_full()
                .h(px(29.))
                .px(px(7.))
                .gap(px(7.))
                .rounded(px(5.))
                .cursor_pointer()
                .when(picked, |d| {
                    d.bg(rgb(if focused { c.selected } else { c.raised }))
                })
                .when(!picked, |d| d.hover(move |d| d.bg(rgb(c.hover))))
                .child(icon(glyph).text_color(rgb(tint)).size(px(15.)))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(px(12.))
                        .child(name.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(rgb(c.muted))
                        .child(detail),
                )
                .tooltip(move |_, cx| cx.new(|_| Tip(name.clone(), c)).into())
                .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                    let cmd = if e.click_count() == 2 {
                        Action::Open(side, ix)
                    } else {
                        Action::Select(side, ix)
                    };
                    s.dispatch(File(cmd), cx);
                    cx.stop_propagation();
                })),
        )
    }

    fn transfers(&self, b: &Browser, height: f32, compact: bool, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let count = b.queue.pending();
        let heading = row()
            .flex_none()
            .h(px(32.))
            .px(px(11.))
            .gap(px(7.))
            .child(
                icon(Icon::Layers)
                    .size(px(15.))
                    .text_color(rgb(if b.in_queue { c.blue } else { c.muted })),
            )
            .child(div().font_weight(FontWeight::MEDIUM).child("Transfers"))
            .when(count > 0, |d| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(c.blue))
                        .child(format!("{count} pending")),
                )
            })
            .child(spacer())
            .when(b.queue.jobs.iter().any(|j| !j.pending()), |d| {
                d.child(
                    self.button(
                        "clear-transfers",
                        "Clear finished transfers",
                        File(Action::Clear),
                        cx,
                    )
                    .px(px(6.))
                    .h(px(23.))
                    .text_size(px(11.))
                    .text_color(rgb(c.muted))
                    .child("Clear finished"),
                )
            });
        let mut area = col()
            .h(px(height))
            .flex_none()
            .border_t_1()
            .border_color(rgb(c.line))
            .child(heading);
        if b.queue.jobs.is_empty() {
            if height > 50. {
                area = area.child(
                    div()
                        .px(px(12.))
                        .pt(px(3.))
                        .text_size(px(12.))
                        .text_color(rgb(c.dim))
                        .child("Select a file or folder to upload or download."),
                );
            }
            return area;
        }
        let rows = col()
            .id("sftp-queue")
            .track_scroll(&b.queue_scroll)
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .px(px(6.))
            .pb(px(4.))
            .gap(px(2.));
        area.child(
            rows.children(
                b.queue
                    .jobs
                    .iter()
                    .enumerate()
                    .map(|(ix, job)| self.job_row(b, ix, job, compact, cx)),
            ),
        )
    }

    fn job_row(
        &self,
        b: &Browser,
        ix: usize,
        job: &Job,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = self.prefs.colors();
        let p = &job.progress;
        let spec = &job.spec;
        let target = spec
            .from
            .other()
            .join(&spec.destination_dir, &spec.name)
            .unwrap_or_default();
        let (status, tint) = match &job.state {
            State::Queued => ("Queued", c.muted),
            State::Running if job.cancel.requested() => ("Cancelling", c.amber),
            State::Running => ("Copying", c.blue),
            State::Finished(Outcome::Done) => ("Done", c.green),
            State::Finished(Outcome::Cancelled) => ("Cancelled", c.muted),
            State::Finished(Outcome::Failed(_)) => ("Failed", c.amber),
            State::Finished(Outcome::Confirm(_)) => ("Review", c.amber),
        };
        let mut detail = match &job.state {
            State::Running if p.size > 0 => format!("{} / {}", bytes(p.current), bytes(p.size)),
            State::Finished(Outcome::Done | Outcome::Cancelled) => format!(
                "{} {} · {}",
                p.files,
                if p.files == 1 { "file" } else { "files" },
                bytes(p.bytes)
            ),
            State::Finished(Outcome::Failed(error)) if p.files > 0 => {
                format!("{} copied · {error}", p.files)
            }
            State::Finished(Outcome::Failed(error)) => error.clone(),
            _ => target.clone(),
        };
        if p.skipped > 0 {
            detail.push_str(&format!(" · {} skipped", p.skipped));
        }
        let title = if p.path.is_empty()
            || matches!(
                job.state,
                State::Finished(Outcome::Done | Outcome::Cancelled)
            ) {
            &spec.name
        } else {
            &p.path
        };
        let tip = format!(
            "{}  →  {}   ·   {}",
            spec.from
                .join(&spec.source_dir, &spec.name)
                .unwrap_or_default(),
            target,
            detail
        );
        let mut info = col()
            .line_height(px(if compact { 14. } else { 16. }))
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .child(div().truncate().text_size(px(12.)).child(title.clone()))
            .child(
                div()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(rgb(
                        if matches!(job.state, State::Finished(Outcome::Failed(_))) {
                            c.amber
                        } else {
                            c.muted
                        },
                    ))
                    .child(detail),
            );
        if job.state == State::Running {
            let fraction = (p.current as f32 / p.size.max(1) as f32).min(1.);
            info = info.child(
                div()
                    .h(px(2.))
                    .w_full()
                    .bg(rgb(c.line))
                    .child(div().h_full().w(relative(fraction)).bg(rgb(c.blue))),
            );
        }
        let mut r = row()
            .rounded(px(6.))
            .h(px(if compact { 38. } else { 47. }))
            .flex_none()
            .px(px(5.))
            .gap(px(5.))
            .when(ix == b.queue.selected, |d| {
                d.bg(rgb(if b.in_queue { c.selected } else { c.raised }))
            })
            .child(
                self.button(
                    ("transfer-job", job.id),
                    format!("{} {}", spec.from.action(), spec.name),
                    File(Action::SelectJob(ix)),
                    cx,
                )
                .h_full()
                .gap(px(9.))
                .px(px(4.))
                .min_w_0()
                .flex_1()
                .child(icon(direction(spec.from)).text_color(rgb(tint)))
                .child(info)
                .child(div().text_size(px(11.)).text_color(rgb(tint)).child(status))
                .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone(), c)).into()),
            );
        if job.pending() {
            r = r.child(self.tool(
                ("cancel-copy", job.id),
                "Cancel transfer",
                Icon::Square,
                File(Action::Cancel(job.id)),
                cx,
            ));
        } else if job.retryable() && b.ready() {
            r = r.child(
                self.button(
                    ("retry-copy", job.id),
                    "Retry transfer",
                    File(Action::Retry(job.id)),
                    cx,
                )
                .text_color(rgb(c.blue))
                .px_2()
                .h(px(26.))
                .bg(rgb(c.chrome))
                .text_size(px(12.))
                .child("Retry"),
            );
        }
        r
    }

    fn overwrite(&self, job: &Job, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let spec = &job.spec;
        let folder = spec.kind == Kind::Folder;
        let (question, explanation, confirm) = if folder {
            (
                "Merge folders?",
                "Files with matching names will be replaced. Other items stay in place. Cancelling later keeps files already copied.",
                "Merge",
            )
        } else {
            (
                "Replace file?",
                "An item already exists here. The original stays in place until the new file is complete.",
                "Replace",
            )
        };
        let (src, dst) = if spec.from == Side::Local {
            ("Local", "Remote")
        } else {
            ("Remote", "Local")
        };
        let path = |side: Side, dir: &str| side.join(dir, &spec.name).unwrap_or_default();
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x06080f99))
            .flex()
            .items_center()
            .justify_center()
            .child(
                col()
                    .w(px(448.))
                    .bg(rgb(c.raised))
                    .rounded(px(11.))
                    .shadow_lg()
                    .border_1()
                    .border_color(rgb(c.line))
                    .child(
                        col()
                            .p(px(16.))
                            .gap(px(10.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(15.))
                                    .child(question),
                            )
                            .child(line(src, path(spec.from, &spec.source_dir), c))
                            .child(line(dst, path(spec.from.other(), &spec.destination_dir), c))
                            .child(
                                div()
                                    .text_color(rgb(c.muted))
                                    .text_size(px(12.))
                                    .child(explanation),
                            ),
                    )
                    .child(
                        row()
                            .border_t_1()
                            .border_color(rgb(c.line))
                            .px(px(12.))
                            .h(px(50.))
                            .gap_2()
                            .child(spacer())
                            .child(
                                self.button(
                                    "skip-copy",
                                    "Cancel overwrite",
                                    File(Action::Cancel(job.id)),
                                    cx,
                                )
                                .gap_2()
                                .px_2()
                                .h(px(28.))
                                .child("Cancel")
                                .child(key("Esc", c)),
                            )
                            .child(
                                self.button(
                                    "approve-copy",
                                    confirm,
                                    File(Action::Approve(job.id)),
                                    cx,
                                )
                                .gap_2()
                                .px_2()
                                .h(px(28.))
                                .bg(rgb(c.chrome))
                                .text_color(rgb(c.amber))
                                .child(confirm)
                                .child(key(
                                    if cfg!(target_os = "macos") {
                                        "⌘ ↵"
                                    } else {
                                        "Ctrl ↵"
                                    },
                                    c,
                                )),
                            ),
                    ),
            )
    }
}
