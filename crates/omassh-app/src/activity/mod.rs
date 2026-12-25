//! Activity projects the live owners of work. Nothing is added to a log,
//! and no action here can connect, retry, approve, stop or run anything.
#[cfg(test)]
mod tests;
mod view;

use crate::{
    Cmd, Id, Overlay, Shell, State, snippets,
    workspace::{self, Layout},
};
use gpui::{App, Context, KeyDownEvent, ScrollHandle, px};
use omassh_terminal::holder::TunnelState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Tunnel(Id),
    Transfer(usize),
    Files,
    Run(usize),
    Session(Id),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Attention,
    Tunnels,
    Transfers,
    Runs,
    Sessions,
}
impl Filter {
    const ALL: [Self; 6] = [
        Self::All,
        Self::Attention,
        Self::Tunnels,
        Self::Transfers,
        Self::Runs,
        Self::Sessions,
    ];
    fn accepts(self, entry: &Entry) -> bool {
        match self {
            Self::All => true,
            Self::Attention => entry.level.attention(),
            Self::Tunnels => matches!(entry.source, Source::Tunnel(_)),
            Self::Transfers => matches!(entry.source, Source::Transfer(_) | Source::Files),
            Self::Runs => matches!(entry.source, Source::Run(_)),
            Self::Sessions => matches!(entry.source, Source::Session(_)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Decision,
    Problem,
    Active,
    Unread,
    Detached,
    Finished,
    Quiet,
}
impl Level {
    fn attention(self) -> bool {
        matches!(self, Self::Decision | Self::Problem)
    }
}

pub struct Detail {
    pub title: String,
    pub subtitle: String,
    pub route: String,
    pub message: String,
    pub progress: Option<f32>,
}
struct Entry {
    source: Source,
    level: Level,
    status: &'static str,
    detail: Detail,
}

// The status bar counts problems even while the panel is closed. In that
// case skip building paths and labels, and never read terminal contents.
#[derive(Default)]
pub struct Feed {
    attention: usize,
    entries: Option<Vec<Entry>>,
}
impl Feed {
    pub fn add(
        &mut self,
        source: Source,
        level: Level,
        status: &'static str,
        detail: impl FnOnce() -> Detail,
    ) {
        self.attention += usize::from(level.attention());
        if let Some(rows) = &mut self.entries {
            rows.push(Entry {
                source,
                level,
                status,
                detail: detail(),
            })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Toggle,
    Close,
    Filter(Filter),
    Peek(Source),
    Open(Source),
}

#[derive(Default)]
pub struct Panel {
    filter: Filter,
    selected: Option<Source>,
    index: usize,
    revealed: bool,
    detail: ScrollHandle,
    from_files: bool,
    jump: Option<Jump>,
}
#[derive(Clone, Copy)]
struct Jump {
    source: Source,
    origin: Option<Id>,
    origin_space: usize,
    detached: bool,
    from_files: bool,
}

impl Panel {
    pub fn open(&mut self, previous: Option<Overlay>) {
        *self = Self {
            from_files: previous == Some(Overlay::Files),
            ..Self::default()
        };
    }
    pub fn reset_selection(&mut self) {
        self.selected = None;
        self.index = 0;
        self.revealed = false;
        self.detail = ScrollHandle::new();
    }
    pub fn forget_jump(&mut self) {
        self.jump = None;
    }
    pub fn peeking(&self, id: Id) -> bool {
        self.revealed && self.selected == Some(Source::Session(id))
    }
    pub fn returning(&self, overlay: Option<Overlay>, active: Option<Id>) -> bool {
        let Some(j) = self.jump else { return false };
        match j.source {
            Source::Session(id) => overlay.is_none() && active == Some(id),
            Source::Files | Source::Transfer(_) => overlay == Some(Overlay::Files),
            Source::Run(_) => overlay == Some(Overlay::Snippets),
            Source::Tunnel(_) => overlay == Some(Overlay::Tunnels),
        }
    }
    fn select(&mut self, rows: &[Entry], i: usize, scroll: &ScrollHandle) {
        let source = rows.get(i).map(|e| e.source);
        if self.selected != source {
            self.revealed = false;
            self.detail = ScrollHandle::new();
        }
        if self.index != i || self.selected != source {
            self.index = i;
            self.selected = source;
            scroll.scroll_to_item(i);
        }
    }
}

impl Shell {
    fn activity_feed(&self, details: bool, cx: &App) -> Feed {
        use Level::*;
        let mut feed = Feed {
            entries: details.then(Vec::new),
            ..Feed::default()
        };
        if let Some(files) = &self.files {
            files.activity(&mut feed);
        }
        if let Some(file) = &self.resume {
            for (&id, held) in &file.tunnels {
                let Some(rule) = self.ws.catalog.tunnels.get(&id) else {
                    continue;
                };
                let (priority, status, message) = match self.tunnel_state(id) {
                    TunnelState::Stopped => continue,
                    TunnelState::Failed(f) => (Problem, "Failed", f.reason()),
                    TunnelState::Unavailable => (
                        Problem,
                        "Unavailable",
                        "Refresh the tunnel list to check the connection.",
                    ),
                    TunnelState::Starting => {
                        (Active, "Starting", "Waiting for SSH to confirm forwarding.")
                    }
                    TunnelState::Running if self.tunnel_changed(id) => (
                        Problem,
                        "Changed",
                        "The running route differs from the saved settings. Review it before restarting.",
                    ),
                    TunnelState::Running => {
                        (Quiet, "Running", "SSH has confirmed the forwarding rule.")
                    }
                };
                feed.add(Source::Tunnel(id), priority, status, || Detail {
                    title: self
                        .ws
                        .catalog
                        .hosts
                        .get(&held.host)
                        .map_or_else(|| "SSH tunnel".into(), |h| h.name.clone()),
                    subtitle: format!("{} tunnel", rule.kind.label()),
                    route: held.route.clone(),
                    message: message.to_owned(),
                    progress: None,
                });
            }
        }
        self.snippets.activity(&mut feed);
        for (&id, session) in self.ws.sessions.iter().rev() {
            if self.ending.contains(&id) {
                continue;
            }
            let state = self.session_state(id, cx);
            // Layout traversal is only needed for the open panel. Counting
            // errors in the footer must not walk every tab for each live PTY.
            if !details
                && matches!(
                    state,
                    None | Some(State::Live | State::Attaching | State::Ended(Some(0)))
                )
            {
                continue;
            }
            let location = self.ws.location(id);
            let (priority, label, message) = match state {
                Some(State::Unavailable) => (
                    Problem,
                    "Unavailable",
                    "Open the session to retry attachment.",
                ),
                Some(State::Outdated) => (Problem, "Other version", "Open the session to end it."),
                Some(State::Lost | State::Ended(Some(255))) => (
                    Problem,
                    "Disconnected",
                    "Open the session to review reconnecting.",
                ),
                Some(State::Ended(Some(0))) => (Finished, "Ended", "The shell exited normally."),
                Some(State::Ended(_)) => (
                    Problem,
                    "Ended",
                    "The shell exited unexpectedly. Check its last output before reconnecting.",
                ),
                Some(State::Attaching) => {
                    (Active, "Attaching", "Waiting for the existing session.")
                }
                _ if location.is_none() => (
                    Detached,
                    "Detached",
                    "Opening this session brings it back in a tab.",
                ),
                _ if session.unread && self.ws.active() != Some(id) => {
                    (Unread, "Unread", "This session has new output.")
                }
                _ => continue,
            };
            feed.add(Source::Session(id), priority, label, || {
                let h = &session.connection;
                let mut subtitle = format!("Session #{id}");
                if let Some((space, i)) = location {
                    if self.ws.spaces.items.len() > 1 {
                        subtitle.push_str(&format!(" · {}", self.ws.spaces.items[space].name));
                    }
                    subtitle.push_str(&format!(" · Tab {}", i + 1));
                } else if priority != Detached {
                    subtitle.push_str(" · Detached");
                }
                if session.unread && priority != Unread {
                    subtitle.push_str(" · Unread");
                }
                let mut route = if h.user.is_empty() {
                    h.addr.clone()
                } else {
                    format!("{}@{}", h.user, h.addr)
                };
                if !h.jump.is_empty() {
                    route.push_str(&format!(" via {}", h.jump))
                }
                Detail {
                    title: session.title().into(),
                    subtitle,
                    route,
                    message: message.into(),
                    progress: None,
                }
            });
        }
        feed
    }

    fn activity_rows(&self, cx: &App) -> (usize, Vec<Entry>) {
        let feed = self.activity_feed(true, cx);
        let mut rows = feed.entries.unwrap();
        rows.retain(|row| {
            if !self.activity.filter.accepts(row) {
                return false;
            }
            if self.query.is_empty() {
                return true;
            }
            let d = &row.detail;
            workspace::score(
                &format!("{} {} {} {}", d.title, d.subtitle, d.route, row.status),
                &self.query,
            )
            .is_some()
        });
        rows.sort_by_key(|r| r.level);
        (feed.attention, rows)
    }

    pub fn activity_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if action == Action::Toggle && self.overlay != Some(Overlay::Activity) {
            if self.activity.returning(self.overlay, self.ws.active()) {
                return self.return_from_activity(cx);
            }
            return self.dispatch(Cmd::Show(Overlay::Activity), cx);
        }
        if self.overlay != Some(Overlay::Activity) {
            return;
        }
        match action {
            Action::Close | Action::Toggle => {
                let files = self.activity.from_files && self.files.is_some();
                self.activity = Panel::default();
                self.overlay = None;
                self.dispatch(
                    if files {
                        Cmd::Show(Overlay::Files)
                    } else {
                        Cmd::Dismiss
                    },
                    cx,
                );
            }
            Action::Filter(filter) => {
                self.activity.filter = filter;
                self.activity.reset_selection();
                self.picker.scroll_to_item(0);
            }
            Action::Peek(source) | Action::Open(source) => {
                // A worker may finish between drawing a row and dispatching
                // the click. Resolve by identity, never by current list index.
                let (_, rows) = self.activity_rows(cx);
                let Some(i) = rows.iter().position(|r| r.source == source) else {
                    cx.notify();
                    return;
                };
                if matches!(action, Action::Open(_)) {
                    return self.open_activity_source(source, cx);
                }
                self.activity.select(&rows, i, &self.picker);
                self.activity.revealed = true;
            }
        }
        cx.notify();
    }

    fn open_activity_source(&mut self, source: Source, cx: &mut Context<Self>) {
        let jump = Jump {
            source,
            origin: self.ws.active(),
            origin_space: self.ws.spaces.active,
            detached: matches!(source,Source::Session(id) if self.ws.location(id).is_none()),
            from_files: self.activity.from_files,
        };
        self.activity = Panel::default();
        match source {
            Source::Tunnel(id) => {
                self.dispatch(Cmd::Show(Overlay::Tunnels), cx);
                self.dispatch(Cmd::SelectTunnel(id), cx);
            }
            Source::Files | Source::Transfer(_) => {
                self.dispatch(Cmd::Show(Overlay::Files), cx);
                if let Source::Transfer(id) = source
                    && let Some(browser) = self.files.as_mut()
                {
                    browser.focus_activity_job(id);
                }
                if jump.from_files {
                    return;
                }
            }
            Source::Run(i) => {
                self.dispatch(Cmd::Show(Overlay::Snippets), cx);
                self.snippet_action(snippets::Action::Results, cx);
                self.snippet_action(snippets::Action::Select(i), cx);
            }
            Source::Session(id) => self.dispatch(Cmd::Focus(id), cx),
        }
        self.activity.jump = Some(jump);
        cx.notify();
    }

    fn return_from_activity(&mut self, cx: &mut Context<Self>) {
        let Some(jump) = self.activity.jump.take() else {
            return;
        };
        if let Source::Session(id) = jump.source {
            // Only undo the tab created by our jump. Never collapse a split
            // the user made, resurrect a closed pane or end a remote shell.
            if jump.detached
                && let Some((space, i)) = self.ws.location(id)
                && matches!(self.ws.spaces.items[space].tabs[i].layout, Layout::Leaf(_))
            {
                self.ws.detach(id);
            }
            if jump.origin_space < self.ws.spaces.items.len() {
                self.ws.spaces.active = jump.origin_space;
            }
            if let Some(origin) = jump.origin
                && self.ws.location(origin).is_some()
            {
                self.ws.focus(origin);
            }
            self.checkpoint();
        }
        if self.overlay == Some(Overlay::Snippets) {
            self.snippet_action(snippets::Action::Close, cx);
        }
        self.dispatch(
            if jump.from_files && self.files.is_some() {
                Cmd::Show(Overlay::Files)
            } else {
                Cmd::Dismiss
            },
            cx,
        );
    }

    pub fn activity_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        if self.marked.is_some() {
            return false;
        }
        match key {
            "escape" => self.activity_action(Action::Close, cx),
            "w" if m.secondary(cx) => self.activity_action(Action::Close, cx),
            "tab" => {
                let i = Filter::ALL
                    .iter()
                    .position(|&f| f == self.activity.filter)
                    .unwrap();
                let next = workspace::wrap(i, Filter::ALL.len(), m.shift);
                self.activity_action(Action::Filter(Filter::ALL[next]), cx);
            }
            "up" | "down" => {
                let (_, rows) = self.activity_rows(cx);
                let i = rows
                    .iter()
                    .position(|r| Some(r.source) == self.activity.selected)
                    .unwrap_or_default();
                self.activity.select(
                    &rows,
                    workspace::wrap(i, rows.len(), key == "up"),
                    &self.picker,
                );
            }
            "enter" if !e.is_held => {
                if let Some(source) = self.activity.selected {
                    self.activity_action(Action::Open(source), cx);
                    self.guard_enter = true;
                }
            }
            "space" if !e.is_held => {
                self.activity.revealed = !self.activity.revealed;
                self.activity.detail = ScrollHandle::new();
            }
            "pageup" | "pagedown" | "left" | "right" | "home" | "end" => {
                let scroll = &self.activity.detail;
                let mut pos = scroll.offset();
                let max = scroll.max_offset();
                match key {
                    "left" => pos.x += px(72.),
                    "right" => pos.x -= px(72.),
                    "pageup" => pos.y += px(154.),
                    "pagedown" => pos.y -= px(154.),
                    "home" => pos.y = px(0.),
                    _ => pos.y = -max.y,
                }
                pos.x = pos.x.clamp(-max.x, px(0.));
                pos.y = pos.y.clamp(-max.y, px(0.));
                scroll.set_offset(pos);
            }
            "backspace" => {
                if std::mem::take(&mut self.query_selected) || m.secondary(cx) {
                    self.query.clear()
                } else {
                    use unicode_segmentation::UnicodeSegmentation;
                    if let Some((i, _)) = self.query.grapheme_indices(true).next_back() {
                        self.query.truncate(i);
                    }
                }
                self.activity.reset_selection();
            }
            "a" if m.secondary(cx) => {
                self.query_selected = !self.query.is_empty();
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}
