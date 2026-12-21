#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod input;
mod mock;
mod theme;
mod ui;
mod workspace;
use gpui::{prelude::*, *};
use mock::HOSTS;
use std::{collections::HashMap, path::PathBuf};
use theme::{Icon, Settings};
use workspace::{Axis, Id, Workspace};

actions!(omassh, [Quit]);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Overlay {
    Hosts,
    New,
    Commands,
    Settings,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cmd {
    Show(Overlay),
    Dismiss,
    ToggleGroup(&'static str),
    Visit(usize),
    Open(usize),
    Focus(Id),
    Select(usize),
    CloseTab(usize),
    Detach(Id),
    End(Id),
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
    prefs: Settings,
    path: Option<PathBuf>,
    warning: Option<String>,
    focus: FocusHandle,
    overlay: Option<Overlay>,
    query: String,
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
        Self {
            ws: Workspace::example(),
            prefs,
            path,
            warning,
            focus,
            overlay: None,
            query: String::new(),
            choice: 0,
            tabs: ScrollHandle::new(),
            picker: ScrollHandle::new(),
            screens: HashMap::new(),
            drag: None,
            marked: None,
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
        let settings = self.overlay == Some(Overlay::Settings);
        self.overlay = None;
        self.query.clear();
        self.choice = 0;
        self.marked = None;
        let before = self.prefs.clone();
        match cmd {
            Show(o) => {
                self.overlay = Some(o);
                self.picker.scroll_to_item(0);
            }
            Dismiss => {}
            ToggleGroup(g) => {
                if !self.ws.collapsed.remove(g) {
                    self.ws.collapsed.insert(g);
                }
            }
            Visit(i) => self.ws.visit(i),
            Open(i) => self.ws.open(i),
            Focus(i) => self.ws.focus(i),
            Select(i) => self.ws.switch(i),
            CloseTab(i) => self.ws.close_tab(i),
            Detach(id) => self.ws.detach(id),
            End(id) => {
                self.ws.end(id);
                self.screens.remove(&id);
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
            self.save()
        }
        self.tabs.scroll_to_item(self.ws.current);
        cx.notify();
    }
    fn active_mut(&mut self) -> Option<&mut mock::Session> {
        let id = self.ws.active()?;
        self.ws.sessions.get_mut(&id)
    }

    fn choices(&self) -> Vec<Choice> {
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
        if self.overlay == Some(Commands) {
            let mac = cfg!(target_os = "macos");
            let key = |a: &'static str, b: &'static str| if mac { a } else { b };
            add(
                "Find host",
                key("⌘ K", "Ctrl Shift K"),
                I::Search,
                Show(Hosts),
            );
            add(
                "New session",
                key("⌘ T", "Ctrl Shift T"),
                I::Plus,
                Show(New),
            );
            add(
                "Toggle sidebar",
                key("⌘ B", "Ctrl Shift B"),
                I::Panel,
                Sidebar,
            );
            add("Switch theme", "", I::Sun, Theme);
            add(
                "Settings",
                key("⌘ ,", "Ctrl ,"),
                I::Settings,
                Show(Settings),
            );
            if let Some(id) = self.ws.active() {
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
                if self.ws.tabs[self.ws.current].layout.ids().len() > 1 {
                    add(
                        "Zoom or restore pane",
                        key("⇧ ⌘ Enter", "Ctrl Shift Enter"),
                        I::Zoom,
                        Zoom,
                    );
                    add("Next pane", "Alt →", I::Right, NextPane(false));
                }
                add("Clear terminal", "Ctrl L", I::Term, Clear);
                add(
                    "Detach pane",
                    key("⌘ W", "Ctrl Shift W"),
                    I::Detach,
                    Detach(id),
                );
                add("End mock session", "exit", I::Close, End(id));
            }
            for (&id, s) in &self.ws.sessions {
                add(
                    &format!("Focus {}  #{}", HOSTS[s.host].name, id),
                    "Session",
                    I::Term,
                    Focus(id),
                );
            }
        } else {
            for (i, h) in HOSTS.iter().enumerate() {
                if let Some(score) = workspace::matches(h, &self.query) {
                    list.push((
                        score,
                        Choice {
                            label: h.name.into(),
                            hint: format!("{}   ·   {}", h.group, h.addr),
                            icon: I::Server,
                            cmd: if self.overlay == Some(New) {
                                Open(i)
                            } else {
                                Visit(i)
                            },
                        },
                    ))
                }
            }
        }
        list.sort_by_key(|x| x.0);
        list.into_iter().map(|(_, choice)| choice).collect()
    }
}

fn main() {
    gpui_platform::application().run(move |cx| {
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
        let bounds = Bounds::centered(None, size(px(1190.), px(758.)), cx);
        let capture = cfg!(feature = "capture") && std::env::var_os("OMASSH_CAPTURE").is_some();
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
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(750))
                    .await;
                _handle
                    .update(cx, |_, window, _| {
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
