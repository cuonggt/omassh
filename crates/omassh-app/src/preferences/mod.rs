//! File-backed appearance and shortcuts. Only committed theme names go into
//! settings.json, so quitting during a preview keeps the saved appearance.
mod files;
mod palette;
mod shortcuts;
#[cfg(test)]
mod tests;
mod view;

use crate::{Cmd, Overlay, Shell, workspace};
use files::{Paths, Snapshot};
pub(crate) use files::{replace, write_file};
use gpui::{Context, EntityInputHandler, KeyDownEvent, Keystroke, ScrollHandle, Window};
pub use palette::Palette;
use shortcuts::Keymap;
pub use shortcuts::Shortcut;
use std::{path::PathBuf, time::Duration};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    #[default]
    Look,
    Keys,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Page(Page),
    Apply(usize),
    Record(Shortcut),
    Restore(Shortcut),
    Cancel,
    Duplicate,
    Reveal,
    Done,
}

#[derive(Default)]
pub struct Preferences {
    paths: Option<Paths>,
    snapshot: Snapshot,
    revision: u64,
    themes: Vec<(String, Palette)>,
    pub keys: Keymap,
    settings_error: Option<String>,
    key_error: Option<String>,
    theme_error: Option<String>,
    preview: Option<String>,
    pub page: Page,
    pub recording: Option<Shortcut>,
    error: Option<String>,
}

impl Preferences {
    pub fn warning(&self) -> Option<&str> {
        self.settings_error
            .as_deref()
            .or(self.key_error.as_deref())
            .or(self.theme_error.as_deref())
    }
    fn reload(&mut self, data: Snapshot, active: &str) {
        self.key_error = match data.keys() {
            Ok(keys) => {
                self.keys = keys;
                None
            }
            Err(msg) => Some(msg),
        };
        (self.themes, self.theme_error) = data.themes(active, &self.themes);
        self.snapshot = data;
        self.revision += 1;
    }
    fn write_keys(&mut self, next: Keymap) -> Result<(), String> {
        if self.key_error.is_some() {
            return Err("Fix keys.json before saving changes.".into());
        }
        if let Some(paths) = &self.paths {
            self.snapshot.save_keys(paths, &next)?;
            self.revision += 1;
        } else if !cfg!(test) {
            return Err("No writable desktop profile.".into());
        }
        self.keys = next;
        Ok(())
    }
}

impl Shell {
    pub fn load_preferences(&mut self, cx: &mut Context<Self>) {
        let paths = self
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| Paths::new(p.to_owned()));
        let data = paths.as_ref().map(Snapshot::load).unwrap_or_default();
        self.install_config(data, cx);
        let Some(paths) = paths else { return };
        self.preferences.paths = Some(paths.clone());
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(1250))
                    .await;
                let Ok(revision) = this.read_with(cx, |s, _| s.preferences.revision) else {
                    break;
                };
                let source = paths.clone();
                let data = cx
                    .background_executor()
                    .spawn(async move { Snapshot::load(&source) })
                    .await;
                if this
                    .update(cx, |s, cx| {
                        // A save during the read wins over the older snapshot.
                        if revision == s.preferences.revision && data != s.preferences.snapshot {
                            s.install_config(data, cx);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn install_config(&mut self, data: Snapshot, cx: &mut Context<Self>) {
        let before = self.prefs.terminal_theme();
        let (font, option) = (self.prefs.font, self.prefs.option_as_alt);
        if data.settings_changed(&self.preferences.snapshot) {
            self.preferences.settings_error = match data.settings() {
                Ok(mut next) => {
                    // Restore window bounds only at launch.
                    next.window = self.prefs.window.or(next.window);
                    self.prefs = next;
                    self.warning = None;
                    None
                }
                Err(reason) => Some(reason),
            };
        }
        self.preferences.reload(data, self.prefs.theme_name());
        self.prefs.palette = Some(self.preferences.themes[self.theme_index()].1);
        if (font, option) != (self.prefs.font, self.prefs.option_as_alt)
            || before != self.prefs.terminal_theme()
        {
            self.configure_terminals(cx)
        }
        // The settings are only known once they have been read, and whether to
        // look for a newer Omassh at all is one of them.
        self.look_for_an_update(cx);
    }
    pub fn save(&mut self) {
        if let Some(path) = &self.path
            && self.preferences.settings_error.is_none()
        {
            self.warning = self
                .preferences
                .snapshot
                .save_settings(path, &self.prefs)
                .err();
            self.preferences.revision += 1;
        }
    }
    fn theme_index(&self) -> usize {
        let id = self
            .preferences
            .preview
            .as_deref()
            .unwrap_or_else(|| self.prefs.theme_name());
        self.preferences
            .themes
            .iter()
            .position(|(name, _)| name == id)
            .unwrap_or(0)
    }
    pub fn sync_theme(&mut self, cx: &mut Context<Self>) {
        let before = self.prefs.terminal_theme();
        let index = self.theme_index();
        let palette = self.preferences.themes[index].1;
        self.prefs.palette = Some(palette);
        if before != self.prefs.terminal_theme() {
            self.configure_terminals(cx)
        }
    }
    pub fn refresh_selection(&mut self) {
        (self.preferences.themes, self.preferences.theme_error) = self
            .preferences
            .snapshot
            .themes(self.prefs.theme_name(), &self.preferences.themes);
        self.prefs.palette = Some(self.preferences.themes[self.theme_index()].1);
        self.picker.scroll_to_item(self.theme_index());
    }
    pub fn configure_terminals(&self, cx: &mut Context<Self>) {
        let theme = self.prefs.terminal_theme();
        for view in self.terminals.values() {
            view.update(cx, |term, cx| {
                term.configure(theme.clone(), self.prefs.font, cx);
                term.use_option_as_alt(self.prefs.option_as_alt);
            });
        }
    }
    pub fn close_preferences(&mut self, cx: &mut Context<Self>) {
        self.preferences.recording = None;
        self.preferences.error = None;
        if self.preferences.preview.take().is_some() {
            self.sync_theme(cx)
        }
    }
    fn apply_theme(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((name, palette)) = self.preferences.themes.get(index) else {
            return;
        };
        self.prefs.theme = Some(name.clone());
        self.prefs.light = palette.light();
        self.preferences.preview = None;
        (self.preferences.themes, self.preferences.theme_error) = self
            .preferences
            .snapshot
            .themes(self.prefs.theme_name(), &self.preferences.themes);
        self.sync_theme(cx);
        self.save();
    }

    pub fn shortcut_rows(&self) -> Vec<Shortcut> {
        // keys.json joins the keys with hyphens, and a label does not.
        let query = self.query.replace('-', " ");
        let mut entries: Vec<_> = Shortcut::ALL
            .iter()
            .copied()
            .filter_map(|a| {
                let text = format!("{} {} {}", a.label(), a.id(), self.preferences.keys.hint(a));
                workspace::score(&text, &query).map(|score| (score, a))
            })
            .collect();
        entries.sort_by_key(|item| item.0);
        entries.into_iter().map(|item| item.1).collect()
    }
    pub fn reset_preferences_page(&mut self, page: Page) {
        self.preferences.page = page;
        self.picker = ScrollHandle::new();
        self.choice = 0;
        self.query.clear();
        self.query_selected = false;
        self.marked = None;
        if page == Page::Look {
            self.picker.scroll_to_item(self.theme_index());
        }
    }
    fn show_file(&mut self, duplicate: bool, cx: &mut Context<Self>) -> Result<PathBuf, String> {
        if self.path.is_none() {
            return Err("No writable desktop profile.".into());
        }
        let paths = self
            .preferences
            .paths
            .clone()
            .ok_or("No writable desktop profile.")?;
        if self.preferences.page == Page::Keys {
            if self.preferences.snapshot.missing_keys() {
                self.preferences
                    .snapshot
                    .save_keys(&paths, &self.preferences.keys)?;
                self.preferences.revision += 1;
            }
            return Ok(paths.keys());
        }
        if duplicate {
            let (id, path) = paths
                .duplicate(self.preferences.themes[self.theme_index()].1)
                .map_err(|_| "Could not create a theme copy.")?;
            self.install_config(Snapshot::load(&paths), cx);
            let index = self
                .preferences
                .themes
                .iter()
                .position(|(name, _)| *name == id)
                .ok_or("Cannot load the copied theme.")?;
            self.apply_theme(index, cx);
            self.picker.scroll_to_item(index);
            return Ok(path);
        }
        std::fs::create_dir_all(paths.themes()).map_err(|_| "Cannot open the themes folder.")?;
        let name = &self.preferences.themes[self.theme_index()].0;
        let file = paths.themes().join(format!("{name}.json"));
        Ok(if file.is_file() { file } else { paths.themes() })
    }

    fn rebind(&mut self, a: Shortcut, key: Option<&Keystroke>) {
        let p = &mut self.preferences;
        if self.path.is_none() && !cfg!(test) {
            p.error = Some("No writable desktop profile.".into());
            return;
        }
        p.error = p.keys.edit(a, key).and_then(|map| p.write_keys(map)).err();
        if p.error.is_none() {
            p.recording = None;
        }
    }

    pub fn preferences_action(&mut self, action: Action, cx: &mut Context<Self>) {
        self.preferences.error = None;
        if let Action::Page(page) = action {
            if self.overlay != Some(Overlay::Settings) {
                self.dispatch(Cmd::Show(Overlay::Settings), cx);
            }
            self.close_preferences(cx);
            self.reset_preferences_page(page);
            cx.notify();
            return;
        }
        if self.overlay != Some(Overlay::Settings) {
            return;
        }
        match action {
            Action::Page(_) => unreachable!(),
            Action::Apply(index) => self.apply_theme(index, cx),
            Action::Record(a) => self.preferences.recording = Some(a),
            Action::Restore(a) => self.rebind(a, None),
            Action::Cancel => self.preferences.recording = None,
            Action::Duplicate | Action::Reveal => {
                match self.show_file(action == Action::Duplicate, cx) {
                    Ok(path) if path.is_dir() => cx.open_with_system(&path),
                    Ok(path) => cx.reveal_path(&path),
                    Err(msg) => self.preferences.error = Some(msg),
                }
            }
            Action::Done => {
                if self.preferences.preview.is_some() {
                    self.apply_theme(self.theme_index(), cx)
                }
                self.dispatch(Cmd::Dismiss, cx);
            }
        }
        cx.notify();
    }

    pub fn preferences_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &e.keystroke;
        let key = k.key.as_str();
        let primary = k.modifiers.secondary(cx);
        if self.marked.is_some() {
            return false;
        }
        if let Some(a) = self.preferences.recording {
            if !e.is_held {
                if key == "escape" {
                    self.preferences_action(Action::Cancel, cx)
                } else {
                    self.rebind(a, Some(k));
                    cx.notify();
                }
            }
            return true;
        }
        let look = self.preferences.page == Page::Look;
        match key {
            "escape" => self.dispatch(Cmd::Dismiss, cx),
            "w" if primary => self.dispatch(Cmd::Dismiss, cx),
            "tab" if !e.is_held => self
                .preferences_action(Action::Page(if look { Page::Keys } else { Page::Look }), cx),
            "up" | "down" => {
                let index = if look {
                    let i = workspace::wrap(
                        self.theme_index(),
                        self.preferences.themes.len(),
                        key == "up",
                    );
                    self.preferences.preview = Some(self.preferences.themes[i].0.clone());
                    self.sync_theme(cx);
                    i
                } else {
                    self.choice =
                        workspace::wrap(self.choice, self.shortcut_rows().len(), key == "up");
                    self.choice
                };
                self.picker.scroll_to_item(index);
                cx.notify();
            }
            "enter" if !e.is_held => {
                if look {
                    self.preferences_action(Action::Done, cx)
                } else if let Some(&a) = self.shortcut_rows().get(self.choice) {
                    self.preferences_action(Action::Record(a), cx)
                }
                self.guard_enter = true;
            }
            "backspace" if !look && primary && k.modifiers.shift => {
                if let Some(&a) = self.shortcut_rows().get(self.choice) {
                    self.preferences_action(Action::Restore(a), cx)
                }
            }
            "backspace" if !look => {
                if std::mem::take(&mut self.query_selected) || primary {
                    self.query.clear()
                } else if let Some((i, _)) = self.query.grapheme_indices(true).next_back() {
                    self.query.truncate(i)
                }
                self.edited(cx);
            }
            "a" if primary && !look => {
                self.query_selected = !self.query.is_empty();
                cx.notify();
            }
            "v" if primary && !look => {
                if let Some(text) = cx.read_from_clipboard().and_then(|v| v.text()) {
                    self.replace_text_in_range(None, &text, w, cx);
                }
            }
            _ => return false,
        }
        true
    }
}
