//! A space owns the placement of tabs, never an SSH process. Session IDs
//! stay unique across the whole profile, including detached sessions.
use super::{Id, Layout, Tab, Workspace};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use unicode_segmentation::UnicodeSegmentation;

pub const DEFAULT_NAME: &str = "Default";

#[derive(Clone, Serialize, Deserialize)]
pub struct Space {
    pub name: String,
    pub tabs: Vec<Tab>,
    pub current: usize,
}
impl Space {
    pub fn new(name: String) -> Self {
        Self {
            name,
            tabs: Vec::new(),
            current: 0,
        }
    }

    pub fn current_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.current)
    }

    fn take(&mut self, i: usize) -> Tab {
        let tab = self.tabs.remove(i);
        if i < self.current || self.current == self.tabs.len() {
            self.current = self.current.saturating_sub(1);
        }
        tab
    }

    pub(super) fn push(&mut self, tab: Tab) {
        self.current = self.tabs.len();
        self.tabs.push(tab);
    }

    fn detach(&mut self, i: usize, id: Id) {
        if matches!(self.tabs[i].layout, Layout::Leaf(_)) {
            self.take(i);
            return;
        }
        let tab = &mut self.tabs[i];
        let old = std::mem::replace(&mut tab.layout, Layout::Leaf(id));
        tab.layout = old.remove(id).unwrap();
        if tab.focus == id {
            tab.focus = tab.layout.ids()[0];
        }
        tab.zoom = false;
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Spaces {
    pub items: Vec<Space>,
    pub active: usize,
}
impl Default for Spaces {
    fn default() -> Self {
        Self {
            items: vec![Space::new(DEFAULT_NAME.into())],
            active: 0,
        }
    }
}

fn validate(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err("Enter a space name.");
    }
    if name.trim() != name
        || name.len() > 1024
        || name.graphemes(true).count() > 64
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return Err("Use a single line of up to 64 characters.");
    }
    Ok(())
}

impl Spaces {
    pub fn current(&self) -> &Space {
        &self.items[self.active]
    }
    pub fn current_mut(&mut self) -> &mut Space {
        &mut self.items[self.active]
    }
    pub fn is_default(&self) -> bool {
        self.items.len() == 1 && self.items[0].name == DEFAULT_NAME
    }
    pub fn valid(&self) -> bool {
        let mut names = HashSet::new();
        self.active < self.items.len()
            && self.items.iter().all(|s| {
                s.current < s.tabs.len().max(1)
                    && validate(&s.name).is_ok()
                    && names.insert(s.name.to_lowercase())
            })
    }

    pub fn set_name(&mut self, index: Option<usize>, name: &str) -> Result<usize, &'static str> {
        let name = name.trim();
        validate(name)?;
        if self
            .items
            .iter()
            .enumerate()
            .any(|(i, s)| Some(i) != index && crate::catalog::same(&s.name, name))
        {
            return Err("A space already has that name.");
        }
        if let Some(i) = index {
            self.items
                .get_mut(i)
                .ok_or("Choose an existing space.")?
                .name = name.to_string();
            Ok(i)
        } else {
            let i = self.items.len();
            self.items.push(Space::new(name.into()));
            Ok(i)
        }
    }

    // Capture the focused session when opening the picker. An unrelated
    // session ending in the background can shift indices while it is open.
    pub fn move_tab(&mut self, focus: Id, target: usize) -> Result<(), &'static str> {
        if target >= self.items.len() || target == self.active {
            return Err("Choose another space.");
        }
        let current = self.current_mut();
        let i = current.current;
        if current.tabs.get(i).map(|t| t.focus) != Some(focus) {
            return Err("The active tab changed. Choose it again.");
        }
        let tab = current.take(i);
        self.items[target].push(tab);
        self.active = target;
        Ok(())
    }

    pub fn destination(&self, index: usize) -> Option<usize> {
        if self.items.len() < 2 || index >= self.items.len() {
            return None;
        }
        Some(if index == self.active {
            if index == 0 { 1 } else { index - 1 }
        } else {
            self.active
        })
    }

    pub fn remove(&mut self, index: usize) -> Result<(), &'static str> {
        let target = self.destination(index).ok_or("Keep at least one space.")?;
        let removed = self.items.remove(index);
        let follow = index == self.active && !removed.tabs.is_empty();
        self.active = target - usize::from(index < target);
        let destination = self.current_mut();
        if follow {
            destination.current = destination.tabs.len() + removed.current;
        }
        destination.tabs.extend(removed.tabs);
        Ok(())
    }
}

impl Workspace {
    pub fn space(&self) -> &Space {
        self.spaces.current()
    }
    pub fn space_mut(&mut self) -> &mut Space {
        self.spaces.current_mut()
    }

    pub fn location(&self, id: Id) -> Option<(usize, usize)> {
        self.spaces.items.iter().enumerate().find_map(|(space, s)| {
            s.tabs
                .iter()
                .position(|t| t.layout.contains(id))
                .map(|tab| (space, tab))
        })
    }

    pub fn available_here(&self, id: Id) -> bool {
        self.location(id)
            .is_none_or(|(space, _)| space == self.spaces.active)
    }

    pub fn close_tab(&mut self, i: usize) {
        if i < self.space().tabs.len() {
            self.space_mut().take(i);
        }
    }

    pub fn detach(&mut self, id: Id) {
        if let Some((space, i)) = self.location(id) {
            self.spaces.items[space].detach(i, id);
        }
    }
}
