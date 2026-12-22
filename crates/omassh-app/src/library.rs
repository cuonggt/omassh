//! A catalog edit is published to GPUI only after the core commits it.
//! File selection, bbolt reads, SQLite commits and keychain prompts all run
//! outside rendering. No host is connected as a result of an import.
use super::*;
use crate::{catalog::Catalog, theme::*};
use omassh_core::{
    migration::{self, Preview},
    store::Store,
    vault,
};
use std::path::Path;

pub enum Database {
    Demo,
    Local(Store),
    Unavailable(&'static str),
}

impl Database {
    pub fn startup() -> (Self, Workspace) {
        // Existing screenshot scenes and unit tests use isolated sample data.
        if cfg!(test)
            || (cfg!(feature = "capture")
                && std::env::var_os("OMASSH_CAPTURE").is_some()
                && !matches!(
                    std::env::var("OMASSH_SCENE").as_deref(),
                    Ok("import" | "library" | "empty")
                ))
        {
            return (Self::Demo, Workspace::example());
        }
        let path = Settings::path();
        Self::open(path.as_deref().and_then(Path::parent))
    }

    pub fn open(dir: Option<&Path>) -> (Self, Workspace) {
        match dir
            .ok_or("Choose a writable desktop folder.")
            .and_then(Store::open)
        {
            Ok((store, catalog)) => (
                Self::Local(store),
                Workspace {
                    catalog,
                    ..Default::default()
                },
            ),
            Err(error) => (Self::Unavailable(error), Workspace::default()),
        }
    }
}

#[derive(Default)]
pub struct Import {
    pub task: Option<Task<()>>,
    include_scripts: bool,
    path: Option<PathBuf>,
    pub preview: Option<Preview>,
    pub error: Option<&'static str>,
}

pub fn legacy_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    if let Some(path) = std::env::var_os("OMASSH_LEGACY_DB") {
        return Some(path.into());
    }
    // A scratch profile must never discover the operator's real database.
    if let Some(home) = std::env::var_os("OMASSH_APP_HOME") {
        return Some(PathBuf::from(home).join("omassh.db"));
    }
    dirs::config_dir().map(|p| p.join("omassh/omassh.db"))
}

fn helper() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let name = format!("omassh-import{}", std::env::consts::EXE_SUFFIX);
    if cfg!(target_os = "macos") && dir.ends_with("Contents/MacOS") {
        return Some(dir.parent()?.join("Helpers").join(name));
    }
    let sibling = dir.join(&name);
    if cfg!(debug_assertions) && !sibling.exists() {
        return Some(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../.tools")
                .join(name),
        );
    }
    Some(sibling)
}

impl Shell {
    pub fn demo(&self) -> bool {
        matches!(self.database, Database::Demo)
    }

    pub fn choose_database(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Review database".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut files))) = paths.await {
                let _ = this.update(cx, |s, cx| {
                    if s.overlay == Some(Overlay::Import) && !s.saving {
                        s.preview_import(files.pop(), cx);
                    }
                });
            }
        })
        .detach();
    }
    pub fn preview_import(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.read_import(path, false, cx);
    }

    pub fn toggle_script_import(&mut self, cx: &mut Context<Self>) {
        if self.overlay == Some(Overlay::Import) && self.import.task.is_none() {
            self.read_import(self.import.path.clone(), !self.import.include_scripts, cx);
        }
    }

    fn read_import(
        &mut self,
        path: Option<PathBuf>,
        include_scripts: bool,
        cx: &mut Context<Self>,
    ) {
        self.import = Import {
            path: path.clone(),
            include_scripts,
            ..Default::default()
        };
        let data = self.ws.catalog.clone();
        let task = cx.background_spawn(async move {
            let file = path
                .filter(|p| p.is_file())
                .ok_or("Choose an omassh.db file to preview its contents.")?;
            let reader = helper().ok_or("Cannot locate the import helper. Reinstall Omassh.")?;
            migration::read_with_snippets(
                &reader,
                &file,
                &data,
                dirs::home_dir().as_deref(),
                include_scripts,
            )
        });
        self.import.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                s.import.task = None;
                match result {
                    Ok(plan) => s.import.preview = Some(plan),
                    Err(message) => s.import.error = Some(message),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn apply_import(&mut self, cx: &mut Context<Self>) {
        if self.overlay == Some(Overlay::Import)
            && let Some(next) = self
                .import
                .preview
                .as_ref()
                .and_then(|p| p.candidate.clone())
        {
            self.persist(next, None, cx);
        }
    }

    pub fn persist(&mut self, mut next: Catalog, edit: Option<Id>, cx: &mut Context<Self>) {
        if self.resume.is_none()
            && let Some(reason) = self.resume_warning
        {
            return self.save_failed(reason, cx);
        }
        let mut store = match &self.database {
            Database::Demo => return self.publish(next, edit, cx),
            Database::Unavailable(reason) => return self.save_failed(reason, cx),
            Database::Local(store) => store.clone(),
        };
        let password = edit.and_then(|id| {
            let e = self.editor.as_ref()?;
            (!e.deleting && !e.password.is_empty()).then(|| (id, e.password.clone()))
        });
        self.saving = true;
        let save = cx.background_spawn(async move {
            let result = store.save(
                &mut next,
                password.as_ref().map(|(id, value)| (*id, value.as_str())),
                &vault::System,
            );
            (store, next, result)
        });
        cx.spawn(async move |this, cx| {
            let (store, next, result) = save.await;
            let _ = this.update(cx, |s, cx| {
                s.saving = false;
                match result {
                    Err(message) => s.save_failed(message, cx),
                    Ok(warning) => {
                        s.database = Database::Local(store);
                        s.publish(next, edit, cx);
                        if let Some(message) = warning {
                            s.warning = Some(message.into());
                        }
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }
    fn save_failed(&mut self, reason: &'static str, cx: &mut Context<Self>) {
        if self.overlay == Some(Overlay::Snippets) {
            self.snippets.error = Some(reason);
            cx.notify();
            return;
        }
        match self.editor.as_mut() {
            Some(e) if e.deleting => e.blocked = Some(reason),
            Some(e) => e.save_error = Some(reason),
            None => self.import.error = Some(reason),
        }
        cx.notify();
    }
    fn publish(&mut self, next: Catalog, edit: Option<Id>, cx: &mut Context<Self>) {
        self.ws.catalog = next;
        self.history
            .retain(|item| self.ws.catalog.hosts.contains_key(&item.host));
        if self.overlay == Some(Overlay::Snippets) {
            self.snippet_published(edit, cx);
            return;
        }
        let next = &self.ws.catalog;
        if let Some(id) = edit {
            self.ws.collapsed.remove(&id);
            let parent = next
                .hosts
                .get(&id)
                .map(|h| &h.profile)
                .or_else(|| next.groups.get(&id).map(|g| &g.profile));
            if let Some(p) = parent {
                for ancestor in next.ancestors(p.group) {
                    self.ws.collapsed.remove(&ancestor);
                }
            }
            if let Some(e) = &mut self.parent_editor {
                e.values
                    .insert(Field::Credential, next.credentials[&id].name.clone());
            }
            if let Some(index) = self.ws.tree().iter().position(|(_, item, _)| *item == id) {
                self.tree_scroll.scroll_to_item(index);
            }
        } else {
            self.return_to = None;
            self.tree_scroll.scroll_to_item(0);
        }
        self.checkpoint();
        self.dispatch(Cmd::Dismiss, cx);
        if self.overlay == Some(Overlay::Tunnels)
            && let Some(id) = edit
        {
            self.choice = self.tunnel_ids().iter().position(|i| *i == id).unwrap_or(0);
            self.picker.scroll_to_item(self.choice);
        }
    }

    pub fn import_dialog(&self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let path = self
            .import
            .path
            .as_ref()
            .map(|p| {
                let full = dirs::home_dir()
                    .and_then(|home| p.strip_prefix(home).ok())
                    .map_or_else(|| p.clone(), |p| Path::new("~").join(p));
                let text = full.to_string_lossy();
                if text.chars().count() > 46 {
                    let tail = text.chars().rev().take(43).collect::<Vec<_>>();
                    format!("…{}", tail.into_iter().rev().collect::<String>())
                } else {
                    text.into_owned()
                }
            })
            .unwrap_or_default();
        let full_path = self
            .import
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let line = |text: String, color| {
            div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(rgb(color))
                .child(text)
        };
        let mut body = col()
            .p(px(18.))
            .gap(px(13.))
            .child(
                row()
                    .gap(px(10.))
                    .child(icon(Icon::Layers).text_color(rgb(c.blue)))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Import Omassh database"),
                    )
                    .child(spacer())
                    .child(self.tool(
                        "close-import",
                        "Close import",
                        Icon::Close,
                        Cmd::Dismiss,
                        cx,
                    )),
            )
            .child(
                row()
                    .h(px(38.))
                    .px(px(10.))
                    .rounded_md()
                    .bg(rgb(c.base))
                    .gap(px(8.))
                    .child(icon(Icon::Folder).text_color(rgb(c.dim)))
                    .child(
                        div()
                            .id("source")
                            .tooltip(move |_, cx| {
                                cx.new(|_| crate::ui::Tip(full_path.clone(), c)).into()
                            })
                            .min_w_0()
                            .flex_1()
                            .overflow_x_scroll()
                            .whitespace_nowrap()
                            .text_color(rgb(c.muted))
                            .child(path),
                    )
                    .child(
                        self.button("choose-source", "Choose database", Cmd::ChooseDatabase, cx)
                            .px(px(6.))
                            .h(px(26.))
                            .text_color(rgb(c.blue))
                            .child("Choose file…"),
                    ),
            );
        let mut can_import = false;
        if let Some(p) = &self.import.preview {
            can_import = p.candidate.is_some();
            let mut counts = row().gap(px(8.));
            for ((label, i), n) in [
                ("Hosts", Icon::Server),
                ("Groups", Icon::Folder),
                ("Credentials", Icon::Key),
            ]
            .into_iter()
            .zip(p.additions)
            {
                counts = counts.child(
                    row()
                        .flex_1()
                        .bg(rgb(c.chrome))
                        .rounded_md()
                        .gap(px(8.))
                        .h(px(44.))
                        .px(px(12.))
                        .child(icon(i).text_color(rgb(c.muted)))
                        .child(label)
                        .child(spacer())
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(n.to_string()),
                        ),
                );
            }
            body = body.child(counts);
            let mut notes = col()
                .id("import-notes")
                .max_h(px(100.))
                .overflow_y_scroll()
                .gap(px(3.));
            if !p.conflicts.is_empty() {
                notes = notes.child(line(
                    "Rename these conflicting entries before importing.".into(),
                    c.amber,
                ));
                for name in &p.conflicts {
                    notes = notes.child(line(name.clone(), c.amber));
                }
            } else if !can_import {
                notes = notes.child(line("No new entries to import.".into(), c.green));
            }
            if !p.missing.is_empty() {
                notes = notes.child(line(
                    "Missing private keys · Paths will be kept".into(),
                    c.amber,
                ));
                for path in &p.missing {
                    notes = notes.child(line(path.clone(), c.muted));
                }
            }
            if p.skipped > 0 {
                notes = notes.child(line(
                    format!("Already imported · {} skipped", p.skipped),
                    c.muted,
                ));
            }
            if p.tunnels > 0 {
                notes = notes.child(line(
                    format!("{} tunnel rules · Imported stopped", p.tunnels),
                    c.blue,
                ));
            }
            if p.snippets > 0 {
                notes = notes.child(line(
                    format!("{} snippets · Scripts will be stored locally", p.snippets),
                    c.blue,
                ));
            }
            if p.remaining > 0 {
                notes = notes.child(line(
                    format!("Entries kept only in the CLI · {}", p.remaining),
                    c.muted,
                ));
            }
            body = body.child(notes);
        } else if self.import.task.is_some() {
            body = body.child(line("Reading the database…".into(), c.blue));
        }
        if self.import.include_scripts
            || self
                .import
                .preview
                .as_ref()
                .is_some_and(|p| p.available_snippets > 0)
        {
            let count = self
                .import
                .preview
                .as_ref()
                .map_or(String::new(), |p| format!(" ({})", p.available_snippets));
            body = body.child(
                self.button(
                    "include-snippets",
                    "Include snippet bodies",
                    Cmd::IncludeSnippets,
                    cx,
                )
                .gap_2()
                .h(px(26.))
                .px_1()
                .child(
                    icon(if self.import.include_scripts {
                        Icon::Check
                    } else {
                        Icon::Square
                    })
                    .text_color(rgb(c.blue)),
                )
                .child(format!("Include snippet bodies{count}"))
                .child(key(
                    if cfg!(target_os = "macos") {
                        "⌘ I"
                    } else {
                        "Ctrl I"
                    },
                    c,
                )),
            );
        }
        if let Some(error) = self.import.error {
            body = body.child(line(error.into(), c.amber));
        }
        body = body.child(line(
            "The original database stays unchanged. Passwords remain in your system keychain. Only import files you trust.".into(),
            c.muted,
        ));
        let mut actions = row()
            .h(px(54.))
            .border_t_1()
            .border_color(rgb(c.line))
            .px(px(16.))
            .gap(px(10.))
            .child(icon(Icon::Check).text_color(rgb(c.green)))
            .child(line("Read-only preview".into(), c.muted))
            .child(spacer())
            .child(
                self.button("cancel-import", "Cancel import", Cmd::Dismiss, cx)
                    .px(px(10.))
                    .h(px(30.))
                    .child("Cancel"),
            );
        if can_import {
            actions = actions.child(
                self.button("import-now", "Import entries", Cmd::ApplyImport, cx)
                    .px(px(12.))
                    .gap(px(8.))
                    .h(px(31.))
                    .bg(rgb(c.selected))
                    .text_color(rgb(c.blue))
                    .child("Import")
                    .child(key(
                        if cfg!(target_os = "macos") {
                            "⌘ ↵"
                        } else {
                            "Ctrl ↵"
                        },
                        c,
                    )),
            );
        }
        col()
            .w(px(532.))
            .child(
                body.id("import-content")
                    .max_h(px(360.))
                    .overflow_y_scroll(),
            )
            .child(actions)
    }
}

impl Shell {
    pub fn start_page(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let data = &self.ws.catalog;
        let mac = cfg!(target_os = "macos");
        let empty = data.hosts.is_empty();
        let mut page = col().w(px((width - 36.).min(328.))).gap(px(8.));
        if let Database::Unavailable(reason) = self.database {
            return page
                .child(icon(Icon::Layers).text_color(rgb(c.amber)))
                .child("Storage unavailable")
                .child(div().text_color(rgb(c.muted)).child(reason));
        }
        let heading = if self.ws.spaces.items.len() > 1 && !empty {
            "Open a session in this space"
        } else if !self.ws.sessions.is_empty() {
            "Resume a session"
        } else if empty {
            "Add your first host"
        } else {
            "Open a session"
        };
        page = page
            .child(
                row()
                    .gap(px(10.))
                    .h(px(36.))
                    .child(icon(Icon::Term).size(px(23.)).text_color(rgb(c.blue)))
                    .child(
                        div()
                            .text_size(px(19.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(heading),
                    ),
            )
            .child(
                div()
                    .mb(px(12.))
                    .text_color(rgb(c.muted))
                    .text_size(px(12.))
                    .child(if empty {
                        "Start with a new host or import your CLI database.".to_string()
                    } else {
                        format!(
                            "Hosts  {}    ·    Groups  {}    ·    Credentials  {}",
                            data.hosts.len(),
                            data.groups.len(),
                            data.credentials.len()
                        )
                    }),
            );
        let mut actions = vec![];
        if self.ws.spaces.items.len() > 1 && self.ws.spaces.items.iter().any(|s| !s.tabs.is_empty())
        {
            actions.push((
                "Switch space",
                Icon::Layers,
                crate::spaces::Page::Browse.show(),
                if mac {
                    "⇧ ⌘ Space"
                } else {
                    "Ctrl Shift Space"
                },
            ));
        }
        if !self.ws.sessions.is_empty() {
            actions.push((
                "Switch session",
                Icon::Term,
                Cmd::Show(Overlay::Sessions),
                if mac { "⇧ ⌘ S" } else { "Ctrl Shift S" },
            ));
        }
        if !empty {
            actions.push((
                "Find host",
                Icon::Search,
                Cmd::Show(Overlay::Hosts),
                if mac { "⌘ K" } else { "Ctrl Shift K" },
            ));
        }
        actions.push((
            "New host",
            Icon::Plus,
            Cmd::Edit(Kind::Host, None),
            if mac { "⌘ N" } else { "Ctrl Shift N" },
        ));
        if !self.demo() {
            actions.push((
                "Import Omassh database",
                Icon::Layers,
                Cmd::Show(Overlay::Import),
                "",
            ));
        }
        if empty {
            actions.push((
                "Credentials",
                Icon::Key,
                Cmd::Show(Overlay::Credentials),
                if mac { "⇧ ⌘ L" } else { "Ctrl Shift L" },
            ));
        }
        for (i, (label, ic, cmd, shortcut)) in actions.into_iter().enumerate() {
            page = page.child(
                self.button(("start", i), label, cmd, cx)
                    .h(px(40.))
                    .px(px(12.))
                    .gap(px(10.))
                    .bg(rgb(if i == 0 { c.selected } else { c.chrome }))
                    .text_color(rgb(if i == 0 { c.blue } else { c.text }))
                    .child(icon(ic))
                    .child(label)
                    .child(spacer())
                    .when(!shortcut.is_empty() && width > 320., |d| {
                        d.child(key(shortcut, c))
                    })
                    .when(shortcut.is_empty(), |d| {
                        d.child(icon(Icon::Right).size(px(13.)))
                    }),
            );
        }
        page
    }
}
