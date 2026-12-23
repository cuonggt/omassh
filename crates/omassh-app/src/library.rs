//! A catalog edit is published to GPUI only after the core commits it.
//! SQLite commits and keychain prompts run outside rendering.
use super::*;
use crate::{catalog::Catalog, theme::*};
use omassh_core::{store::Store, vault};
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
                    Ok("library" | "empty" | "import")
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

impl Shell {
    pub fn demo(&self) -> bool {
        matches!(self.database, Database::Demo)
    }

    pub fn persist(&mut self, mut next: Catalog, id: Id, cx: &mut Context<Self>) {
        if self.resume.is_none()
            && let Some(reason) = self.resume_warning
        {
            return self.save_failed(reason, cx);
        }
        let mut store = match &self.database {
            Database::Demo => return self.publish(next, id, cx),
            Database::Unavailable(reason) => return self.save_failed(reason, cx),
            Database::Local(store) => store.clone(),
        };
        let password = self
            .editor
            .as_ref()
            .filter(|e| !e.deleting && !e.password.is_empty())
            .map(|e| (id, e.password.clone()));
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
                        s.publish(next, id, cx);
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
        if self.overlay == Some(Overlay::Import) {
            self.import.error = Some(reason);
            cx.notify();
            return;
        }
        match self.editor.as_mut() {
            Some(e) if e.deleting => e.blocked = Some(reason),
            Some(e) => e.save_error = Some(reason),
            None => self.warning = Some(reason.into()),
        }
        cx.notify();
    }
    fn publish(&mut self, next: Catalog, id: Id, cx: &mut Context<Self>) {
        self.ws.catalog = next;
        self.history
            .retain(|item| self.ws.catalog.hosts.contains_key(&item.host));
        if self.overlay == Some(Overlay::Snippets) {
            self.snippet_published(id, cx);
            return;
        }
        let next = &self.ws.catalog;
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
        self.checkpoint();
        self.dispatch(Cmd::Dismiss, cx);
        if self.overlay == Some(Overlay::Tunnels) {
            self.choice = self.tunnel_ids().iter().position(|i| *i == id).unwrap_or(0);
            self.picker.scroll_to_item(self.choice);
        }
    }
}

impl Shell {
    pub fn start_page(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let data = &self.ws.catalog;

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
                        "Add one by hand, or import your SSH config.".to_string()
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
                self.hint(Shortcut::Spaces),
            ));
        }
        if !self.ws.sessions.is_empty() {
            actions.push((
                "Switch session",
                Icon::Term,
                Cmd::Show(Overlay::Sessions),
                self.hint(Shortcut::Sessions),
            ));
        }
        if !empty {
            actions.push((
                "Find host",
                Icon::Search,
                Cmd::Show(Overlay::Hosts),
                self.hint(Shortcut::Hosts),
            ));
        }
        actions.push((
            "New host",
            Icon::Plus,
            Cmd::Edit(Kind::Host, None),
            self.hint(Shortcut::NewHost),
        ));
        if empty {
            actions.push((
                "Import from SSH config",
                Icon::Download,
                Cmd::Show(Overlay::Import),
                self.hint(Shortcut::Import),
            ));
            actions.push((
                "Credentials",
                Icon::Key,
                Cmd::Show(Overlay::Credentials),
                self.hint(Shortcut::Credentials),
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
                        d.child(key(shortcut.to_owned(), c))
                    })
                    .when(shortcut.is_empty(), |d| {
                        d.child(icon(Icon::Right).size(px(13.)))
                    }),
            );
        }
        page
    }
}
