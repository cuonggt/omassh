//! Snippet bodies stay in the catalog and editor. Only a reviewed batch
//! may launch SSH. Neither that batch nor its output is restored on launch.
mod edit;
mod run;
#[cfg(test)]
mod tests;
mod view;

use crate::{
    Cmd, Id, Overlay, Shell, background::Launch, catalog::Snippet, connect::Use, workspace,
};
use edit::Draft;
use gpui::{Context, KeyDownEvent, ScrollHandle, Task, Window};
use run::{Event, State};
use std::{collections::BTreeSet, time::Duration};
pub use view::script_text;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    #[default]
    Library,
    Edit,
    Delete(Id),
    Hosts(Id),
    Review,
    Paste(Id, Id),
    Results,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Back,
    Close,
    Select(usize),
    Edit(Option<Id>),
    Save,
    Delete(Id),
    Remove(Id),
    Targets(Id),
    Toggle(Id),
    All,
    Group,
    Review,
    Run,
    Results,
    Cancel,
    CopyOutput,
    Paste(Id),
    Send,
}

#[derive(PartialEq, Eq)]
struct Target {
    name: String,
    route: String,
    auth: String,
    launch: Launch,
}
struct Review {
    id: Id,
    snippet: Snippet,
    targets: Vec<Target>,
}
struct ResultRow {
    name: String,
    route: String,
    state: State,
    output: Vec<u8>,
    truncated: bool,
    duration: Duration,
}
struct Results {
    name: String,
    rows: Vec<ResultRow>,
    cancelling: bool,
}
struct Active {
    cancel: async_channel::Sender<()>,
    closed: async_channel::Receiver<()>,
    _listener: Task<()>,
}
impl Drop for Active {
    fn drop(&mut self) {
        self.cancel.close();
    }
}

#[derive(Default)]
pub struct Panel {
    pub page: Page,
    pub error: Option<&'static str>,
    pub draft: Option<Draft>,
    selected: BTreeSet<Id>,
    review: Option<Review>,
    results: Option<Results>,
    active: Option<Active>,
    detail: ScrollHandle,
    routes: ScrollHandle,
    previous: Option<Id>,
}

impl Panel {
    pub fn busy(&self) -> bool {
        self.active.is_some()
    }
    pub fn shutdown(&self) -> Option<async_channel::Receiver<()>> {
        let active = self.active.as_ref()?;
        active.cancel.close();
        Some(active.closed.clone())
    }
    pub fn open(&mut self) {
        self.page = if self.busy() {
            Page::Results
        } else {
            Page::Library
        };
        self.draft = None;
        self.review = None;
        self.error = None;
        self.selected.clear();
        self.detail = ScrollHandle::new();
    }
    pub fn searchable(&self) -> bool {
        matches!(self.page, Page::Library | Page::Hosts(_))
    }
    fn scroll_preview(&self, key: &str, shift: bool) -> bool {
        use gpui::px;
        if matches!(self.page, Page::Edit | Page::Hosts(_)) {
            return false;
        }
        let review = self.page == Page::Review;
        let handle = if review && shift {
            &self.routes
        } else {
            &self.detail
        };
        let mut pos = handle.offset();
        let max = handle.max_offset();
        match key {
            "left" => pos.x += px(72.),
            "right" => pos.x -= px(72.),
            "pageup" => pos.y += px(180.),
            "pagedown" => pos.y -= px(180.),
            "up" if review || matches!(self.page, Page::Paste(..) | Page::Delete(_)) => {
                pos.y += px(20.)
            }
            "down" if review || matches!(self.page, Page::Paste(..) | Page::Delete(_)) => {
                pos.y -= px(20.)
            }
            "home" => pos.y = px(0.),
            "end" => pos.y = -max.y,
            _ => return false,
        }
        pos.x = pos.x.clamp(-max.x, px(0.));
        pos.y = pos.y.clamp(-max.y, px(0.));
        handle.set_offset(pos);
        true
    }
    pub fn activity(&self, feed: &mut crate::activity::Feed) {
        use crate::activity::{Detail, Level::*, Source};
        let Some(results) = &self.results else { return };
        for (index, row) in results.rows.iter().enumerate() {
            let (priority, label) = match &row.state {
                State::Queued | State::Running if results.cancelling => (Active, "Cancelling"),
                State::Queued => (Active, "Queued"),
                State::Running => (Active, "Running"),
                State::Exit(0) => (Finished, "Done"),
                State::Exit(_) | State::Failed(_) => (Problem, "Failed"),
                State::Cancelled => (Quiet, "Cancelled"),
            };
            feed.add(Source::Run(index), priority, label, || {
                let mut message = match &row.state {
                    State::Failed(reason) => reason.clone(),
                    State::Exit(0) => format!("Completed in {:.2}s", row.duration.as_secs_f32()),
                    State::Exit(code) => format!(
                        "Exited with status {code} after {:.2}s. Check the output before retrying.",
                        row.duration.as_secs_f32()
                    ),
                    State::Cancelled => {
                        "Stopped locally. The remote command may still be running.".into()
                    }
                    State::Queued => "Waiting for an available connection.".into(),
                    State::Running => "Running in a separate SSH connection.".into(),
                };
                if row.truncated {
                    message.push_str(" Output truncated.")
                }
                Detail {
                    title: row.name.clone(),
                    subtitle: format!("Run · {}", results.name),
                    route: row.route.clone(),
                    message,
                    progress: None,
                }
            });
        }
    }

    pub fn peek_output(&self, index: usize) -> Option<String> {
        let row = self.results.as_ref()?.rows.get(index)?;
        let start = row.output.len().saturating_sub(8192);
        Some(run::display(&row.output[start..]))
    }
    fn event(&mut self, event: Event) {
        let Some(batch) = self.results.as_mut() else {
            return;
        };
        match event {
            Event::Started(i) => batch.rows[i].state = State::Running,
            Event::Output(i, data, truncated) => {
                batch.rows[i].output.extend_from_slice(&data);
                batch.rows[i].truncated |= truncated;
            }
            Event::Ended(i, state, time) => {
                batch.rows[i].state = state;
                batch.rows[i].duration = time;
            }
        }
    }
}

impl Shell {
    fn snip_items(&self) -> Vec<Id> {
        let data = &self.ws.catalog;
        let mut items = match self.snippets.page {
            Page::Library => data
                .snippets
                .iter()
                .filter_map(|(&id, s)| {
                    Some((
                        workspace::score(&s.name, &self.query)?,
                        s.name.to_lowercase(),
                        id,
                    ))
                })
                .collect::<Vec<_>>(),
            Page::Hosts(_) => data
                .hosts
                .iter()
                .filter_map(|(&id, h)| {
                    Some((
                        workspace::matches(data, id, &self.query)?,
                        h.name.to_lowercase(),
                        id,
                    ))
                })
                .collect(),
            Page::Results => {
                return (0..self.snippets.results.as_ref().map_or(0, |r| r.rows.len())).collect();
            }
            _ => return Vec::new(),
        };
        items.sort();
        items.into_iter().map(|(_, _, id)| id).collect()
    }
    fn snippet_page(&mut self, page: Page) {
        if page != Page::Results {
            self.activity.forget_jump();
        }
        self.snippets.page = page;
        self.snippets.error = None;
        self.snippets.detail = ScrollHandle::new();
        self.snippets.routes = ScrollHandle::new();
        self.query.clear();
        self.query_selected = false;
        self.marked = None;
        self.choice = 0;
        self.picker = ScrollHandle::new();
        if page != Page::Edit {
            self.snippets.draft = None
        }
        if page != Page::Review {
            self.snippets.review = None
        }
        if page == Page::Library
            && let Some(id) = self.snippets.previous
        {
            self.choice = self
                .snip_items()
                .iter()
                .position(|&key| key == id)
                .unwrap_or(0);
            self.picker.scroll_to_item(self.choice);
        }
    }

    pub fn snippet_published(&mut self, id: Id, cx: &mut Context<Self>) {
        self.snippets.previous = Some(id);
        self.snippet_page(Page::Library);
        cx.notify();
    }

    fn snippet_review(&self, id: Id) -> Result<Review, &'static str> {
        if self.snippets.selected.is_empty() {
            return Err("Choose at least one host.");
        }
        let mut targets = Vec::new();
        for &host in &self.snippets.selected {
            let plan = self.client_plan(host, Use::Script)?;
            let launch = self.unattended_launch(host, &plan)?;
            let jump_key = plan.jump_key();
            let c = plan.connection;
            let mut route = if c.user.is_empty() {
                c.addr
            } else {
                format!("{}@{}", c.user, c.addr)
            };
            if !c.jump.is_empty() {
                route.push_str(&format!(" via {}", c.jump));
            }
            let mut auth = if plan.saved.is_some() {
                "Saved password · One attempt".into()
            } else {
                plan.auth
            };
            if let Some(key) = jump_key {
                auth.push_str(&format!("  ·  Jump key  ·  {key}"));
            }
            targets.push(Target {
                name: c.name,
                route,
                auth,
                launch,
            });
        }
        targets.sort_by_key(|t| t.name.to_lowercase());
        Ok(Review {
            id,
            snippet: self
                .ws
                .catalog
                .snippets
                .get(&id)
                .ok_or("Select a saved snippet.")?
                .clone(),
            targets,
        })
    }

    fn run_reviewed(&mut self, cx: &mut Context<Self>) -> Result<(), &'static str> {
        if self.snippets.busy() {
            return Err("Wait for the current run to finish.");
        }
        let review = self
            .snippets
            .review
            .as_ref()
            .ok_or("Review the script and hosts first.")?;
        let live = self.snippet_review(review.id)?;
        if review.snippet != live.snippet || review.targets != live.targets {
            return Err("The script or route changed. Go back and review it again.");
        }
        let launches = review.targets.iter().map(|t| t.launch.clone()).collect();
        let run::Handle {
            events,
            cancel,
            closed,
        } = run::start(launches, &review.snippet.script)?;
        let rows = review
            .targets
            .iter()
            .map(|t| ResultRow {
                name: t.name.clone(),
                route: t.route.clone(),
                state: State::Queued,
                output: Vec::new(),
                truncated: false,
                duration: Duration::ZERO,
            })
            .collect();
        self.snippets.results = Some(Results {
            name: review.snippet.name.clone(),
            rows,
            cancelling: false,
        });
        let listener = cx.spawn(async move |this, cx| {
            while let Ok(first) = events.recv().await {
                if this
                    .update(cx, |s, cx| {
                        s.snippets.event(first);
                        for _ in 0..63 {
                            let Ok(e) = events.try_recv() else { break };
                            s.snippets.event(e);
                        }
                        cx.notify()
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |s, cx| {
                if let Some(batch) = s.snippets.results.as_mut() {
                    for row in &mut batch.rows {
                        if row.state.active() {
                            row.state = if batch.cancelling {
                                State::Cancelled
                            } else {
                                State::Failed("Runner stopped unexpectedly.".into())
                            };
                        }
                    }
                }
                s.snippets.active = None;
                cx.notify();
            });
        });
        self.snippets.active = Some(Active {
            cancel,
            closed,
            _listener: listener,
        });
        self.snippet_page(Page::Results);
        Ok(())
    }

    pub fn snippet_action(&mut self, action: Action, cx: &mut Context<Self>) {
        use Action::*;
        if self.overlay != Some(Overlay::Snippets) {
            return;
        }
        let page = self.snippets.page;
        let data = &self.ws.catalog;
        self.snippets.error = None;
        match action {
            Back => match page {
                Page::Library => return self.snippet_action(Close, cx),
                Page::Results if self.snippets.busy() => return self.snippet_action(Close, cx),
                Page::Review => {
                    if let Some(review) = &self.snippets.review {
                        self.snippet_page(Page::Hosts(review.id))
                    }
                }
                _ => self.snippet_page(Page::Library),
            },
            Close => {
                self.snippet_page(Page::Library);
                self.overlay = None;
                self.mark_read();
            }
            Select(index) => {
                self.choice = index.min(self.snip_items().len().saturating_sub(1));
                self.snippets.detail = ScrollHandle::new();
                self.picker.scroll_to_item(self.choice);
            }
            Edit(id) if page == Page::Library => {
                self.snippets.previous = id;
                self.snippets.draft = Some(Draft::new(
                    id,
                    id.and_then(|i| data.snippets.get(&i))
                        .cloned()
                        .unwrap_or_default(),
                ));
                self.snippet_page(Page::Edit);
            }
            Save if page == Page::Edit => {
                let Some(draft) = self.snippets.draft.as_mut() else {
                    return;
                };
                let value = draft.value();
                let mut next = data.clone();
                let id = draft.id.unwrap_or_else(|| next.allocate());
                if let Err(reason) = value.validate() {
                    draft.focus(value.name.trim().is_empty() || value.name.len() > 512);
                    self.snippets.error = Some(reason);
                } else if data.snippets.iter().any(|(&key, other)| {
                    key != id && crate::catalog::same(other.name.trim(), &value.name)
                }) {
                    draft.focus(true);
                    self.snippets.error = Some("A snippet already has that name.");
                } else {
                    next.snippets.insert(id, value);
                    return self.persist(next, id, cx);
                }
            }
            Delete(id) if page == Page::Library && data.snippets.contains_key(&id) => {
                self.snippets.previous = Some(id);
                self.snippet_page(Page::Delete(id));
            }
            Remove(id) if page == Page::Delete(id) => {
                let mut next = data.clone();
                next.remove_snippet(id);
                return self.persist(next, id, cx);
            }
            Paste(id) if page == Page::Library && data.snippets.contains_key(&id) => {
                if let Some(session) = self.ws.active().filter(|i| {
                    self.terminals
                        .get(i)
                        .is_some_and(|v| v.read(cx).state == crate::State::Live)
                }) {
                    self.snippets.previous = Some(id);
                    self.snippet_page(Page::Paste(id, session));
                } else {
                    self.snippets.error = Some("Open a live terminal to paste into.")
                }
            }
            Send if let Page::Paste(id, session) = page => {
                if self.ws.active() != Some(session) {
                    self.snippets.error = Some("The active terminal changed.")
                } else if let Some(view) = self.terminals.get(&session) {
                    let script = data.snippets[&id].script.replace("\r\n", "\n");
                    match view.update(cx, |v, cx| v.paste_snippet(&script, cx)) {
                        Ok(()) => return self.snippet_action(Close, cx),
                        Err(reason) => self.snippets.error = Some(reason),
                    }
                } else {
                    self.snippets.error = Some("The terminal has disconnected.")
                }
            }
            Targets(id) if page == Page::Library && data.snippets.contains_key(&id) => {
                self.snippets.previous = Some(id);
                self.snippets.selected = self.ws.host().into_iter().collect();
                self.snippet_page(Page::Hosts(id));
            }
            Toggle(id) if matches!(page, Page::Hosts(_)) && data.hosts.contains_key(&id) => {
                if !self.snippets.selected.remove(&id) {
                    self.snippets.selected.insert(id);
                }
                if let Some(ix) = self.snip_items().iter().position(|&i| i == id) {
                    self.choice = ix;
                }
            }
            All | Group if matches!(page, Page::Hosts(_)) => {
                let ids = if action == Group {
                    let Some(group) = self.ws.host().and_then(|id| data.hosts[&id].profile.group)
                    else {
                        return;
                    };
                    data.hosts
                        .iter()
                        .filter_map(|(&id, h)| {
                            data.ancestors(h.profile.group)
                                .any(|g| g == group)
                                .then_some(id)
                        })
                        .collect()
                } else {
                    self.snip_items()
                };
                let remove = ids.iter().all(|id| self.snippets.selected.contains(id));
                for id in ids {
                    if remove {
                        self.snippets.selected.remove(&id);
                    } else {
                        self.snippets.selected.insert(id);
                    }
                }
            }
            Review if let Page::Hosts(id) = page => match self.snippet_review(id) {
                Ok(plan) => {
                    self.snippets.review = Some(plan);
                    self.snippet_page(Page::Review);
                }
                Err(reason) => {
                    // A selection may include hidden matches. Reveal the first
                    // invalid route so the user can deselect it with Space.
                    if let Some(&host) = self
                        .snippets
                        .selected
                        .iter()
                        .find(|&&host| self.client_plan(host, Use::Script).is_err())
                    {
                        self.query.clear();
                        self.choice = self
                            .snip_items()
                            .iter()
                            .position(|&i| i == host)
                            .unwrap_or(0);
                        self.picker.scroll_to_item(self.choice);
                    }
                    self.snippets.error = Some(reason);
                }
            },
            Run if page == Page::Review => {
                if let Err(reason) = self.run_reviewed(cx) {
                    self.snippets.error = Some(reason)
                }
            }
            Results if self.snippets.results.is_some() => self.snippet_page(Page::Results),
            Cancel if page == Page::Results => {
                if let Some(active) = &self.snippets.active {
                    active.cancel.close();
                }
                if let Some(batch) = &mut self.snippets.results {
                    batch.cancelling = true;
                }
            }
            CopyOutput if page == Page::Results => {
                if let Some(row) = self
                    .snippets
                    .results
                    .as_ref()
                    .and_then(|r| r.rows.get(self.choice))
                {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(run::display(
                        &row.output,
                    )));
                }
            }
            _ => return,
        }
        cx.notify()
    }

    pub fn snippet_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use Action::*;
        let k = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let primary = m.secondary(cx);
        if self.marked.is_some() {
            return false;
        }
        let page = self.snippets.page;
        if self.snippets.scroll_preview(k, m.shift) {
            cx.notify();
            return true;
        }
        let selected = || self.snip_items().get(self.choice).copied();
        let action = match (page, k) {
            (Page::Results, "escape")
                if self.snippets.busy() && !self.snippets.results.as_ref().unwrap().cancelling =>
            {
                Cancel
            }
            (_, "escape") => Back,
            (_, "w") if primary => Close,
            (Page::Edit, "s") if primary => Save,
            (Page::Edit, _) => return self.snippet_edit_key(e, window, cx),
            (Page::Library, "n") if primary => Edit(None),
            (Page::Library, "e") if primary => match selected() {
                Some(id) => Edit(Some(id)),
                None => return true,
            },
            (Page::Library, "backspace") if primary && m.shift => {
                if let Some(i) = selected() {
                    Delete(i)
                } else {
                    return true;
                }
            }
            (Page::Library, "p") if primary => {
                if let Some(i) = selected() {
                    Paste(i)
                } else {
                    return true;
                }
            }
            (Page::Library, "enter") => {
                if let Some(i) = selected() {
                    Targets(i)
                } else {
                    return true;
                }
            }
            (Page::Library, "r") if primary => Results,
            (Page::Hosts(_), "space") => {
                if let Some(i) = selected() {
                    Toggle(i)
                } else {
                    return true;
                }
            }
            (Page::Hosts(_), "a") if primary => All,
            (Page::Hosts(_), "g") if primary => Group,
            (Page::Hosts(_), "enter") => Review,
            (Page::Delete(i), "enter") if primary => Remove(i),
            (Page::Paste(..), "enter") if primary => Send,
            (Page::Review, "enter") if primary => Run,
            (Page::Results, "c") if primary => CopyOutput,
            (Page::Results, "x") if !primary && !m.alt && !m.control && self.snippets.busy() => {
                Cancel
            }
            (_, "up") => Select(self.choice.saturating_sub(1)),
            (_, "down") => Select(self.choice + 1),
            (_, "backspace") if self.snippets.searchable() => {
                if primary {
                    self.query.clear()
                } else {
                    self.query.pop();
                }
                self.snippet_action(Select(0), cx);
                return true;
            }
            _ => return false,
        };
        if !e.is_held || matches!(action, Select(_)) {
            self.snippet_action(action, cx);
        }
        true
    }
}
