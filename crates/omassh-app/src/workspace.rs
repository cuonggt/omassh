//! A tab arranges session IDs. Removing a pane must never destroy a session.
//! There is no window, socket or process in this model.
use crate::{
    catalog::{Catalog, Kind},
    mock::{self, Session},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

mod spaces;
pub use spaces::{Space, Spaces};

pub type Id = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Axis {
    Right,
    Down,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Layout {
    Leaf(Id),
    Pair {
        key: Id,
        axis: Axis,
        ratio: f32,
        first: Box<Layout>,
        second: Box<Layout>,
    },
}

impl Layout {
    fn contains(&self, id: Id) -> bool {
        match self {
            Self::Leaf(i) => *i == id,
            Self::Pair { first, second, .. } => first.contains(id) || second.contains(id),
        }
    }
    pub fn ids(&self) -> Vec<Id> {
        match self {
            Self::Leaf(id) => vec![*id],
            Self::Pair { first, second, .. } => {
                let mut ids = first.ids();
                ids.extend(second.ids());
                ids
            }
        }
    }

    // A narrow window should still leave room to identify and close each pane.
    pub fn minimum(&self, along: Axis) -> f32 {
        match self {
            Self::Leaf(_) => {
                if along == Axis::Right {
                    172.
                } else {
                    105.
                }
            }
            Self::Pair {
                axis,
                first,
                second,
                ..
            } => {
                let (a, b) = (first.minimum(along), second.minimum(along));
                if *axis == along { a + b + 6. } else { a.max(b) }
            }
        }
    }

    fn split(&mut self, id: Id, next: Id, axis: Axis) -> bool {
        match self {
            Self::Leaf(old) if *old == id => {
                *self = Self::Pair {
                    key: next,
                    axis,
                    ratio: 0.5,
                    first: Box::new(Self::Leaf(id)),
                    second: Box::new(Self::Leaf(next)),
                };
                true
            }
            Self::Leaf(_) => false,
            Self::Pair { first, second, .. } => {
                first.split(id, next, axis) || second.split(id, next, axis)
            }
        }
    }

    pub fn resize(&mut self, id: Id, fraction: f32) {
        if let Self::Pair {
            key,
            ratio,
            first,
            second,
            ..
        } = self
        {
            if *key == id {
                *ratio = fraction.clamp(0.2, 0.8);
            } else {
                first.resize(id, fraction);
                second.resize(id, fraction);
            }
        }
    }

    fn remove(self, id: Id) -> Option<Self> {
        match self {
            Self::Leaf(old) => (old != id).then_some(self),
            Self::Pair {
                key,
                axis,
                ratio,
                first,
                second,
            } => match (first.remove(id), second.remove(id)) {
                (Some(a), Some(b)) => Some(Self::Pair {
                    key,
                    axis,
                    ratio,
                    first: Box::new(a),
                    second: Box::new(b),
                }),
                (a, b) => a.or(b),
            },
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Tab {
    pub layout: Layout,
    pub focus: Id,
    pub zoom: bool,
}

#[derive(Default)]
pub struct Workspace {
    pub spaces: Spaces,
    pub sessions: BTreeMap<Id, Session>,
    pub collapsed: HashSet<Id>,
    pub catalog: Catalog,
    pub(crate) serial: Id,
}

impl Workspace {
    pub fn example() -> Self {
        let mut ws = Self {
            catalog: mock::sample(),
            ..Self::default()
        };
        ws.collapsed
            .extend([mock::EUROPE, mock::STAGING, mock::PERSONAL]);
        for index in [0, 1, 2] {
            ws.open(index);
        }
        ws.switch(0);
        ws
    }
    pub fn tree(&self) -> Vec<(Kind, Id, usize)> {
        let mut rows = vec![];
        let mut pending = vec![(None, 0)];
        while let Some((parent, depth)) = pending.pop() {
            if let Some(id) = parent {
                rows.push((Kind::Group, id, depth - 1));
                if self.collapsed.contains(&id) {
                    continue;
                }
            }
            for (&id, h) in &self.catalog.hosts {
                if h.profile.group == parent {
                    rows.push((Kind::Host, id, depth));
                }
            }
            for (&id, g) in self.catalog.groups.iter().rev() {
                if g.profile.group == parent {
                    pending.push((Some(id), depth + 1));
                }
            }
        }
        rows
    }

    pub fn active(&self) -> Option<Id> {
        self.space().tabs.get(self.space().current).map(|t| t.focus)
    }
    pub fn host(&self) -> Option<usize> {
        self.active().and_then(|id| self.sessions[&id].host)
    }
    /// A pane showing a shell on this computer rather than a saved host.
    pub fn is_local(&self, id: Id) -> bool {
        self.sessions.get(&id).is_some_and(|s| s.host.is_none())
    }
    pub fn switch(&mut self, i: usize) {
        if i < self.space().tabs.len() {
            self.space_mut().current = i;
        }
    }
    pub fn cycle_tab(&mut self, backwards: bool) {
        let s = self.space_mut();
        s.current = wrap(s.current, s.tabs.len(), backwards);
    }
    pub fn is_split(&self) -> bool {
        let space = self.space();
        let tab = space.tabs.get(space.current);
        tab.is_some_and(|t| matches!(t.layout, Layout::Pair { .. }))
    }
    pub fn cycle_pane(&mut self, backwards: bool) {
        if let Some(t) = self.space_mut().current_mut() {
            let ids = t.layout.ids();
            let i = ids.iter().position(|id| *id == t.focus).unwrap();
            t.focus = ids[wrap(i, ids.len(), backwards)];
        }
    }
    fn allocate(&mut self, host: usize) -> Id {
        self.serial += 1;
        self.sessions
            .insert(self.serial, Session::new(host, self.catalog.connect(host)));
        self.serial
    }
    pub fn open_ssh(
        &mut self,
        host: Id,
        connection: crate::catalog::Connection,
        axis: Option<Axis>,
    ) -> Id {
        self.place(Session::empty(Some(host), connection), axis)
    }

    /// A shell on this computer. It has no host, so nothing here can look one
    /// up for it: the pane is placed by the same rules as any other.
    pub fn open_local(&mut self, connection: crate::catalog::Connection, axis: Option<Axis>) -> Id {
        self.place(Session::empty(None, connection), axis)
    }

    fn place(&mut self, session: Session, axis: Option<Axis>) -> Id {
        self.serial += 1;
        let id = self.serial;
        self.sessions.insert(id, session);
        if let Some(axis) = axis
            && !self.space().tabs.is_empty()
        {
            self.place_split(id, axis);
        } else {
            self.focus(id);
        }
        id
    }

    pub fn open(&mut self, host: usize) {
        let id = self.allocate(host);
        self.focus(id)
    }
    pub fn visit(&mut self, host: usize) {
        if self.host() == Some(host) {
            return;
        }
        if let Some((&id, _)) = self
            .sessions
            .iter()
            .rev()
            .find(|(id, s)| s.host == Some(host) && self.available_here(**id))
        {
            self.focus(id)
        } else {
            self.open(host)
        }
    }
    pub fn focus(&mut self, id: Id) {
        if !self.sessions.contains_key(&id) {
            return;
        }
        if let Some((space, i)) = self.location(id) {
            self.spaces.active = space;
            self.space_mut().current = i;
            self.space_mut().tabs[i].focus = id;
        } else {
            self.space_mut().push(Tab {
                layout: Layout::Leaf(id),
                focus: id,
                zoom: false,
            });
        }
    }
    pub fn split(&mut self, axis: Axis) {
        if let Some(host) = self.host() {
            self.split_host(host, axis);
        } else if let Some(id) = self.active().filter(|id| self.is_local(*id)) {
            // place() falls back to a tab of its own when there is none to split.
            let connection = self.sessions[&id].connection.clone();
            self.open_local(connection, Some(axis));
        }
    }

    pub fn split_host(&mut self, host: usize, axis: Axis) {
        if self.space().tabs.is_empty() {
            self.open(host);
            return;
        }
        let next = self.allocate(host);
        self.place_split(next, axis);
    }
    fn place_split(&mut self, next: Id, axis: Axis) {
        let tab = self.space_mut().current_mut().unwrap();
        assert!(tab.layout.split(tab.focus, next, axis));
        tab.focus = next;
        tab.zoom = false;
    }
    pub fn zoom(&mut self) {
        if let Some(t) = self.space_mut().current_mut()
            && matches!(t.layout, Layout::Pair { .. })
        {
            t.zoom = !t.zoom;
        }
    }
    pub fn end(&mut self, id: Id) {
        self.detach(id);
        self.sessions.remove(&id);
    }
}

pub fn wrap(i: usize, len: usize, back: bool) -> usize {
    if len == 0 {
        return 0;
    }
    (i + if back { len - 1 } else { 1 }) % len
}

pub fn score(text: &str, query: &str) -> Option<usize> {
    let text = text.to_lowercase();
    let mut total = 0;
    for word in query.to_lowercase().split_whitespace() {
        let mut chars = text.chars().enumerate();
        let mut last = None;
        for c in word.chars() {
            let (pos, _) = chars.find(|(_, ch)| *ch == c)?;
            total += match last {
                None => pos,
                Some(prev) => (pos - prev - 1) * 3,
            };
            last = Some(pos);
        }
    }
    Some(total)
}

pub fn matches(data: &Catalog, id: Id, query: &str) -> Option<usize> {
    let host = &data.hosts[&id];
    let resolved = data.resolve(&host.profile);
    score(
        &format!(
            "{} {} {} {} {}",
            host.name,
            host.addr,
            host.tags.join(" "),
            data.path(host.profile.group),
            resolved.user.text
        ),
        query,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detaching_one_leaf_keeps_its_siblings_and_its_history() {
        let mut w = Workspace::example();
        w.split(Axis::Right);
        w.split(Axis::Down);
        let id = w.active().unwrap();
        w.sessions.get_mut(&id).unwrap().input = "unsent".into();
        w.detach(id);
        assert_eq!(w.space().tabs[0].layout.ids(), [1, 4]);
        assert_eq!(w.location(id), None);
        w.focus(id);
        assert_eq!(w.sessions[&id].input, "unsent");
        assert_eq!(w.space().tabs.len(), 4);
        w.end(id);
        assert!(!w.sessions.contains_key(&id));
    }
    #[test]
    fn closing_an_earlier_tab_preserves_focus_and_empty_workspaces_can_reopen() {
        let mut w = Workspace::example();
        w.switch(2);
        w.close_tab(0);
        assert_eq!(w.active(), Some(3));
        w.close_tab(1);
        w.close_tab(0);
        w.cycle_tab(true);
        w.split(Axis::Down);
        assert_eq!(w.active(), None);
        w.visit(1);
        assert_eq!(w.active(), Some(2));
        assert_eq!(w.sessions.len(), 3);
    }
    #[test]
    fn new_sessions_to_the_same_host_have_independent_panes() {
        let mut w = Workspace::example();
        w.split(Axis::Right);
        w.zoom();
        w.cycle_pane(false);
        assert_eq!(w.active(), Some(1));
        w.end(1);
        assert_eq!(w.active(), Some(4));
        assert!(!w.space().tabs[0].zoom);
        w.open(0);
        assert_eq!(w.active(), Some(5));
        w.visit(0);
        assert_eq!(w.space().tabs.len(), 4);
    }
    #[test]
    fn fuzzy_search_covers_names_routes_and_tags() {
        let data = mock::sample();
        for q in ["wb1", "Web", "10.0", "api prod", "deploy"] {
            assert!(matches(&data, 0, q).is_some(), "{q}")
        }
        assert!(matches(&data, 0, "xyzzy").is_none());
        assert!(score("web-01", "web") < score("worker-web", "web"));
    }
}
