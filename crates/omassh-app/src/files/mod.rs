mod fs;
mod queue;
#[cfg(test)]
mod tests;
mod transfer;
mod view;
mod worker;

use crate::{
    Cmd, Id, Overlay, Shell,
    connect::{Plan, Use},
};
pub use fs::Side;
use fs::{Entry, Kind, Listing};
use gpui::{Context, ScrollHandle, ScrollStrategy, Task, UniformListScrollHandle};
use queue::Queue;
use transfer::CopySpec;
use worker::{Event, Launch, Request};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Toggle,
    Review(Id),
    Connect(Id),
    Disconnect,
    Choose,
    Focus(Side),
    Select(Side, usize),
    Open(Side, usize),
    Home(Side),
    Up(Side),
    Refresh(Side),
    Copy(Side),
    SelectJob(usize),
    Cancel(usize),
    Retry(usize),
    Approve(usize),
    Clear,
}

#[derive(Default)]
struct Pane {
    home: String,
    path: String,
    loading: bool,
    refresh_after_load: bool,
    selected: usize,
    rows: Listing,
    error: Option<String>,
    scroll: UniformListScrollHandle,
}
impl Pane {
    fn entry(&self) -> Option<&Entry> {
        self.rows.entries.get(self.selected)
    }
    fn select(&mut self, index: usize) {
        self.selected = index.min(self.rows.entries.len().saturating_sub(1));
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
    }
    fn loaded(&mut self, path: String, result: fs::Result<Listing>) {
        self.loading = false;
        match result {
            Ok(rows) => {
                let previous = self.entry().filter(|_| path == self.path).map(|e| &e.name);
                let index = rows
                    .entries
                    .iter()
                    .position(|e| Some(&e.name) == previous)
                    .unwrap_or_default();
                self.rows = rows;
                self.path = path;
                self.error = None;
                self.select(index);
            }
            Err(message) => self.error = Some(message),
        }
    }
}

enum Status {
    Connecting,
    Ready,
    Offline(String),
}

pub struct Browser {
    pub host: Id,
    name: String,
    route: String,
    launch: Launch,
    local: Pane,
    remote: Pane,
    active: Side,
    in_queue: bool,
    queue: Queue,
    queue_scroll: ScrollHandle,
    status: Status,
    notice: Option<String>,
    requests: async_channel::Sender<Request>,
    closed: async_channel::Receiver<()>,
    _listener: Task<()>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Browser {
    pub fn shutdown(&self) -> async_channel::Receiver<()> {
        for job in &self.queue.jobs {
            job.cancel.set();
        }
        self.requests.close();
        self.closed.clone()
    }
    pub fn focus_activity_job(&mut self, id: usize) {
        // An overwrite takes priority over queue navigation, including
        // navigation from Activity. Only the Files dialog may approve it.
        if self.queue.review().is_none()
            && let Some(index) = self.queue.jobs.iter().position(|j| j.id == id)
        {
            self.in_queue = true;
            self.queue.selected = index;
            self.queue_scroll.scroll_to_item(index);
        }
    }

    pub fn activity(&self, feed: &mut crate::activity::Feed) {
        use crate::activity::{
            Detail,
            Level::{Active, Decision, Problem, Quiet},
            Source,
        };
        use queue::State::*;
        use transfer::Outcome::*;
        use view::bytes;
        if let Status::Offline(message) = &self.status {
            feed.add(Source::Files, Problem, "Offline", || Detail {
                title: self.name.clone(),
                subtitle: "SFTP connection".into(),
                route: self.route.clone(),
                message: message.clone(),
                progress: None,
            });
        }
        for job in self.queue.jobs.iter().rev() {
            let (level, status) = match &job.state {
                Queued => (Active, "Queued"),
                Running if job.cancel.requested() => (Active, "Cancelling"),
                Running => (Active, "Copying"),
                Finished(Confirm(_)) => (Decision, "Review"),
                Finished(Failed(_)) => (Problem, "Failed"),
                Finished(Done) => (crate::activity::Level::Finished, "Done"),
                Finished(Cancelled) => (Quiet, "Cancelled"),
            };
            feed.add(Source::Transfer(job.id), level, status, || {
                let p = &job.progress;
                let spec = &job.spec;
                let progress = (job.state == Running && p.size > 0)
                    .then(|| (p.current as f32 / p.size as f32).min(1.));
                let mut message = match &job.state {
                    Finished(Confirm(_)) => {
                        "The destination already exists. Review the overwrite in Files.".into()
                    }
                    Finished(Failed(e)) => e.clone(),
                    Queued => "Waiting for earlier transfers.".into(),
                    Running if p.size > 0 => {
                        format!("{} of {} · {}", bytes(p.current), bytes(p.size), p.path)
                    }
                    _ => format!(
                        "{} files · {} · {} skipped",
                        p.files,
                        bytes(p.bytes),
                        p.skipped
                    ),
                };
                if self
                    .queue
                    .review()
                    .is_some_and(|pending| pending.id != job.id)
                {
                    message.push_str(" Review the pending overwrite in Files first.");
                }
                let from = spec
                    .from
                    .join(&spec.source_dir, &spec.name)
                    .unwrap_or_default();
                let to = spec
                    .from
                    .other()
                    .join(&spec.destination_dir, &spec.name)
                    .unwrap_or_default();
                Detail {
                    title: spec.name.clone(),
                    subtitle: format!("{} · {}", spec.from.action(), self.name),
                    route: format!("{from}\n→ {to}"),
                    message,
                    progress,
                }
            });
        }
    }

    fn pane(&self, side: Side) -> &Pane {
        match side {
            Side::Local => &self.local,
            Side::Remote => &self.remote,
        }
    }
    fn pane_mut(&mut self, side: Side) -> &mut Pane {
        match side {
            Side::Local => &mut self.local,
            Side::Remote => &mut self.remote,
        }
    }
    fn ready(&self) -> bool {
        matches!(self.status, Status::Ready)
    }
    fn list(&mut self, side: Side, path: String) {
        if self.ready()
            && !path.is_empty()
            && !self.pane(side).loading
            && self.requests.try_send(Request::List(side, path)).is_ok()
        {
            let pane = self.pane_mut(side);
            pane.loading = true;
            pane.error = None;
        }
    }
    fn advance(&mut self) {
        if self.ready()
            && let Some(request) = self.queue.next()
            && self.requests.try_send(request).is_err()
        {
            self.offline("SFTP disconnected.".into());
        }
    }
    fn offline(&mut self, message: String) {
        self.status = Status::Offline(message);
        self.local.loading = false;
        self.remote.loading = false;
        self.queue.disconnected();
    }
    fn handle(&mut self, event: Event) {
        match event {
            Event::Ready(home) => {
                self.status = Status::Ready;
                self.remote.home = home.clone();
                self.list(Side::Local, self.local.home.clone());
                self.list(Side::Remote, home);
            }
            Event::Listed(side, path, result) => {
                let pane = self.pane_mut(side);
                pane.loaded(path, result);
                if std::mem::take(&mut pane.refresh_after_load) {
                    let dir = pane.path.clone();
                    self.list(side, dir);
                }
            }
            Event::Progress(id, p) => self.queue.update(id, p),
            Event::Finished(id, result, p) => {
                if let Some((to, dir)) = self.queue.finish(id, result, p)
                    && self.pane(to).path == dir
                {
                    if self.pane(to).loading {
                        self.pane_mut(to).refresh_after_load = true;
                    } else {
                        self.list(to, dir)
                    }
                }
                self.advance();
            }
            Event::Offline(message) => self.offline(message),
        }
    }
    fn enqueue(&mut self, from: Side) {
        let src = self.pane(from);
        let dst = self.pane(from.other());
        if !self.ready()
            || src.loading
            || dst.loading
            || dst.path.is_empty()
            || src.error.is_some()
            || dst.error.is_some()
        {
            self.notice = Some("Load both folders before copying. Press R to refresh.".into());
            return;
        }
        let Some(entry) = src.entry() else { return };
        if !matches!(entry.info.kind, Kind::File | Kind::Folder) {
            self.notice = Some("Choose a regular file or folder. Links are skipped.".into());
            return;
        }
        self.queue.enqueue(CopySpec {
            from,
            source_dir: src.path.clone(),
            destination_dir: dst.path.clone(),
            name: entry.name.clone(),
            kind: entry.info.kind,
        });
        self.active = from;
        self.in_queue = false;
        self.queue_scroll.scroll_to_item(self.queue.selected);
        self.advance();
    }
    fn action(&mut self, action: Action) {
        use Action::*;
        self.notice = None;
        if let Some(job) = self.queue.review()
            && !matches!(action,Approve(id)|Cancel(id) if id==job.id)
        {
            return;
        }
        match action {
            Focus(side)
            | Select(side, _)
            | Open(side, _)
            | Home(side)
            | Up(side)
            | Refresh(side) => {
                self.active = side;
                self.in_queue = false;
                let pane = self.pane_mut(side);
                if let Select(_, i) | Open(_, i) = action {
                    pane.select(i);
                }
                let path = match action {
                    Open(..) => match pane.entry() {
                        Some(entry) if entry.info.kind == Kind::Folder => {
                            side.join(&pane.path, &entry.name).ok()
                        }
                        _ => None,
                    },
                    Home(_) => Some(pane.home.clone()),
                    Up(_) => Some(side.parent(&pane.path)),
                    Refresh(_) => Some(if pane.path.is_empty() {
                        pane.home.clone()
                    } else {
                        pane.path.clone()
                    }),
                    _ => None,
                };
                if let Some(path) = path {
                    self.list(side, path);
                }
            }
            Copy(side) => self.enqueue(side),
            SelectJob(index) => {
                if !self.queue.jobs.is_empty() {
                    self.in_queue = true;
                    self.queue.selected = index.min(self.queue.jobs.len() - 1);
                    self.queue_scroll.scroll_to_item(self.queue.selected);
                }
            }
            Approve(id) => self.queue.approve(id),
            Cancel(id) => self.queue.cancel(id),
            Retry(id) if self.ready() => {
                self.queue.retry(id);
                self.queue_scroll.scroll_to_item(self.queue.selected);
            }
            Clear => {
                self.queue.clear();
                self.in_queue = false;
            }
            _ => (),
        }
        self.advance();
    }

    fn key(&self, key: &str, secondary: bool) -> Option<Action> {
        use Action::*;
        if let Some(job) = self.queue.review() {
            return match key {
                "enter" if secondary => Some(Approve(job.id)),
                "escape" | "x" => Some(Cancel(job.id)),
                _ => None,
            };
        }
        let side = self.active;
        let index = self.pane(side).selected;
        let job = self.queue.selected();
        match key {
            "escape" => Some(Toggle),
            "w" if secondary => Some(Toggle),
            "r" if secondary && matches!(self.status, Status::Offline(_)) => {
                Some(Review(self.host))
            }
            "tab" if self.in_queue => Some(Focus(side)),
            "tab" => Some(Focus(side.other())),
            "left" | "h" => Some(Focus(Side::Local)),
            "right" | "l" => Some(Focus(Side::Remote)),
            "q" if self.in_queue => Some(Focus(side)),
            "q" => Some(SelectJob(self.queue.selected)),
            "x" => Some(Cancel(job?.id)),
            "up" | "k" if self.in_queue => Some(SelectJob(self.queue.selected.saturating_sub(1))),
            "down" | "j" if self.in_queue => Some(SelectJob(self.queue.selected + 1)),
            "enter" | "r" if self.in_queue && job?.retryable() => Some(Retry(job?.id)),
            _ if self.in_queue => None,
            "up" | "k" => Some(Select(side, index.saturating_sub(1))),
            "down" | "j" => Some(Select(side, index + 1)),
            "backspace" | "-" => Some(Up(side)),
            "home" => Some(Home(side)),
            "r" | "g" => Some(Refresh(side)),
            "c" if !secondary => Some(Copy(side)),
            "enter" => Some(Open(side, index)),
            _ => None,
        }
    }
}

impl Shell {
    pub fn files_key(&mut self, key: &str, secondary: bool, cx: &mut Context<Self>) {
        if let Some(action) = self.files.as_ref().and_then(|b| b.key(key, secondary)) {
            self.file_action(action, cx);
        }
    }

    fn file_plan(&self, host: Id) -> Result<(Launch, Plan), &'static str> {
        let plan = self.client_plan(host, Use::Files)?;
        let launch = self.unattended_launch(host, &plan)?;
        Ok((launch, plan))
    }

    fn start_files(&mut self, host: Id, cx: &mut Context<Self>) -> fs::Result<()> {
        let (launch, plan) = self.file_plan(host)?;
        let local = local_home().ok_or("Cannot locate the local home folder.")?;
        let worker::Worker {
            requests,
            events,
            closed,
        } = worker::start(launch.clone())?;
        let listener = cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update(cx, |s, cx| {
                        if let Some(files) = &mut s.files {
                            files.handle(event);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let queue = match self.files.take() {
            Some(mut previous) if previous.host == host && previous.launch == launch => {
                std::mem::take(&mut previous.queue)
            }
            _ => Queue::default(),
        };
        self.files = Some(Browser {
            host,
            name: plan.connection.name.clone(),
            route: route(&plan),
            launch,
            local: Pane {
                home: local,
                ..Default::default()
            },
            remote: Pane::default(),
            active: Side::Remote,
            in_queue: false,
            queue,
            queue_scroll: ScrollHandle::new(),
            status: Status::Connecting,
            notice: None,
            requests,
            closed,
            _listener: listener,
        });
        self.overlay = Some(Overlay::Files);
        Ok(())
    }

    pub fn file_action(&mut self, action: Action, cx: &mut Context<Self>) {
        use Action::*;
        match action {
            Toggle if self.overlay == Some(Overlay::Files) => self.dispatch(Cmd::Dismiss, cx),
            Toggle if self.files.is_some() => self.dispatch(Cmd::Show(Overlay::Files), cx),
            Toggle => {
                if let Some(id) = self.ws.host() {
                    self.file_action(Review(id), cx)
                } else {
                    self.dispatch(Cmd::Show(Overlay::FileHosts), cx)
                }
            }
            Review(id) if self.ws.catalog.hosts.contains_key(&id) => {
                if let Some(files) = &self.files
                    && files.host == id
                    && !matches!(files.status, Status::Offline(_))
                    && self
                        .file_plan(id)
                        .is_ok_and(|(launch, _)| launch == files.launch)
                {
                    self.dispatch(Cmd::Show(Overlay::Files), cx);
                } else {
                    self.dispatch(Cmd::Show(Overlay::FileReview(id)), cx)
                }
            }
            Connect(id) if self.overlay == Some(Overlay::FileReview(id)) => {
                if self.files.as_ref().is_some_and(|f| f.queue.pending() > 0) {
                    self.dispatch(Cmd::Show(Overlay::Files), cx);
                } else if self.file_plan(id).is_err() {
                    return;
                } else if let Err(message) = self.start_files(id, cx) {
                    self.warning = Some(message);
                    self.overlay = None;
                }
            }
            Disconnect if self.overlay == Some(Overlay::Files) => {
                if let Some(b) = &mut self.files
                    && b.queue.pending() > 0
                {
                    b.notice = Some("Cancel pending transfers before disconnecting.".into());
                } else {
                    self.files = None;
                    self.dispatch(Cmd::Dismiss, cx)
                }
            }
            Choose => self.dispatch(Cmd::Show(Overlay::FileHosts), cx),
            _ if self.overlay == Some(Overlay::Files) => {
                if let Some(browser) = &mut self.files {
                    browser.action(action)
                }
            }
            _ => return,
        }
        cx.notify()
    }
}

fn route(plan: &Plan) -> String {
    let c = &plan.connection;
    let login = if c.user.is_empty() {
        c.addr.clone()
    } else {
        format!("{}@{}", c.user, c.addr)
    };
    if c.jump.is_empty() {
        login
    } else {
        format!("{login} via {}", c.jump)
    }
}

fn local_home() -> Option<String> {
    #[cfg(test)]
    {
        None
    }
    #[cfg(not(test))]
    {
        dirs::home_dir()?.into_os_string().into_string().ok()
    }
}
