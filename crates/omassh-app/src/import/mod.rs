//! Adds the machines an SSH config names. Each one keeps that name as its
//! address, so OpenSSH goes on applying what is written under it. Reading the
//! config connects nowhere and runs none of its commands.
#[cfg(test)]
mod tests;
mod view;

use crate::{
    Cmd, Id, Overlay, Shell,
    catalog::{Catalog, Group, Host, Kind, Profile},
    form::valid_address,
    keys, workspace,
};
use gpui::{AppContext, Context, EntityInputHandler, KeyDownEvent, ScrollHandle, Task, Window};
use omassh_core::ssh_config::{self, Alias, Route};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::PathBuf,
};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    #[default]
    Hosts,
    Group,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Alone,
    Group(Id),
    New,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Back,
    Toggle(usize),
    All,
    Next,
    Select(usize),
    Save(Place),
}

/// What the list says beside a name that does not start ticked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Note {
    Added,
    NameUsed,
    Unsupported,
    Git,
    SameAddress(Id),
}

impl Note {
    /// The rest are only a guess, and can still be ticked.
    fn rules_out(self) -> bool {
        matches!(self, Self::Added | Self::NameUsed | Self::Unsupported)
    }
}

struct Found {
    name: String,
    route: String,
    note: Option<Note>,
}

impl Found {
    fn ruled_out(&self) -> bool {
        self.note.is_some_and(Note::rules_out)
    }
}

#[derive(Default)]
pub struct Panel {
    page: Page,
    found: Vec<Found>,
    chosen: BTreeSet<usize>,
    pub error: Option<&'static str>,
    pub reading: Option<Task<()>>,
}

fn route(alias: &Alias) -> String {
    let destination = alias.destination();
    match &alias.route {
        Route::Direct => destination,
        Route::Jump(jump) => format!("{destination} via {jump}"),
        Route::Command => format!("{destination} via a proxy command"),
    }
}

/// Nobody opens a shell there, and most SSH configs name one.
fn git(alias: &Alias) -> bool {
    alias.user == "git"
        || ["github.com", "gitlab.com", "bitbucket.org"]
            .iter()
            .any(|site| {
                alias
                    .host
                    .strip_suffix(site)
                    .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
            })
}

/// Compares each name with the hosts already saved. Once, and not while
/// drawing: some configs name thousands.
fn compare(aliases: Vec<Alias>, data: &Catalog) -> Vec<Found> {
    let saved = || data.hosts.iter();
    let addresses: HashSet<_> = saved().map(|(_, h)| h.addr.as_str()).collect();
    let mut names: HashSet<_> = saved().map(|(_, h)| h.name.to_lowercase()).collect();
    let place = |addr: &str, port: Option<u16>| (addr.to_lowercase(), port.unwrap_or(22));
    let places: HashMap<_, _> = saved()
        .map(|(&id, h)| (place(&h.addr, h.port), id))
        .collect();
    aliases
        .into_iter()
        .map(|alias| {
            let unused = names.insert(alias.name.to_lowercase());
            let note = if addresses.contains(alias.name.as_str()) {
                Some(Note::Added)
            } else if !unused {
                Some(Note::NameUsed)
            } else if !valid_address(&alias.name) {
                Some(Note::Unsupported)
            } else if git(&alias) {
                Some(Note::Git)
            } else {
                places
                    .get(&place(&alias.host, alias.port))
                    .map(|&id| Note::SameAddress(id))
            };
            Found {
                route: route(&alias),
                name: alias.name,
                note,
            }
        })
        .collect()
}

impl Shell {
    fn ssh_config(&self) -> Option<PathBuf> {
        #[cfg(test)]
        if let Some(path) = &self.test_config {
            return Some(path.clone());
        }
        keys::directory().map(|folder| folder.join("config"))
    }

    pub fn read_ssh_config(&mut self, cx: &mut Context<Self>) {
        self.import = Panel::default();
        self.picker = ScrollHandle::new();
        let Some(path) = self.ssh_config() else {
            self.import.error = Some("Cannot find your home folder.");
            return;
        };
        let read = cx
            .background_spawn(async move { ssh_config::read(&path, dirs::home_dir().as_deref()) });
        self.import.reading = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |s, cx| {
                s.import.reading = None;
                match result {
                    Ok(aliases) => {
                        let found = compare(aliases, &s.ws.catalog);
                        s.import.chosen = (0..found.len())
                            .filter(|&i| found[i].note.is_none())
                            .collect();
                        s.import.found = found;
                    }
                    Err(reason) => s.import.error = Some(reason),
                }
                cx.notify();
            });
        }));
    }

    fn import_names(&self) -> Vec<usize> {
        let mut names: Vec<_> = self
            .import
            .found
            .iter()
            .enumerate()
            .filter_map(|(i, found)| {
                let text = format!("{} {}", found.name, found.route);
                Some((workspace::score(&text, &self.query)?, i))
            })
            .collect();
        names.sort_unstable();
        names.into_iter().map(|(_, i)| i).collect()
    }

    fn import_places(&self) -> Vec<Place> {
        let data = &self.ws.catalog;
        let mut groups: Vec<_> = data
            .groups
            .keys()
            .filter_map(|&id| {
                let path = data.path(Some(id));
                Some((
                    workspace::score(&path, &self.query)?,
                    path.to_lowercase(),
                    id,
                ))
            })
            .collect();
        groups.sort();
        let name = self.query.trim();
        let mut places = Vec::new();
        if name.is_empty() {
            places.push(Place::Alone);
        }
        places.extend(groups.into_iter().map(|(_, _, id)| Place::Group(id)));
        if !name.is_empty() && data.named(Kind::Group, name).is_none() {
            places.push(Place::New);
        }
        places
    }

    /// What a group would set for the hosts put in it.
    fn group_settings(&self, place: Place) -> String {
        let Place::Group(id) = place else {
            return String::new();
        };
        let set = self.ws.catalog.resolve(&Profile {
            group: Some(id),
            ..Default::default()
        });
        let key = set.key.text.rsplit(['/', '\\']).next().unwrap_or_default();
        let login = match set.method {
            _ if !key.is_empty() => key,
            Some(method) => method.label(),
            None => "",
        };
        let jump = if set.jump.text.is_empty() {
            String::new()
        } else {
            format!("via {}", set.jump.text)
        };
        let snippet = if set.at_login.text.is_empty() {
            String::new()
        } else {
            format!("runs {}", set.at_login.text)
        };
        [set.user.text.as_str(), login, &jump, &snippet]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("  ·  ")
    }

    /// Why the config cannot be read stays on screen. Anything else goes with
    /// the next step.
    fn clear_import_error(&mut self) {
        if !self.import.found.is_empty() {
            self.import.error = None;
        }
    }

    pub fn import_edited(&mut self, cx: &mut Context<Self>) {
        self.clear_import_error();
        self.choice = 0;
        self.picker.scroll_to_item(0);
        cx.notify();
    }

    fn import_page(&mut self, page: Page) {
        self.import.page = page;
        self.query.clear();
        self.query_selected = false;
        self.choice = 0;
        self.picker = ScrollHandle::new();
    }

    fn imported(&self, place: Place) -> Result<(Catalog, Id), &'static str> {
        let mut next = self.ws.catalog.clone();
        let group = match place {
            Place::Alone => None,
            Place::Group(id) => Some(id),
            Place::New => {
                let id = next.allocate();
                next.groups.insert(
                    id,
                    Group {
                        name: self.query.trim().into(),
                        ..Default::default()
                    },
                );
                Some(id)
            }
        };
        let mut first = None;
        for &index in &self.import.chosen {
            let name = &self.import.found[index].name;
            let id = next.allocate();
            next.put_host(
                id,
                Host {
                    name: name.clone(),
                    addr: name.clone(),
                    profile: Profile {
                        group,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            );
            first.get_or_insert(id);
        }
        // A group can already jump through one of these by name.
        next.check_routes()
            .map_err(|_| "A host cannot jump through itself. Choose another group.")?;
        Ok((next, first.ok_or("Choose at least one host.")?))
    }

    pub fn import_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.overlay != Some(Overlay::Import) {
            return;
        }
        self.clear_import_error();
        match (self.import.page, action) {
            (Page::Hosts, Action::Back) => return self.dispatch(Cmd::Dismiss, cx),
            (Page::Group, Action::Back) => self.import_page(Page::Hosts),
            (Page::Hosts, Action::Toggle(index)) if index < self.import.found.len() => {
                if !self.import.found[index].ruled_out() && !self.import.chosen.remove(&index) {
                    self.import.chosen.insert(index);
                }
                if let Some(row) = self.import_names().iter().position(|&i| i == index) {
                    self.choice = row;
                }
            }
            (Page::Hosts, Action::All) => {
                let names: Vec<_> = self
                    .import_names()
                    .into_iter()
                    .filter(|&i| !self.import.found[i].ruled_out())
                    .collect();
                if names.iter().all(|i| self.import.chosen.contains(i)) {
                    self.import.chosen.retain(|i| !names.contains(i));
                } else {
                    self.import.chosen.extend(names);
                }
            }
            (Page::Hosts, Action::Next) if self.import.found.is_empty() => (),
            (Page::Hosts, Action::Next) if self.import.chosen.is_empty() => {
                let none_left = self.import.found.iter().all(Found::ruled_out);
                self.import.error = Some(if none_left {
                    "There is nothing new here to add."
                } else {
                    "Choose at least one host."
                });
            }
            (Page::Hosts, Action::Next) => self.import_page(Page::Group),
            (Page::Group, Action::Select(row)) => self.choice = row,
            (Page::Group, Action::Save(place)) => match self.imported(place) {
                Ok((next, first)) => return self.persist(next, first, cx),
                Err(reason) => self.import.error = Some(reason),
            },
            _ => return,
        }
        cx.notify();
    }

    pub fn import_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.marked.is_some() {
            return false;
        }
        let key = e.keystroke.key.as_str();
        let primary = e.keystroke.modifiers.secondary(cx);
        let action = match (self.import.page, key) {
            (_, "escape") => Action::Back,
            (_, "w") if primary => {
                self.dispatch(Cmd::Dismiss, cx);
                return true;
            }
            (page, "up" | "down") => {
                let rows = match page {
                    Page::Hosts => self.import_names().len(),
                    Page::Group => self.import_places().len(),
                };
                self.choice = workspace::wrap(self.choice, rows, key == "up");
                self.picker.scroll_to_item(self.choice);
                cx.notify();
                return true;
            }
            (Page::Hosts, "space") => match self.import_names().get(self.choice) {
                Some(&index) => Action::Toggle(index),
                None => return true,
            },
            (Page::Hosts, "a") if primary => Action::All,
            (Page::Hosts, "enter") => Action::Next,
            (Page::Group, "enter") => match self.import_places().get(self.choice) {
                Some(&place) => Action::Save(place),
                None => return true,
            },
            (Page::Group, "a") if primary => {
                self.query_selected = !self.query.is_empty();
                cx.notify();
                return true;
            }
            (_, "v") if primary => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.replace_text_in_range(None, &text, window, cx);
                }
                return true;
            }
            (_, "backspace") => {
                if std::mem::take(&mut self.query_selected) || primary {
                    self.query.clear();
                } else if let Some((i, _)) = self.query.grapheme_indices(true).next_back() {
                    self.query.truncate(i);
                }
                self.edited(cx);
                window.notify_text_input_changed(&self.focus);
                return true;
            }
            _ => return false,
        };
        if !e.is_held {
            self.import_action(action, cx);
            self.guard_enter = key == "enter";
        }
        true
    }
}
