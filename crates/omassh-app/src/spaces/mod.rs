//! Spaces arrange existing session IDs. Space edits are committed as one
//! workspace save, including the resulting selection and split geometry.
#[cfg(test)]
mod tests;
mod view;

use crate::{Cmd, Id, Overlay, Shell, workspace};
use gpui::{Context, EntityInputHandler, KeyDownEvent, ScrollHandle, Window};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Browse,
    Move(Id),
    New(Option<Id>),
    Rename(usize),
    Remove(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Create,
    Select(usize),
    Choose(usize),
    Save,
    Remove(usize),
    Cycle(bool),
}

impl Page {
    fn back(self) -> Cmd {
        match self {
            Self::Browse => Cmd::Dismiss,
            Self::New(Some(id)) => Self::Move(id).show(),
            _ => Self::Browse.show(),
        }
    }
    fn picker(self) -> bool {
        matches!(self, Self::Browse | Self::Move(_))
    }
    pub fn show(self) -> Cmd {
        Cmd::Show(Overlay::Spaces(self))
    }
}

impl Shell {
    pub fn prepare_spaces(&mut self, page: Page) {
        self.picker = ScrollHandle::new();
        if page == Page::Browse {
            self.choice = self.ws.spaces.active;
        }
        if let Page::Rename(i) = page
            && let Some(space) = self.ws.spaces.items.get(i)
        {
            self.query = space.name.clone();
            self.query_selected = true;
        }
    }

    fn space_indices(&self, page: Page) -> Vec<usize> {
        let mut hits: Vec<_> = self
            .ws
            .spaces
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, space)| {
                if matches!(page, Page::Move(_)) && i == self.ws.spaces.active {
                    return None;
                }
                let score = workspace::score(&space.name, &self.query)?;
                Some((score, i))
            })
            .collect();
        hits.sort_unstable();
        hits.into_iter().map(|(_, i)| i).collect()
    }

    fn change_space(&mut self, page: Option<Page>, action: Action) -> Result<(), &'static str> {
        // Copy only the layout, never terminal views or the credential catalog.
        // A write failure must leave the open tabs and draft untouched.
        let mut next = self.ws.spaces.clone();
        match (page, action) {
            (None, Action::Cycle(back)) => {
                next.active = workspace::wrap(next.active, next.items.len(), back);
            }
            (Some(Page::Browse), Action::Choose(i)) if i < next.items.len() => next.active = i,
            (Some(Page::Move(focus)), Action::Choose(i)) => next.move_tab(focus, i)?,
            (Some(Page::New(focus)), Action::Save) => {
                let index = next.set_name(None, &self.query)?;
                if let Some(id) = focus {
                    next.move_tab(id, index)?;
                } else {
                    next.active = index;
                }
            }
            (Some(Page::Rename(i)), Action::Save) => {
                next.set_name(Some(i), &self.query)?;
            }
            (Some(Page::Remove(i)), Action::Remove(target)) if i == target => next.remove(i)?,
            _ => return Err("Choose an existing space."),
        }
        let previous = std::mem::replace(&mut self.ws.spaces, next);
        if !self.demo() && !self.checkpoint() {
            self.ws.spaces = previous;
            return Err(self
                .resume_warning
                .unwrap_or("A writable workspace is required to save spaces."));
        }
        Ok(())
    }

    pub fn space_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let page = match self.overlay {
            Some(Overlay::Spaces(page)) => Some(page),
            None | Some(Overlay::Commands) if matches!(action, Action::Cycle(_)) => None,
            _ => return,
        };
        if action == Action::Create {
            let moving = match page {
                Some(Page::Browse) => None,
                Some(Page::Move(id)) => Some(id),
                _ => return,
            };
            let draft = std::mem::take(&mut self.query);
            self.dispatch(Page::New(moving).show(), cx);
            self.query = draft;
            self.query_selected = !self.query.is_empty();
            return;
        }
        if let Action::Select(index) = action {
            if let Some(page) = page
                && let Some(position) = self.space_indices(page).iter().position(|&i| i == index)
            {
                self.choice = position;
                self.picker.scroll_to_item(position);
                cx.notify();
            }
            return;
        }
        if let Err(reason) = self.change_space(page, action) {
            if page.is_none() {
                self.warning = Some(reason.into());
            } else {
                self.connect_error = Some(reason);
            }
            cx.notify();
            return;
        }
        self.dispatch(Cmd::Dismiss, cx);
    }

    pub fn space_key(
        &mut self,
        page: Page,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        let primary = m.secondary(cx);
        if self.marked.is_some() {
            return false;
        }
        let selected = || self.space_indices(page).get(self.choice).copied();
        let command = match key {
            "escape" => page.back(),
            "w" if primary => Cmd::Dismiss,
            _ if self.preferences.keys.lookup(&e.keystroke, false)
                == Some(crate::Shortcut::Spaces) =>
            {
                Cmd::Dismiss
            }
            "n" if primary && page.picker() => Cmd::Space(Action::Create),
            "t" if primary && page == Page::Browse => {
                if let Some(id) = self.ws.active() {
                    Page::Move(id).show()
                } else {
                    return true;
                }
            }
            "e" if primary && page == Page::Browse => {
                if let Some(i) = selected() {
                    Page::Rename(i).show()
                } else {
                    return true;
                }
            }
            "backspace" if primary && m.shift && page == Page::Browse => {
                if let Some(i) = selected()
                    && self.ws.spaces.items.len() > 1
                {
                    Page::Remove(i).show()
                } else {
                    return true;
                }
            }
            "enter" => match page {
                Page::Browse | Page::Move(_) => {
                    if let Some(i) = selected() {
                        Cmd::Space(Action::Choose(i))
                    } else {
                        Cmd::Space(Action::Create)
                    }
                }
                Page::New(_) | Page::Rename(_) => Cmd::Space(Action::Save),
                Page::Remove(i) if primary => Cmd::Space(Action::Remove(i)),
                Page::Remove(_) => return true,
            },
            "up" | "down" if page.picker() => {
                self.choice =
                    workspace::wrap(self.choice, self.space_indices(page).len(), key == "up");
                self.picker.scroll_to_item(self.choice);
                cx.notify();
                return true;
            }
            _ if matches!(page, Page::Remove(_)) => return false,
            "a" if primary => {
                self.query_selected = !self.query.is_empty();
                cx.notify();
                return true;
            }
            "v" if primary => {
                if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                    self.replace_text_in_range(None, &text, window, cx);
                }
                return true;
            }
            "backspace" => {
                if std::mem::take(&mut self.query_selected) || primary {
                    self.query.clear()
                } else if let Some((i, _)) = self.query.grapheme_indices(true).next_back() {
                    self.query.truncate(i);
                }
                self.space_edited(cx);
                window.notify_text_input_changed(&self.focus);
                return true;
            }
            _ => return false,
        };
        if !e.is_held {
            self.dispatch(command, cx);
            if key == "enter" {
                self.guard_enter = true;
            }
        }
        true
    }

    pub fn space_edited(&mut self, cx: &mut Context<Self>) {
        self.connect_error = None;
        self.choice = 0;
        self.picker.scroll_to_item(0);
        cx.notify();
    }
}
