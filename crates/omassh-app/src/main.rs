#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use omassh_core::catalog;
mod activity;
mod background;
mod connect;
mod diagnostics;
mod editor;
mod external;
mod files;
mod form;
mod history;
mod input;
mod keys;
mod library;
mod mock;
mod openssh;
mod probe;
mod resume;
mod sessions;
mod snippets;
mod spaces;
use omassh_terminal::holder::State;
mod theme;
mod tunnel_ui;
mod tunnels;
mod ui;
mod workspace;
use catalog::Kind;
use editor::FormAction;
use form::{Editor, Field};
use gpui::{prelude::*, *};
use std::{collections::HashMap, path::PathBuf};
use theme::{Icon, Settings};
use workspace::{Axis, Id, Workspace};

actions!(omassh, [Quit]);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Overlay {
    Spaces(spaces::Page),
    Activity,
    Hosts,
    New,
    Tunnels,
    TunnelReview(Id),
    Files,
    FileReview(Id),
    FileHosts,
    Snippets,
    History,
    ClearHistory,
    Commands,
    Sessions,
    Find(Id),
    Rename(Id),
    Recover(Id),
    Credentials,
    Editor,
    Diagnostics,
    SshHosts,
    Review(Id, Option<Axis>),
    Disconnect(Id),
    Settings,
    Import,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cmd {
    Space(spaces::Action),
    ActivityAction(activity::Action),
    Show(Overlay),
    RefreshSsh,
    Probe,
    External,
    ConfirmConnect,
    SelectTunnel(Id),
    TunnelStart(Id),
    TunnelStop(Id),
    RefreshTunnels,
    File(files::Action),
    EraseHistory,
    Step(omassh_terminal::Direction),
    SaveName(Id),
    SavedLogin,
    CopyPublicKey,
    ChooseDatabase,
    ApplyImport,
    IncludeSnippets,
    Snip(snippets::Action),
    Dismiss,
    ToggleGroup(Id),
    Edit(Kind, Option<Id>),
    Form(FormAction),
    Visit(usize),
    Open(usize),
    Focus(Id),
    Select(usize),
    CloseTab(usize),
    Detach(Id),
    End(Id),
    Reattach(Id),
    Split(Axis),
    SplitHost(usize, Axis),
    Zoom,
    NextPane(bool),
    NextTab(bool),
    Sidebar,
    Theme,
    Addresses,
    Size(i8),
    Reset,
    Clear,
}
#[derive(Clone, Copy)]
enum Drag {
    SelectText(Field),
    Sidebar,
    Divider {
        key: Id,
        axis: Axis,
        origin: f32,
        span: f32,
    },
}

struct Choice {
    label: String,
    hint: String,
    icon: Icon,
    cmd: Cmd,
}
struct Shell {
    ws: Workspace,
    database: library::Database,
    history: Vec<omassh_core::store::Launch>,
    tunnels: tunnels::Runtime,
    files: Option<files::Browser>,
    snippets: snippets::Panel,
    activity: activity::Panel,
    checking: Option<Task<()>>,
    reachability: Option<probe::Status>,
    handing_off: bool,
    saving: bool,
    guard_enter: bool,
    resume: Option<resume::WorkspaceFile>,
    resume_warning: Option<&'static str>,
    ending: std::collections::HashSet<Id>,
    import: library::Import,
    terminals: HashMap<Id, Entity<omassh_terminal::TerminalView>>,
    #[cfg(test)]
    test_config: Option<PathBuf>,
    connect_error: Option<&'static str>,
    prefs: Settings,
    ssh: Option<openssh::Report>,
    ssh_task: Option<Task<()>>,
    path: Option<PathBuf>,
    warning: Option<String>,
    focus: FocusHandle,
    overlay: Option<Overlay>,
    editor: Option<Editor>,
    parent_editor: Option<Editor>,
    key_task: Option<Task<()>>,
    keygen: Option<keys::Generator>,
    return_to: Option<Overlay>,
    tree_scroll: ScrollHandle,
    form_scroll: ScrollHandle,
    field_layouts: HashMap<Field, (Bounds<Pixels>, ShapedLine)>,
    query: String,
    query_selected: bool,
    window_active: bool,
    choice: usize,
    drag: Option<Drag>,
    tabs: ScrollHandle,
    picker: ScrollHandle,
    screens: HashMap<Id, ScrollHandle>,
    marked: Option<std::ops::Range<usize>>,
}

impl Shell {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut path = if cfg!(test) { None } else { Settings::path() };
        let mut warning = None;
        let prefs = match path.as_deref().map(Settings::load) {
            Some(Ok(s)) => s,
            None if cfg!(test) => Settings::default(),
            _ => {
                path = None;
                warning = Some("Check settings.json. Changes are temporary.".into());
                Settings::default()
            }
        };
        let (database, ws) = library::Database::startup();
        let mut shell = Self {
            ws,
            database,
            resume: None,
            resume_warning: None,
            ending: Default::default(),
            import: Default::default(),
            history: vec![],
            tunnels: Default::default(),
            files: None,
            snippets: Default::default(),
            activity: Default::default(),
            checking: None,
            reachability: None,
            handing_off: false,
            saving: false,
            guard_enter: false,
            terminals: HashMap::new(),
            #[cfg(test)]
            test_config: None,
            connect_error: None,
            ssh: None,
            ssh_task: None,
            prefs,
            path,
            warning,
            focus,
            overlay: None,
            editor: None,
            parent_editor: None,
            key_task: None,
            keygen: None,
            return_to: None,
            tree_scroll: ScrollHandle::new(),
            form_scroll: ScrollHandle::new(),
            field_layouts: HashMap::new(),
            query: String::new(),
            query_selected: false,
            window_active: window.is_window_active(),
            choice: 0,
            tabs: ScrollHandle::new(),
            picker: ScrollHandle::new(),
            screens: HashMap::new(),
            drag: None,
            marked: None,
        };
        shell.restore_workspace(cx);
        shell.load_history();
        shell.watch_tunnels(cx);
        cx.observe_window_activation(window, |s, w, cx| {
            s.window_active = w.is_window_active();
            if s.window_active {
                s.mark_read();
                cx.notify();
            }
        })
        .detach();
        if shell.resume.is_some() {
            cx.observe_window_bounds(window, |s, window, _| {
                let b = window.window_bounds().get_bounds();
                s.prefs.window = Some([
                    b.left().into(),
                    b.top().into(),
                    b.size.width.into(),
                    b.size.height.into(),
                ]);
            })
            .detach();
            let this = cx.weak_entity();
            window.on_window_should_close(cx, move |_, cx| {
                let _ = this.update(cx, |s, _| s.save_workspace_on_close());
                true
            });
            cx.on_app_quit(|s, _| {
                s.save_workspace_on_close();
                let run = s.snippets.shutdown();
                let closed = s.files.as_ref().map(files::Browser::shutdown);
                async move {
                    for closed in [run, closed].into_iter().flatten() {
                        futures_lite::future::or(
                            async {
                                let _ = closed.recv().await;
                            },
                            async {
                                async_io::Timer::after(std::time::Duration::from_secs(3)).await;
                            },
                        )
                        .await;
                    }
                }
            })
            .detach();
        }
        shell
    }

    fn save_workspace_on_close(&mut self) {
        self.checkpoint();
        if self.prefs.window.is_some() || matches!(self.drag, Some(Drag::Sidebar)) {
            self.save();
        }
    }

    fn save(&mut self) {
        if let Some(path) = &self.path {
            self.warning = self
                .prefs
                .save(path)
                .err()
                .map(|_| "Could not save settings. Check folder permissions.".into());
        }
    }
    fn dispatch(&mut self, cmd: Cmd, cx: &mut Context<Self>) {
        use Cmd::*;
        if self.saving {
            return;
        }
        if self.keygen.is_some() {
            return self.keygen_action(cmd, cx);
        }
        if let Space(action) = cmd {
            return self.space_action(action, cx);
        }
        if let ActivityAction(action) = cmd {
            return self.activity_action(action, cx);
        }
        if self.overlay == Some(Overlay::Activity) && cmd == Dismiss {
            return self.activity_action(activity::Action::Close, cx);
        }
        if let Snip(action) = cmd {
            return self.snippet_action(action, cx);
        }
        if cmd == IncludeSnippets {
            return self.toggle_script_import(cx);
        }
        if self.overlay == Some(Overlay::Snippets) && cmd == Dismiss {
            return self.snippet_action(snippets::Action::Back, cx);
        }
        if let File(action) = cmd {
            return self.file_action(action, cx);
        }
        if let SelectTunnel(id) = cmd {
            if self.overlay == Some(Overlay::Tunnels)
                && let Some(index) = self.tunnel_ids().iter().position(|key| *key == id)
            {
                self.choice = index;
                self.picker.scroll_to_item(index);
                self.connect_error = None;
                cx.notify();
            }
            return;
        }
        if let TunnelStart(id) | TunnelStop(id) = cmd {
            return self.change_tunnel(id, matches!(cmd, TunnelStart(_)), cx);
        }
        if cmd == RefreshTunnels {
            return self.watch_tunnels(cx);
        }
        self.key_task = None;
        if cmd == Probe {
            return self.check_port(cx);
        }
        self.checking = None;
        self.reachability = None;
        if cmd == External {
            return self.external(cx);
        }
        if let SaveName(id) = cmd {
            if self.overlay == Some(Overlay::Rename(id)) {
                self.save_name(id, cx)
            }
            return;
        }
        if let Step(direction) = cmd {
            if let Some(Overlay::Find(id)) = self.overlay {
                self.query_selected = false;
                self.update_find(id, Some(direction), cx);
                cx.notify();
            } else if let Some(id) = self.ws.active()
                && self.terminal().is_some()
            {
                self.dispatch(Show(Overlay::Find(id)), cx);
            }
            return;
        }
        if let Some(Overlay::Find(id)) = self.overlay {
            self.close_find(id, cx);
        }
        self.query_selected = false;
        if cmd == SavedLogin {
            return self.saved_login(cx);
        }
        if cmd == ChooseDatabase {
            return self.choose_database(cx);
        }
        if cmd == ApplyImport {
            return self.apply_import(cx);
        }
        if self.overlay == Some(Overlay::Import) {
            self.import = Default::default();
        }
        if let Form(action) = cmd {
            self.form_action(action, cx);
            return;
        }
        if cmd == Dismiss
            && let Some(mut parent) = self.parent_editor.take()
        {
            parent.focus_on(Field::Credential);
            self.editor = Some(parent);
            self.marked = None;
            self.field_layouts.clear();
            self.revalidate();
            self.scroll_field();
            cx.notify();
            return;
        }
        self.connect_error = None;
        let previous = self.overlay;
        self.activity.forget_jump();
        self.editor = None;
        self.field_layouts.clear();
        let settings = self.overlay == Some(Overlay::Settings);
        self.overlay = None;
        self.query.clear();
        self.choice = 0;
        self.marked = None;
        let before = self.prefs.clone();
        match cmd {
            Space(_) | ActivityAction(_) | Snip(_) | IncludeSnippets | File(_)
            | SelectTunnel(_) | TunnelStart(_) | TunnelStop(_) | RefreshTunnels | CopyPublicKey
            | External | Probe | SavedLogin | ChooseDatabase | ApplyImport | Step(_)
            | SaveName(_) => {
                unreachable!()
            }
            EraseHistory => self.erase_history(previous),
            ConfirmConnect => {
                if let Some((host, axis, replace)) = self.review_target(previous)
                    && let Err(message) = self.connect(host, axis, replace, None, cx)
                {
                    self.connect_error = Some(message);
                    self.overlay = previous;
                }
            }
            RefreshSsh => {
                self.overlay = Some(Overlay::Diagnostics);
                self.check_ssh(cx);
            }
            Show(o) => {
                if o == Overlay::Activity {
                    self.activity.open(previous);
                    self.picker = ScrollHandle::new();
                }
                if o == Overlay::Snippets {
                    self.snippets.open();
                }
                if o == Overlay::Tunnels {
                    self.watch_tunnels(cx);
                }
                if let Overlay::TunnelReview(id) = o
                    && !self.ws.catalog.tunnels.contains_key(&id)
                {
                    return;
                }
                if matches!(o, Overlay::Diagnostics | Overlay::Import) {
                    self.return_to = previous.filter(|p| *p == Overlay::Settings);
                }
                if o == Overlay::Import {
                    self.preview_import(library::legacy_path(), cx);
                }
                match o {
                    Overlay::Spaces(page) => self.prepare_spaces(page),
                    Overlay::Find(id) if self.terminals.contains_key(&id) => {
                        self.ws.focus(id);
                        self.query = self.ws.sessions[&id].last_find.clone();
                        self.query_selected = !self.query.is_empty();
                        self.update_find(id, None, cx);
                    }
                    Overlay::Rename(id) if self.ws.sessions.contains_key(&id) => {
                        self.query = self.ws.sessions[&id].title().into();
                        self.query_selected = true;
                    }
                    Overlay::Recover(id) if !self.can_reconnect(id, cx) => return,
                    Overlay::Find(_) | Overlay::Rename(_) => return,
                    _ => (),
                }
                self.overlay = Some(o);
                self.picker.scroll_to_item(self.choice);
            }
            Dismiss if matches!(previous, Some(Overlay::TunnelReview(_))) => {
                self.overlay = Some(Overlay::Tunnels)
            }
            Dismiss => {
                if matches!(
                    previous,
                    Some(Overlay::Editor | Overlay::Diagnostics | Overlay::Import)
                ) {
                    self.overlay = self.return_to.take();
                    self.picker.scroll_to_item(0);
                }
            }
            Form(_) => unreachable!(),
            Edit(kind, id) => {
                self.return_to = if kind == Kind::Tunnel {
                    Some(Overlay::Tunnels)
                } else {
                    previous.filter(|o| matches!(o, Overlay::Credentials | Overlay::Tunnels))
                };
                let mut editor = Editor::new(&self.ws.catalog, kind, id);
                if kind == Kind::Tunnel && id.is_none() {
                    let host = self
                        .review_target(previous)
                        .map(|r| r.0)
                        .or_else(|| self.ws.host())
                        .or_else(|| self.ws.catalog.hosts.keys().next().copied());
                    if let Some(h) = host.and_then(|id| self.ws.catalog.hosts.get(&id)) {
                        editor.values.insert(Field::TunnelHost, h.name.clone());
                        editor.focus_on(Field::TunnelHost);
                        editor.selection.anchor = 0;
                    }
                }
                self.editor = Some(editor);
                self.overlay = Some(Overlay::Editor);
                self.form_scroll.scroll_to_item(0);
            }
            ToggleGroup(g) => {
                if !self.ws.collapsed.remove(&g) {
                    self.ws.collapsed.insert(g);
                }
            }
            Visit(host) if !self.demo() => {
                let existing = self
                    .terminals
                    .iter()
                    .filter(|(id, t)| {
                        self.ws.sessions[id].host == host
                            && self.ws.available_here(**id)
                            && matches!(t.read(cx).state, State::Live | State::Attaching)
                    })
                    .map(|(&id, _)| id)
                    .max();
                if let Some(id) = existing {
                    self.ws.focus(id);
                } else {
                    self.overlay = Some(Overlay::Review(host, None));
                }
            }
            Open(host) if !self.demo() => self.overlay = Some(Overlay::Review(host, None)),
            SplitHost(host, axis) if !self.demo() => {
                self.overlay = Some(Overlay::Review(host, Some(axis)))
            }
            Visit(i) => self.ws.visit(i),
            Open(i) => self.ws.open(i),
            Focus(i) => self.ws.focus(i),
            Select(i) => self.ws.switch(i),
            CloseTab(i) => self.ws.close_tab(i),
            Detach(id) => self.ws.detach(id),
            End(id) => self.end_session(id, cx),
            Reattach(id) => self.attach_session(id, false, cx),
            Split(axis)
                if self.ws.active().is_some() && (!self.demo() || self.terminal().is_some()) =>
            {
                self.overlay = Some(Overlay::Review(self.ws.host().unwrap(), Some(axis)));
            }
            Split(axis) => self.ws.split(axis),
            SplitHost(host, axis) => self.ws.split_host(host, axis),
            Zoom => self.ws.zoom(),
            NextPane(back) => self.ws.cycle_pane(back),
            NextTab(back) => self.ws.cycle_tab(back),
            Sidebar => self.prefs.sidebar = !self.prefs.sidebar,
            Theme => self.prefs.light = !self.prefs.light,
            Addresses => self.prefs.show_addresses = !self.prefs.show_addresses,
            Size(n) => self.prefs.font = self.prefs.font.saturating_add_signed(n).clamp(11, 22),
            Reset => self.prefs = Settings::default(),
            Clear => {
                if let Some(s) = self.active_mut() {
                    s.lines.clear()
                }
            }
        }
        if settings && matches!(cmd, Theme | Addresses | Size(_) | Reset | Sidebar) {
            self.overlay = Some(Overlay::Settings);
        }
        if before != self.prefs {
            if before.light != self.prefs.light || before.font != self.prefs.font {
                for view in self.terminals.values() {
                    view.update(cx, |term, cx| {
                        term.configure(self.prefs.terminal_theme(), self.prefs.font, cx)
                    });
                }
            }
            self.save()
        }
        if matches!(
            cmd,
            ToggleGroup(_)
                | Visit(_)
                | Focus(_)
                | Select(_)
                | CloseTab(_)
                | Detach(_)
                | Zoom
                | NextPane(_)
                | NextTab(_)
        ) {
            self.checkpoint();
        }
        self.mark_read();
        self.tabs.scroll_to_item(self.ws.space().current);
        cx.notify();
    }
    fn active_mut(&mut self) -> Option<&mut mock::Session> {
        let id = self.ws.active()?;
        self.ws.sessions.get_mut(&id)
    }

    fn choices(&self, cx: &App) -> Vec<Choice> {
        use Cmd::*;
        use Icon as I;
        use Overlay::*;
        let mut list = vec![];
        let mut add = |label: &str, hint: &str, icon, cmd| {
            if let Some(score) = workspace::score(label, &self.query) {
                list.push((
                    score,
                    Choice {
                        label: label.into(),
                        hint: hint.into(),
                        icon,
                        cmd,
                    },
                ));
            }
        };
        let data = &self.ws.catalog;
        if data.hosts.is_empty() && matches!(self.overlay, Some(Hosts | New | SshHosts)) {
            add("New host", "", I::Plus, Edit(Kind::Host, None));
            add("Import Omassh database", "", I::Layers, Show(Import));
        } else if self.overlay == Some(Credentials) {
            for (&id, cred) in &data.credentials {
                add(
                    &cred.name,
                    &if cred.user.is_empty() {
                        cred.method.label().to_owned()
                    } else {
                        format!("{}   ·   {}", cred.method.label(), cred.user)
                    },
                    I::Key,
                    Edit(Kind::Credential, Some(id)),
                );
            }
            add("New credential", "", I::Plus, Edit(Kind::Credential, None));
        } else if self.overlay == Some(Tunnels) {
            return self.tunnel_choices();
        } else if self.overlay == Some(History) {
            return self.history_choices();
        } else if self.overlay == Some(Sessions) {
            self.session_choices(cx, &mut list);
        } else if self.overlay == Some(Commands) {
            let mac = cfg!(target_os = "macos");
            let key = |a: &'static str, b: &'static str| if mac { a } else { b };
            add(
                "Find host or session",
                key("⌘ K", "Ctrl Shift K"),
                I::Search,
                Show(Hosts),
            );
            if !self.ws.sessions.is_empty() {
                add(
                    "Switch session",
                    key("⇧ ⌘ S", "Ctrl Shift S"),
                    I::Term,
                    Show(Sessions),
                );
            }
            add(
                "New session",
                key("⌘ T", "Ctrl Shift T"),
                I::Plus,
                Show(New),
            );
            add(
                "Connect with OpenSSH",
                key("⇧ ⌘ O", "Ctrl Shift O"),
                I::Term,
                Show(SshHosts),
            );
            add(
                "Switch space",
                key("⇧ ⌘ Space", "Ctrl Shift Space"),
                I::Layers,
                spaces::Page::Browse.show(),
            );
            add("New space", "", I::Plus, spaces::Page::New(None).show());
            add(
                "Rename current space",
                "",
                I::Edit,
                spaces::Page::Rename(self.ws.spaces.active).show(),
            );
            if let Some(id) = self.ws.active() {
                add(
                    "Move tab to space",
                    "",
                    I::Layers,
                    spaces::Page::Move(id).show(),
                );
            }
            if self.ws.spaces.items.len() > 1 {
                add(
                    "Previous space",
                    key("⇧ ⌘ [", "Ctrl Shift ["),
                    I::Left,
                    Space(spaces::Action::Cycle(true)),
                );
                add(
                    "Next space",
                    key("⇧ ⌘ ]", "Ctrl Shift ]"),
                    I::Right,
                    Space(spaces::Action::Cycle(false)),
                );
            }
            add(
                "Toggle sidebar",
                key("⌘ B", "Ctrl Shift B"),
                I::Panel,
                Sidebar,
            );
            add(
                "New host",
                key("⌘ N", "Ctrl Shift N"),
                I::Server,
                Edit(Kind::Host, None),
            );
            add(
                "New group",
                key("⇧ ⌘ N", "Ctrl Shift G"),
                I::Folder,
                Edit(Kind::Group, None),
            );
            add(
                "Credentials",
                key("⇧ ⌘ L", "Ctrl Shift L"),
                I::Key,
                Show(Credentials),
            );
            add("New credential", "", I::Plus, Edit(Kind::Credential, None));
            add(
                "OpenSSH diagnostics",
                key("⇧ ⌘ I", "Ctrl Shift I"),
                I::Term,
                Show(Diagnostics),
            );
            add(
                "Activity",
                key("⇧ ⌘ A", "Ctrl Shift A"),
                I::Activity,
                Show(Activity),
            );
            if !self.demo() {
                add(
                    "Snippets",
                    key("⇧ ⌘ X", "Ctrl Shift X"),
                    I::Script,
                    Show(Snippets),
                );
                add(
                    "Files and transfers",
                    key("⇧ ⌘ U", "Ctrl Shift U"),
                    I::Folder,
                    File(files::Action::Toggle),
                );
                add(
                    "Browse files on a host",
                    "",
                    I::Server,
                    File(files::Action::Choose),
                );
                add(
                    "SSH tunnels",
                    key("⇧ ⌘ J", "Ctrl Shift J"),
                    I::Route,
                    Show(Tunnels),
                );
                if !data.hosts.is_empty() {
                    add("New tunnel", "", I::Plus, Edit(Kind::Tunnel, None));
                }
                add(
                    "Connection history",
                    key("⌘ Y", "Ctrl Shift Y"),
                    I::History,
                    Show(History),
                );
                add("Import Omassh database", "", I::Layers, Show(Import));
            }
            add("Switch theme", "", I::Sun, Theme);
            add(
                "Settings",
                key("⌘ ,", "Ctrl ,"),
                I::Settings,
                Show(Settings),
            );
            if let Some(id) = self.ws.active() {
                if self.terminal().is_some() {
                    add(
                        "Find in terminal",
                        key("⌘ F", "Ctrl Shift F"),
                        I::Search,
                        Show(Find(id)),
                    );
                }
                add(
                    "Rename session",
                    key("⇧ ⌘ M", "Ctrl Shift M"),
                    I::Edit,
                    Show(Rename(id)),
                );
                if self.can_reconnect(id, cx) {
                    add(
                        "Reconnect in this pane",
                        key("⌘ R", "Ctrl Shift R"),
                        I::Route,
                        Show(Recover(id)),
                    );
                }
                add(
                    "Split right",
                    key("⌘ D", "Ctrl Shift D"),
                    I::SplitRight,
                    Split(Axis::Right),
                );
                add(
                    "Split down",
                    key("⇧ ⌘ D", "Ctrl Shift E"),
                    I::SplitDown,
                    Split(Axis::Down),
                );
                if self.ws.space().tabs[self.ws.space().current]
                    .layout
                    .ids()
                    .len()
                    > 1
                {
                    add(
                        "Zoom or restore pane",
                        key("⇧ ⌘ Enter", "Ctrl Shift Enter"),
                        I::Zoom,
                        Zoom,
                    );
                    add("Next pane", "Alt →", I::Right, NextPane(false));
                }
                if self.terminal().is_none() {
                    add("Clear terminal", "Ctrl L", I::Term, Clear);
                }
                add(
                    "Detach pane",
                    key("⌘ W", "Ctrl Shift W"),
                    I::Detach,
                    Detach(id),
                );
                if !self.demo() || self.terminal().is_some() {
                    if !self.demo() && self.session_state(id, cx) == Some(State::Unavailable) {
                        add(
                            "Reattach terminal",
                            key("⌘ R", "Ctrl Shift R"),
                            I::Term,
                            Reattach(id),
                        );
                    }
                    if self.can_reconnect(id, cx) {
                        add("Close ended session", "", I::Close, End(id));
                    } else {
                        add("End SSH session", "", I::Close, Show(Disconnect(id)));
                    }
                } else {
                    add("End mock session", "exit", I::Close, End(id));
                }
            }
            for (&id, h) in &data.hosts {
                let shortcut = if self.ws.host() == Some(id) {
                    key("⌘ E", "Ctrl Shift H")
                } else {
                    ""
                };
                add(
                    &format!("Edit host  {}", h.name),
                    shortcut,
                    I::Server,
                    Edit(Kind::Host, Some(id)),
                );
            }
            for (&id, g) in &data.groups {
                add(
                    &format!("Edit group  {}", g.name),
                    &data.path(g.profile.group),
                    I::Folder,
                    Edit(Kind::Group, Some(id)),
                );
            }
            for (&id, c) in &data.credentials {
                add(
                    &format!("Edit credential  {}", c.name),
                    c.method.label(),
                    I::Key,
                    Edit(Kind::Credential, Some(id)),
                );
            }
            for (&id, s) in &self.ws.sessions {
                add(
                    &format!("Focus {}  #{}", s.title(), id),
                    "Session",
                    I::Term,
                    Focus(id),
                );
            }
        } else {
            for (&i, h) in &data.hosts {
                if let Some(score) = workspace::matches(data, i, &self.query) {
                    list.push((
                        score,
                        Choice {
                            label: h.name.clone(),
                            hint: if h.profile.group.is_some() {
                                format!("{}   ·   {}", data.path(h.profile.group), h.addr)
                            } else {
                                h.addr.clone()
                            },
                            icon: I::Server,
                            cmd: if self.overlay == Some(FileHosts) {
                                File(files::Action::Review(i))
                            } else if self.overlay == Some(SshHosts) {
                                Show(Review(i, None))
                            } else if self.overlay == Some(New) {
                                Open(i)
                            } else {
                                Visit(i)
                            },
                        },
                    ))
                }
            }
        }
        if self.overlay == Some(Hosts) {
            self.session_choices(cx, &mut list);
        }
        list.sort_by_key(|x| x.0);
        list.into_iter().map(|(_, choice)| choice).collect()
    }
}

fn main() {
    omassh_terminal::askpass::run_if_requested();
    omassh_terminal::holder::run_if_requested();
    gpui_platform::application().run(move |cx| {
        omassh_terminal::bind_keys(cx);
        cx.bind_keys([KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-q"
            } else {
                "ctrl-shift-q"
            },
            Quit,
            None,
        )]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus([Menu::new("Omassh").items([MenuItem::action("Quit Omassh", Quit)])]);
        let small = cfg!(feature = "capture") && std::env::var_os("OMASSH_SMALL").is_some();
        let capture = cfg!(feature = "capture") && std::env::var_os("OMASSH_CAPTURE").is_some();
        let bounds = if capture {
            Bounds::centered(
                None,
                if small {
                    size(px(740.), px(470.))
                } else {
                    size(px(1190.), px(758.))
                },
                cx,
            )
        } else {
            Settings::initial_bounds(cx)
        };
        let options = WindowOptions {
            focus: !capture,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Omassh".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(15.), px(16.))),
            }),
            app_owns_titlebar_drag: true,
            window_min_size: Some(size(px(740.), px(470.))),
            app_id: Some("dev.omassh.desktop".into()),
            ..Default::default()
        };
        let _handle = cx
            .open_window(options, |window, cx| cx.new(|cx| Shell::new(window, cx)))
            .expect("Could not open Omassh");
        _handle.update(cx, |s, _, cx| s.check_ssh(cx)).unwrap();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        if !capture {
            cx.activate(true);
        }
        #[cfg(feature = "capture")]
        if let Some(file) = std::env::var_os("OMASSH_CAPTURE") {
            _handle
                .update(cx, |s, _, cx| {
                    s.path = None;
                    match std::env::var("OMASSH_SCENE").as_deref() {
                        Ok("import") => s.dispatch(Cmd::Show(Overlay::Import), cx),
                        Ok("review") => s.dispatch(Cmd::Show(Overlay::Review(0, None)), cx),
                        Ok("diagnostics") => s.dispatch(Cmd::Show(Overlay::Diagnostics), cx),
                        Ok("host") => s.dispatch(Cmd::Edit(Kind::Host, Some(0)), cx),
                        Ok("group") => {
                            s.dispatch(Cmd::Theme, cx);
                            s.dispatch(Cmd::Edit(Kind::Group, Some(mock::EAST)), cx);
                        }
                        Ok("credential") => {
                            s.dispatch(Cmd::Edit(Kind::Credential, Some(mock::DEPLOY)), cx)
                        }
                        Ok("password") => {
                            s.dispatch(Cmd::Edit(Kind::Credential, None), cx);
                            s.form_action(FormAction::Method(catalog::Method::Password), cx);
                        }
                        Ok("suggestions") => {
                            s.dispatch(Cmd::Edit(Kind::Host, Some(0)), cx);
                            s.form_action(FormAction::Toggle(Field::Tags), cx);
                        }
                        Ok("errors") => {
                            s.dispatch(Cmd::Edit(Kind::Host, None), cx);
                            s.editor
                                .as_mut()
                                .unwrap()
                                .values
                                .insert(Field::Port, "70000".into());
                            s.form_action(FormAction::Save, cx);
                        }
                        Ok("split") => {
                            s.dispatch(Cmd::SplitHost(1, Axis::Right), cx);
                        }
                        Ok("commands") => s.dispatch(Cmd::Show(Overlay::Commands), cx),
                        Ok("settings") => {
                            s.dispatch(Cmd::Theme, cx);
                            s.dispatch(Cmd::Show(Overlay::Settings), cx);
                        }
                        _ => (),
                    }
                })
                .unwrap();
            cx.spawn(async move |cx| {
                // An unfocused launch can have a stale first frame. Wait for
                // both local probes, then draw the final report explicitly.
                for _ in 0..140 {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(50))
                        .await;
                    if _handle
                        .read_with(cx, |s, _| s.ssh.is_some() && s.import.task.is_none())
                        .unwrap()
                    {
                        break;
                    }
                }
                cx.update_window(_handle.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                    window.render_to_image().unwrap().save(file).unwrap()
                })
                .unwrap();
                cx.update(|cx| cx.quit());
            })
            .detach();
        }
    });
}

#[cfg(test)]
mod tests;
