//! The profile owns the layouts of all spaces. The detached processes own the PTYs.
//! Never serialize a terminal buffer, login secret, command or launch plan.
use super::{Axis, Id, Settings, Shell, Workspace, catalog, library, mock};
use crate::workspace::{Layout, Spaces, Tab};
use gpui::{AppContext, Context};
use omassh_terminal::{
    TerminalView,
    holder::{Endpoint, State},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

const SPACES_VERSION: u32 = 3;
/// Written only once a shell on this computer is open, because such a session
/// has no host and an earlier build would reject the field as missing rather
/// than quietly drop the pane.
const LOCAL_VERSION: u32 = 4;
const INVALID: &str = "Cannot restore workspace.json. The original file was kept.";
const WRITE_ERROR: &str = "Cannot save workspace. Check folder permissions before quitting.";

#[derive(Serialize, Deserialize)]
struct SavedSession {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host: Option<Id>,
    connection: catalog::Connection,
    endpoint: Endpoint,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    sessions: BTreeMap<Id, SavedSession>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    tunnels: BTreeMap<Id, crate::tunnels::Held>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tabs: Option<Vec<Tab>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    current: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spaces: Option<Spaces>,
    collapsed: Vec<Id>,
    serial: Id,
}

impl Saved {
    // Keep single Default layouts readable by earlier builds. Never write
    // a second copy of a tab tree that could disagree with the real one.
    fn take_spaces(&mut self) -> Option<Spaces> {
        match (
            self.version,
            self.tabs.take(),
            self.current.take(),
            self.spaces.take(),
        ) {
            (1 | 2, Some(tabs), Some(current), None)
                if (self.version == 1) == self.tunnels.is_empty() =>
            {
                let mut spaces = Spaces::default();
                spaces.current_mut().tabs = tabs;
                spaces.current_mut().current = current;
                Some(spaces)
            }
            (SPACES_VERSION | LOCAL_VERSION, None, None, Some(spaces)) => Some(spaces),
            _ => None,
        }
    }

    fn valid(&self, ws: &Workspace, spaces: &Spaces) -> bool {
        fn valid_split(layout: &Layout, keys: &mut HashSet<Id>, serial: Id) -> bool {
            match layout {
                Layout::Leaf(_) => true,
                Layout::Pair {
                    key,
                    ratio,
                    first,
                    second,
                    ..
                } => {
                    (0.2..=0.8).contains(ratio)
                        && (1..=serial).contains(key)
                        && keys.insert(*key)
                        && valid_split(first, keys, serial)
                        && valid_split(second, keys, serial)
                }
            }
        }
        let mut endpoints = HashSet::new();
        let mut panes = HashSet::new();
        let mut keys = HashSet::new();
        spaces.valid()
            && self.tunnels.iter().all(|(id, held)| {
                ws.catalog.tunnels.contains_key(id)
                    && ws.catalog.hosts.contains_key(&held.host)
                    && endpoints.insert(&held.endpoint)
            })
            && self.serial < usize::MAX / 2
            && self.sessions.iter().all(|(id, s)| {
                (1..=self.serial).contains(id)
                    && crate::sessions::valid_name(&s.name)
                    && s.host.is_none_or(|h| ws.catalog.hosts.contains_key(&h))
                    && endpoints.insert(&s.endpoint)
            })
            && spaces
                .items
                .iter()
                .flat_map(|space| &space.tabs)
                .all(|tab| {
                    let ids = tab.layout.ids();
                    ids.contains(&tab.focus)
                        && (!tab.zoom || ids.len() > 1)
                        && ids
                            .iter()
                            .all(|id| self.sessions.contains_key(id) && panes.insert(*id))
                        && valid_split(&tab.layout, &mut keys, self.serial)
                })
    }
}

pub struct WorkspaceFile {
    pub profile: PathBuf,
    pub handles: BTreeMap<Id, Endpoint>,
    pub tunnels: BTreeMap<Id, crate::tunnels::Held>,
    lock: File,
    last: Vec<u8>,
}

impl Drop for WorkspaceFile {
    fn drop(&mut self) {
        // Release immediately, even if a concurrently spawning child briefly
        // holds a duplicate descriptor between fork and exec.
        let _ = self.lock.unlock();
    }
}

impl WorkspaceFile {
    pub(super) fn open(dir: &Path, ws: &mut Workspace) -> Result<Self, &'static str> {
        let profile = dir.canonicalize().map_err(|_| WRITE_ERROR)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .read(true)
            .open(profile.join("workspace.lock"))
            .map_err(|_| WRITE_ERROR)?;
        lock.try_lock()
            .map_err(|_| "Workspace in use. Close the other Omassh window and reopen.")?;
        let mut file = Self {
            profile,
            handles: BTreeMap::new(),
            tunnels: BTreeMap::new(),
            lock,
            last: Vec::new(),
        };
        file.last = match fs::read(file.profile.join("workspace.json")) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(file),
            _ => return Err(INVALID),
        };
        let mut saved: Saved = serde_json::from_slice(&file.last).map_err(|_| INVALID)?;
        let spaces = saved.take_spaces().ok_or(INVALID)?;
        if !saved.valid(ws, &spaces) {
            return Err(INVALID);
        }
        file.tunnels = saved.tunnels;
        ws.spaces = spaces;
        ws.serial = saved.serial;
        ws.collapsed = saved
            .collapsed
            .into_iter()
            .filter(|g| ws.catalog.groups.contains_key(g))
            .collect();
        for (id, s) in saved.sessions {
            file.handles.insert(id, s.endpoint);
            let mut session = mock::Session::empty(s.host, s.connection);
            session.name = s.name;
            ws.sessions.insert(id, session);
        }
        Ok(file)
    }

    pub(super) fn save(&mut self, ws: &Workspace) -> io::Result<()> {
        let mut collapsed: Vec<_> = ws.collapsed.iter().copied().collect();
        collapsed.sort_unstable();
        // A session without a host needs the newer shape, so such a workspace
        // never takes the older single-layout form an earlier build would read.
        let local = ws.sessions.values().any(|s| s.host.is_none());
        let legacy = ws.spaces.is_default() && !local;
        let saved = Saved {
            version: if local {
                LOCAL_VERSION
            } else if !legacy {
                SPACES_VERSION
            } else if self.tunnels.is_empty() {
                1
            } else {
                2
            },
            tunnels: self.tunnels.clone(),
            tabs: legacy.then(|| ws.space().tabs.clone()),
            current: legacy.then_some(ws.space().current),
            spaces: (!legacy).then(|| ws.spaces.clone()),
            collapsed,
            serial: ws.serial,
            sessions: self
                .handles
                .iter()
                .map(|(&id, endpoint)| {
                    let s = &ws.sessions[&id];
                    (
                        id,
                        SavedSession {
                            name: s.name.clone(),
                            host: s.host,
                            connection: s.connection.clone(),
                            endpoint: endpoint.clone(),
                        },
                    )
                })
                .collect(),
        };
        let bytes = serde_json::to_vec(&saved)?;
        if bytes == self.last {
            return Ok(());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&self.profile)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        let path = self.profile.join("workspace.json");
        crate::preferences::replace(tmp.into_temp_path(), &path)?;
        self.last = bytes;
        Ok(())
    }
}

impl Shell {
    pub fn restore_workspace(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.database, library::Database::Local(_)) {
            return;
        }
        let Some(path) = Settings::path() else { return };
        match WorkspaceFile::open(path.parent().unwrap(), &mut self.ws) {
            Err(e) => {
                self.path = None;
                self.resume_warning = Some(e);
            }
            Ok(file) => {
                self.resume = Some(file);
                self.tabs.scroll_to_item(self.ws.space().current);
                for id in self.ws.sessions.keys().copied().collect::<Vec<_>>() {
                    self.attach_session(id, false, cx);
                }
            }
        }
    }

    pub fn checkpoint(&mut self) -> bool {
        let Some(file) = &mut self.resume else {
            return false;
        };
        if file.save(&self.ws).is_err() {
            self.resume_warning = Some(WRITE_ERROR);
            return false;
        }
        if self.resume_warning == Some(WRITE_ERROR) {
            self.resume_warning = None;
        }
        true
    }

    pub fn attach_session(&mut self, id: Id, starting: bool, cx: &mut Context<Self>) {
        let Some(file) = &self.resume else { return };
        let Some(endpoint) = file.handles.get(&id) else {
            return;
        };
        if let Some(view) = self.terminals.remove(&id) {
            view.update(cx, |v, _| v.stop());
        }
        let Ok(view) = TerminalView::attach(
            &file.profile,
            endpoint.clone(),
            starting,
            self.prefs.terminal_theme(),
            self.prefs.font,
            cx,
        ) else {
            self.resume_warning = Some("Could not open the terminal view. Retry attachment.");
            return;
        };
        cx.subscribe(&view, |_, _, _: &State, cx| cx.notify())
            .detach();
        self.bind_session(id, view, cx);
    }

    // Save the capability before spawning. A crash between these steps leaves
    // a removable missing session, never an unregistered live connection.
    pub fn register(
        &mut self,
        host: Option<Id>,
        connection: catalog::Connection,
        axis: Option<Axis>,
        replace: Option<Id>,
        launch: impl FnOnce(&Endpoint, &Path) -> bool,
    ) -> Result<Id, &'static str> {
        let file = self
            .resume
            .as_mut()
            .ok_or(self.resume_warning.unwrap_or(WRITE_ERROR))?;
        let previous = self.ws.space().clone();
        // An explicit reconnect replaces just this pane. Keep its old
        // record intact until the new capability is saved and launched.
        let mut old = None;
        let id = if let Some(id) = replace {
            let session = self
                .ws
                .sessions
                .get_mut(&id)
                .ok_or("Session no longer exists.")?;
            old = Some(std::mem::replace(&mut session.connection, connection));
            id
        } else if let Some(host) = host {
            self.ws.open_ssh(host, connection, axis)
        } else {
            self.ws.open_local(connection, axis)
        };
        let endpoint = Endpoint::create();
        let retired = file.handles.insert(id, endpoint.clone());
        let error = if file.save(&self.ws).is_err() {
            WRITE_ERROR
        } else if launch(&endpoint, &file.profile) {
            if let Some(retired) = retired {
                retired.forget_exited(&file.profile);
                let session = self.ws.sessions.get_mut(&id).unwrap();
                session.last_find.clear();
                session.unread = false;
            }
            return Ok(id);
        } else {
            "Could not start the session process. Check the app installation."
        };
        if let (Some(connection), Some(retired)) = (old, retired) {
            file.handles.insert(id, retired);
            self.ws.sessions.get_mut(&id).unwrap().connection = connection;
        } else {
            file.handles.remove(&id);
            self.ws.sessions.remove(&id);
        }
        *self.ws.space_mut() = previous;
        self.checkpoint();
        Err(error)
    }

    pub fn end_session(&mut self, id: Id, cx: &mut Context<Self>) {
        let Some(file) = &self.resume else {
            self.remove_session(id, cx);
            return;
        };
        let Some(endpoint) = file.handles.get(&id).cloned() else {
            return;
        };
        if !self.ending.insert(id) {
            return;
        }
        let profile = file.profile.clone();
        let task =
            cx.background_spawn(async move { endpoint.end(&profile).map(|_| (endpoint, profile)) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                s.ending.remove(&id);
                if let Ok((endpoint, profile)) = result {
                    s.resume_warning = None;
                    if matches!(s.overlay,Some(crate::Overlay::Disconnect(i)|crate::Overlay::Find(i)|crate::Overlay::Rename(i)|crate::Overlay::Recover(i)) if i==id){
                        s.overlay = None;
                    }
                    s.resume.as_mut().unwrap().handles.remove(&id);
                    s.remove_session(id, cx);
                    s.checkpoint();
                    if s.resume_warning.is_none() {
                        endpoint.forget(&profile);
                    }
                } else {
                    s.resume_warning = Some("Could not confirm session exit. Try again.");
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_session(&mut self, id: Id, cx: &mut Context<Self>) {
        if let Some(view) = self.terminals.remove(&id) {
            view.update(cx, |v, _| v.stop());
        }
        self.ws.end(id);
        self.mark_read();
        self.screens.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn workspace() -> Workspace {
        Workspace {
            catalog: mock::sample(),
            ..Default::default()
        }
    }

    fn add(ws: &mut Workspace, file: &mut WorkspaceFile, host: Id, axis: Option<Axis>) -> Id {
        let id = ws.open_ssh(host, ws.catalog.connect(host), axis);
        file.handles.insert(id, Endpoint::create());
        id
    }

    fn add_local(ws: &mut Workspace, file: &mut WorkspaceFile, axis: Option<Axis>) -> Id {
        let connection = catalog::Connection {
            name: "Local".into(),
            addr: "zsh".into(),
            user: String::new(),
            jump: String::new(),
        };
        let id = ws.open_local(connection, axis);
        file.handles.insert(id, Endpoint::create());
        id
    }

    #[test]
    fn a_local_shell_comes_back_with_no_host_and_only_then_is_the_file_marked_newer() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ws = workspace();
        let mut file = WorkspaceFile::open(tmp.path(), &mut ws).unwrap();
        let remote = add(&mut ws, &mut file, 1, None);
        file.save(&ws).unwrap();
        let path = tmp.path().join("workspace.json");
        // Sessions on hosts alone leave the file exactly as earlier builds
        // wrote it, so moving back a version keeps the layout.
        let saved: Saved = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.version, 1);
        let shell = add_local(&mut ws, &mut file, Some(Axis::Right));
        file.save(&ws).unwrap();
        let contents = fs::read_to_string(&path).unwrap();
        let saved: Saved = serde_json::from_str(&contents).unwrap();
        assert_eq!(saved.version, LOCAL_VERSION);
        // A session with no host writes no host at all, rather than a number
        // that would point at somebody else's machine.
        assert!(!contents.contains("\"host\":null"));
        assert_eq!(contents.matches("\"host\"").count(), 1);
        let handles = file.handles.clone();
        drop(file);
        let mut restored = workspace();
        let loaded = WorkspaceFile::open(tmp.path(), &mut restored).unwrap();
        assert!(loaded.handles == handles);
        assert_eq!(restored.sessions[&shell].host, None);
        assert_eq!(restored.sessions[&remote].host, Some(1));
        assert!(restored.is_local(shell) && !restored.is_local(remote));
        assert_eq!(restored.sessions[&shell].connection.name, "Local");
        assert_eq!(restored.space().tabs[0].layout.ids(), [remote, shell]);
    }

    #[test]
    fn a_workspace_recovers_focus_zoom_splits_and_detached_sessions_without_terminal_data() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ws = workspace();
        let mut file = WorkspaceFile::open(tmp.path(), &mut ws).unwrap();
        let hidden = add(&mut ws, &mut file, 0, None);
        let left = add(&mut ws, &mut file, 1, None);
        let top = add(&mut ws, &mut file, 2, Some(Axis::Right));
        let bottom = add(&mut ws, &mut file, 3, Some(Axis::Down));
        let detached = add(&mut ws, &mut file, 4, None);
        ws.detach(detached);
        ws.focus(top);
        ws.space_mut().tabs[1].layout.resize(top, 0.33);
        ws.space_mut().tabs[1].layout.resize(bottom, 0.61);
        ws.zoom();
        ws.collapsed.insert(mock::EUROPE);
        ws.sessions.get_mut(&left).unwrap().input = "never serialize command input".into();
        ws.sessions.get_mut(&left).unwrap().name = "Queue replay".into();
        ws.sessions.get_mut(&left).unwrap().last_find = "sensitive search".into();
        ws.catalog.hosts.get_mut(&1).unwrap().profile.key = "secret-file-path".into();
        file.save(&ws).unwrap();
        let path = tmp.path().join("workspace.json");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
        let contents = fs::read_to_string(&path).unwrap();
        assert!(!contents.contains("serialize command"));
        assert!(!contents.contains("sensitive search"));
        assert!(!contents.contains("secret-file-path"));
        let handles = file.handles.clone();
        drop(file);
        let mut restored = workspace();
        restored.catalog.hosts.get_mut(&1).unwrap().name = "renamed".into();
        let loaded = WorkspaceFile::open(tmp.path(), &mut restored).unwrap();
        assert!(loaded.handles == handles);
        assert_eq!(restored.active(), Some(top));
        assert_eq!(restored.space().current, 1);
        assert!(restored.space().tabs[1].zoom);
        assert_eq!(restored.space().tabs[1].layout.ids(), [left, top, bottom]);
        assert_eq!(
            serde_json::to_string(&restored.space().tabs).unwrap(),
            serde_json::to_string(&ws.space().tabs).unwrap()
        );
        assert_eq!(restored.location(hidden), Some((0, 0)));
        assert_eq!(restored.location(detached), None);
        assert_eq!(restored.collapsed, ws.collapsed);
        assert_eq!(restored.sessions[&left].connection.name, "worker-02");
        assert_eq!(restored.sessions[&left].title(), "Queue replay");
        assert_eq!(restored.sessions[&hidden].title(), "web-01");
        assert!(restored.sessions[&left].input.is_empty());
        restored.focus(detached);
        assert_eq!(restored.active(), Some(detached));
        assert_eq!(
            restored.open_ssh(0, restored.catalog.connect(0), None),
            detached + 1
        );
    }

    #[test]
    fn older_tabs_upgrade_and_spaces_restore_every_layout_and_endpoint() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("workspace.json");
        let mut old = workspace();
        let mut file = WorkspaceFile::open(tmp.path(), &mut old).unwrap();
        add(&mut old, &mut file, 0, None);
        let right = add(&mut old, &mut file, 1, Some(Axis::Right));
        let bottom = add(&mut old, &mut file, 2, Some(Axis::Down));
        old.focus(right);
        old.space_mut().tabs[0].layout.resize(bottom, 0.39);
        old.zoom();
        let detached = add(&mut old, &mut file, 3, None);
        old.detach(detached);
        file.save(&old).unwrap();
        drop(file);
        let original = fs::read(&path).unwrap();
        assert_eq!(
            serde_json::from_slice::<Saved>(&original).unwrap().version,
            1
        );

        let mut ws = workspace();
        let mut file = WorkspaceFile::open(tmp.path(), &mut ws).unwrap();
        assert!(ws.spaces.is_default());
        file.save(&ws).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        ws.spaces.active = ws.spaces.set_name(None, "Staging").unwrap();
        let first = add(&mut ws, &mut file, 0, None);
        add(&mut ws, &mut file, 1, None);
        ws.focus(first);
        ws.spaces.set_name(None, "Empty").unwrap();
        ws.sessions.get_mut(&right).unwrap().input = "private draft".into();
        let endpoints = file.handles.clone();
        file.save(&ws).unwrap();
        drop(file);
        let data = fs::read_to_string(&path).unwrap();
        assert!(!data.contains("private draft"));
        let saved: Saved = serde_json::from_str(&data).unwrap();
        assert_eq!(saved.version, 3);
        assert!(saved.tabs.is_none() && saved.current.is_none());

        let mut reopened = workspace();
        let mut file = WorkspaceFile::open(tmp.path(), &mut reopened).unwrap();
        assert!(file.handles == endpoints);
        assert_eq!(reopened.active(), Some(first));
        assert_eq!(reopened.location(detached), None);
        assert_eq!(
            serde_json::to_value(&reopened.spaces).unwrap(),
            serde_json::to_value(&ws.spaces).unwrap()
        );
        reopened.spaces.active = 0;
        assert_eq!(reopened.active(), Some(right));
        assert!(reopened.space().tabs[0].zoom);
        reopened.spaces.remove(2).unwrap();
        reopened.spaces.remove(1).unwrap();
        file.save(&reopened).unwrap();
        let saved: Saved = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.version, 1);
        assert_eq!(saved.tabs.unwrap().len(), 3);
        assert!(saved.spaces.is_none());
    }

    #[test]
    fn invalid_inactive_spaces_and_duplicate_placements_never_partially_restore() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ws = workspace();
        let mut file = WorkspaceFile::open(tmp.path(), &mut ws).unwrap();
        add(&mut ws, &mut file, 0, None);
        ws.spaces.active = ws.spaces.set_name(None, "On call").unwrap();
        add(&mut ws, &mut file, 1, None);
        file.save(&ws).unwrap();
        drop(file);
        let path = tmp.path().join("workspace.json");
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        use serde_json::json;
        for (field, replacement) in [
            ("/spaces/active", json!(2)),
            ("/spaces/items/0/current", json!(1)),
            ("/spaces/items/0/name", json!("on CALL")),
            ("/spaces/items/0/name", json!(" ")),
            (
                "/spaces/items/0/tabs",
                saved["spaces"]["items"][1]["tabs"].clone(),
            ),
            ("/version", json!(2)),
        ] {
            let mut broken = saved.clone();
            *broken.pointer_mut(field).unwrap() = replacement;
            let bytes = serde_json::to_vec(&broken).unwrap();
            fs::write(&path, &bytes).unwrap();
            let mut fresh = workspace();
            assert!(matches!(
                WorkspaceFile::open(tmp.path(), &mut fresh),
                Err(INVALID)
            ));
            assert!(fresh.spaces.is_default() && fresh.sessions.is_empty());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn one_writer_and_no_partial_restore_or_overwrite_of_invalid_layouts() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ws = workspace();
        let mut file = WorkspaceFile::open(tmp.path(), &mut ws).unwrap();
        add(&mut ws, &mut file, 1, None);
        add(&mut ws, &mut file, 2, None);
        file.save(&ws).unwrap();
        assert!(WorkspaceFile::open(tmp.path(), &mut workspace()).is_err());
        drop(file);
        let path = tmp.path().join("workspace.json");
        let original: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let mut duplicate = original.clone();
        duplicate["tabs"][1] = original["tabs"][0].clone();
        let mut key = original.clone();
        key["sessions"]["2"]["endpoint"] = original["sessions"]["1"]["endpoint"].clone();
        let mut future = original.clone();
        future["version"] = 999.into();
        let mut focus = original.clone();
        focus["tabs"][0]["focus"] = 2.into();
        for text in [
            "{".into(),
            duplicate.to_string(),
            key.to_string(),
            future.to_string(),
            focus.to_string(),
        ] {
            fs::write(&path, &text).unwrap();
            let mut next = workspace();
            assert_eq!(
                WorkspaceFile::open(tmp.path(), &mut next).err(),
                Some(INVALID)
            );
            assert!(next.space().tabs.is_empty() && next.sessions.is_empty());
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
    }

    #[gpui::test]
    fn failed_launch_rolls_back_a_split_and_failed_save_never_launches(
        cx: &mut gpui::TestAppContext,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let (shell, cx) = cx.add_window_view(Shell::new);
        shell.update(cx, |s, _| {
            s.ws = workspace();
            let mut file = WorkspaceFile::open(tmp.path(), &mut s.ws).unwrap();
            let id = add(&mut s.ws, &mut file, 0, None);
            s.resume = Some(file);
            let launch = s.register(
                Some(1),
                s.ws.catalog.connect(1),
                Some(Axis::Right),
                None,
                |_, _| false,
            );
            assert!(launch.is_err());
            assert_eq!(s.ws.space().tabs[0].layout.ids(), [id]);
            assert_eq!(s.ws.active(), Some(id));
            assert_eq!(s.ws.sessions.len(), 1);
            s.resume.as_mut().unwrap().profile = tmp.path().join("missing");
            let save = s.register(Some(1), s.ws.catalog.connect(1), None, None, |_, _| {
                panic!("untracked session")
            });
            assert_eq!(save, Err(WRITE_ERROR));
            assert_eq!(s.ws.active(), Some(id));
            assert_eq!(s.resume.as_ref().unwrap().handles.len(), 1);
        });
    }
    #[gpui::test]
    fn reconnect_keeps_the_layout_and_label_and_rolls_back_failed_launches(
        cx: &mut gpui::TestAppContext,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let (shell, cx) = cx.add_window_view(Shell::new);
        shell.update(cx, |s, _| {
            s.ws = workspace();
            let mut file = WorkspaceFile::open(tmp.path(), &mut s.ws).unwrap();
            let left = add(&mut s.ws, &mut file, 0, None);
            let id = add(&mut s.ws, &mut file, 1, Some(Axis::Right));
            s.ws.sessions.get_mut(&id).unwrap().name = "Jobs".into();
            s.ws.space_mut().tabs[0].layout.resize(id, 0.4);
            s.ws.zoom();
            let previous = file.handles[&id].clone();
            let pane = serde_json::to_string(&s.ws.space().tabs).unwrap();
            file.save(&s.ws).unwrap();
            s.resume = Some(file);
            s.ws.catalog.hosts.get_mut(&1).unwrap().name = "replacement".into();
            assert!(
                s.register(Some(1), s.ws.catalog.connect(1), None, Some(id), |_, _| {
                    false
                })
                .is_err()
            );
            assert_eq!(s.ws.sessions[&id].connection.name, "worker-02");
            assert!(s.resume.as_ref().unwrap().handles[&id] == previous);
            assert_eq!(
                s.register(Some(1), s.ws.catalog.connect(1), None, Some(id), |_, _| {
                    true
                }),
                Ok(id)
            );
            assert_eq!(s.ws.sessions[&id].connection.name, "replacement");
            assert_eq!(s.ws.sessions[&id].title(), "Jobs");
            assert!(s.resume.as_ref().unwrap().handles[&id] != previous);
            assert_eq!(s.ws.space().tabs[0].layout.ids(), [left, id]);
            assert_eq!(serde_json::to_string(&s.ws.space().tabs).unwrap(), pane);
        });
    }

    #[gpui::test]
    fn shortcuts_still_work_in_a_pane_whose_session_is_gone(cx: &mut gpui::TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        cx.executor().allow_parking();
        let (shell, cx) = cx.add_window_view(Shell::new);
        let id = shell.update(cx, |s, cx| {
            let mut file = WorkspaceFile::open(tmp.path(), &mut s.ws).unwrap();
            let id = add(&mut s.ws, &mut file, 0, None);
            s.resume = Some(file);
            s.attach_session(id, false, cx);
            cx.notify();
            id
        });
        let begun = std::time::Instant::now();
        while shell.read_with(cx, |s, cx| s.session_state(id, cx)) != Some(State::Lost) {
            assert!(begun.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(5));
            cx.run_until_parked();
        }
        cx.run_until_parked();
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-shift-p"
        } else {
            "ctrl-shift-p"
        });
        shell.read_with(cx, |s, _| {
            assert_eq!(s.overlay, Some(crate::Overlay::Commands))
        });
    }

    #[test]
    fn a_workspace_from_before_renaming_uses_the_original_connection_label() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ws = workspace();
        let mut file = WorkspaceFile::open(tmp.path(), &mut ws).unwrap();
        let id = add(&mut ws, &mut file, 0, None);
        file.save(&ws).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&file.last).unwrap();
        assert!(json["sessions"]["1"].get("name").is_none());
        drop(file);
        let mut restored = workspace();
        WorkspaceFile::open(tmp.path(), &mut restored).unwrap();
        assert_eq!(restored.sessions[&id].title(), "web-01");
    }
}
