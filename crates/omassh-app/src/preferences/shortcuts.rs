//! App actions only. A binding cannot type into a shell, start a connection,
//! confirm a review, or change a form's local editing keys.
use crate::{Cmd, Kind, Overlay, Shell, activity, files, spaces, workspace::Axis};
use gpui::{App, Keystroke, OperatingSystem};
use serde::{Deserialize, Serialize, de};
use std::collections::{BTreeMap, HashSet};

const MAC: bool = cfg!(target_os = "macos");
const OS: OperatingSystem = if MAC {
    OperatingSystem::Mac
} else if cfg!(windows) {
    OperatingSystem::Windows
} else {
    OperatingSystem::Linux
};

// Keep labels, file IDs and both platforms' defaults together. An empty
// default leaves the action available for assignment in Settings. Never use
// Ctrl+Shift+U: IBus, which Ubuntu and Fedora run for everyone, takes it to
// type a character by its number, and the app never sees it.
macro_rules! commands {
    ($($v:ident, $id:literal, $name:literal, $mac:literal, $other:literal;)*) => {
        #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
        pub enum Shortcut { $($v,)* }

        impl Shortcut {
            pub const ALL: &'static [Self] = &[$(Self::$v,)*];

            pub fn id(self) -> &'static str {
                match self { $(Self::$v => $id,)* }
            }

            pub fn label(self) -> &'static str {
                match self { $(Self::$v => $name,)* }
            }

            fn default_key(self) -> &'static str {
                match self { $(Self::$v => if MAC { $mac } else { $other },)* }
            }
        }
    };
}

commands! {
    Palette, "app.palette", "Command palette", "cmd-shift-p", "ctrl-shift-p";
    Settings, "app.settings", "Settings", "cmd-,", "ctrl-,";
    Themes, "app.theme", "Choose theme", "", "";
    Keys, "app.shortcuts", "Keyboard shortcuts", "", "";
    Sidebar, "layout.toggle:sidebar", "Toggle sidebar", "cmd-b", "ctrl-shift-b";
    Hosts, "host.search", "Find host or session", "cmd-k", "ctrl-shift-k";
    Sessions, "session.switch", "Switch session", "cmd-shift-s", "ctrl-shift-s";
    Ssh, "host.connect", "Connect with OpenSSH", "cmd-shift-o", "ctrl-shift-o";
    Local, "terminal.local", "Local terminal", "", "";
    NewHost, "host.new", "New host", "cmd-n", "ctrl-shift-n";
    Import, "host.import", "Import from SSH config", "", "";
    NewGroup, "group.new", "New group", "cmd-shift-n", "ctrl-shift-g";
    EditHost, "host.edit", "Edit host", "cmd-e", "ctrl-shift-h";
    Credentials, "credential.list", "Credentials", "cmd-shift-l", "ctrl-shift-l";
    History, "history.open", "Connection history", "cmd-y", "ctrl-shift-y";
    Diagnostics, "ssh.diagnostics", "OpenSSH diagnostics", "cmd-shift-i", "ctrl-shift-i";
    Activity, "activity.toggle", "Activity", "cmd-shift-a", "ctrl-shift-a";
    Snippets, "snippet.list", "Snippets", "cmd-shift-x", "ctrl-shift-x";
    Files, "files.toggle", "Files and transfers", "cmd-shift-u", "ctrl-shift-z";
    Tunnels, "tunnel.list", "SSH tunnels", "cmd-shift-j", "ctrl-shift-j";
    Spaces, "space.switch", "Switch space", "cmd-shift-space", "ctrl-shift-space";
    SpaceNew, "space.new", "New space", "", "";
    SpaceMove, "space.move", "Move tab to space", "", "";
    SpaceNext, "space.next", "Next space", "cmd-shift-]", "ctrl-shift-]";
    SpacePrev, "space.prev", "Previous space", "cmd-shift-[", "ctrl-shift-[";
    New, "tab.new", "New session", "cmd-t", "ctrl-shift-t";
    TabNext, "tab.next", "Next tab", "ctrl-tab", "ctrl-tab";
    TabPrev, "tab.prev", "Previous tab", "ctrl-shift-tab", "ctrl-shift-tab";
    Rename, "tab.rename", "Rename session", "cmd-shift-m", "ctrl-shift-m";
    SplitRight, "pane.split:right", "Split right", "cmd-d", "ctrl-shift-d";
    SplitDown, "pane.split:down", "Split down", "cmd-shift-d", "ctrl-shift-e";
    NextPane, "pane.next", "Next pane", "alt-right", "alt-right";
    PrevPane, "pane.prev", "Previous pane", "alt-left", "alt-left";
    Zoom, "pane.zoom", "Zoom or restore pane", "cmd-shift-enter", "ctrl-shift-enter";
    Detach, "pane.detach", "Detach pane", "cmd-w", "ctrl-shift-w";
    Find, "terminal.search", "Find in terminal", "cmd-f", "ctrl-shift-f";
    Retry, "terminal.reconnect", "Retry or review reconnect", "cmd-r", "ctrl-shift-r";
}

impl Shortcut {
    pub fn command(self, s: &Shell, cx: &App) -> Option<Cmd> {
        let active = s.ws.active();
        Some(match self {
            Self::Palette => Cmd::Show(Overlay::Commands),
            Self::Settings | Self::Themes => Cmd::Show(Overlay::Settings),
            Self::Keys => Cmd::Pref(super::Action::Page(super::Page::Keys)),
            Self::Local => Cmd::Local,
            Self::Sidebar => Cmd::Sidebar,
            Self::Hosts => Cmd::Show(Overlay::Hosts),
            Self::Sessions => Cmd::Show(Overlay::Sessions),
            Self::Ssh => Cmd::Show(Overlay::SshHosts),
            Self::NewHost => Cmd::Edit(Kind::Host, None),
            Self::Import => Cmd::Show(Overlay::Import),
            Self::NewGroup => Cmd::Edit(Kind::Group, None),
            Self::EditHost => s.edit_selected(cx)?,
            Self::Credentials => Cmd::Show(Overlay::Credentials),
            Self::History if !s.demo() => Cmd::Show(Overlay::History),
            Self::Diagnostics => Cmd::Show(Overlay::Diagnostics),
            Self::Activity => Cmd::ActivityAction(activity::Action::Toggle),
            Self::Snippets if !s.demo() => Cmd::Show(Overlay::Snippets),
            Self::Files if !s.demo() => Cmd::File(files::Action::Toggle),
            Self::Tunnels if !s.demo() => Cmd::Show(Overlay::Tunnels),
            Self::Spaces => spaces::Page::Browse.show(),
            Self::SpaceNew => spaces::Page::New(None).show(),
            Self::SpaceMove => spaces::Page::Move(active?).show(),
            Self::SpaceNext | Self::SpacePrev if s.ws.spaces.items.len() > 1 => {
                Cmd::Space(spaces::Action::Cycle(self == Self::SpacePrev))
            }
            Self::New => Cmd::Show(Overlay::New),
            Self::TabNext | Self::TabPrev => Cmd::NextTab(self == Self::TabPrev),
            Self::Rename => Cmd::Show(Overlay::Rename(active?)),
            Self::SplitRight => Cmd::Split(Axis::Right),
            Self::SplitDown => Cmd::Split(Axis::Down),
            // With one pane there is nowhere to go, and the program in it can
            // have the key. A shell moves by a word on the defaults.
            Self::NextPane | Self::PrevPane if s.ws.is_split() => {
                Cmd::NextPane(self == Self::PrevPane)
            }
            Self::Zoom => Cmd::Zoom,
            Self::Detach => Cmd::Detach(active?),
            Self::Find if s.terminal().is_some() => Cmd::Show(Overlay::Find(active?)),
            Self::Retry => s.recovery(active?, cx)?,
            _ => return None,
        })
    }
}

type Layer = BTreeMap<String, String>;

// A normal JSON map deserializer would silently discard duplicate chords.
fn layer<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Layer, D::Error> {
    struct Visitor;
    impl<'de> de::Visitor<'de> for Visitor {
        type Value = Layer;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("shortcut map")
        }
        fn visit_map<M: de::MapAccess<'de>>(self, mut access: M) -> Result<Layer, M::Error> {
            let mut map = Layer::new();
            while let Some((key, value)) = access.next_entry()? {
                if map.insert(key, value).is_some() {
                    return Err(de::Error::custom("duplicate shortcut"));
                }
            }
            Ok(map)
        }
    }
    d.deserialize_map(Visitor)
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Overrides {
    #[serde(deserialize_with = "layer")]
    global: Layer,
    #[serde(deserialize_with = "layer")]
    terminal: Layer,
}

fn normalize(mut k: Keystroke) -> Keystroke {
    k.key_char = None;
    k.modifiers.function = false;
    if k.key.len() == 1
        && let Some(i) = "~!@#$%^&*()_+{}|:\"<>?".find(&k.key)
    {
        k.key = "\u{60}1234567890-=[]\\;',./"[i..i + 1].into();
        k.modifiers.shift = true;
    }
    k
}

fn parse(key: &str) -> Result<Keystroke, String> {
    let raw =
        Keystroke::parse_with_os(key, OS).map_err(|_| "Use a shortcut like secondary-shift-k.")?;
    if raw.key_char.is_some() || raw.modifiers.function || key.len() > 48 {
        return Err("Unsupported shortcut syntax.".into());
    }
    let k = normalize(raw);
    let m = k.modifiers;
    let name = k.key.as_str();
    let function = name
        .strip_prefix('f')
        .is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)));
    let nav = matches!(
        name,
        "left" | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown"
    );
    let printable = name.len() == 1 && name.as_bytes()[0].is_ascii_graphic();
    if !(function
        || nav
        || printable
        || matches!(name, "enter" | "space" | "tab" | "backspace" | "delete"))
    {
        return Err("Use a letter, number, function key or navigation key.".into());
    }
    if !(function
        || m.platform
        || m.control && m.shift
        || m.control && matches!(name, "tab" | ",")
        || m.alt && nav)
    {
        return Err(if MAC {
            "Use ⌘, Ctrl Shift, a function key or Alt with an arrow."
        } else {
            "Use Ctrl Shift, a function key or Alt with an arrow."
        }
        .into());
    }
    if (MAC
        && m.platform
        && !m.alt
        && !m.control
        && !m.shift
        && matches!(name, "q" | "c" | "v" | "x" | "a" | "g" | "h" | "m"))
        || (MAC && m.platform && name == "g" && !m.alt && !m.control)
        || (!MAC && m.control && m.shift && !m.alt && matches!(name, "q" | "c" | "v"))
        || (if MAC { m.platform } else { m.control })
            && !m.alt
            && !m.shift
            && matches!(name, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
    {
        return Err("Reserved for the system, clipboard, search or tab selection.".into());
    }
    Ok(k)
}

#[derive(Debug)]
struct Binding {
    action: Shortcut,
    key: Keystroke,
    hint: String,
    terminal: bool,
}

#[derive(Debug)]
pub struct Keymap {
    overrides: Overrides,
    bindings: Vec<Binding>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::resolve(Overrides::default()).expect("valid built-in shortcuts")
    }
}

impl Keymap {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let overrides = serde_json::from_slice(bytes).map_err(|e| {
            format!(
                "Check keys.json at line {}, column {}.",
                e.line(),
                e.column()
            )
        })?;
        Self::resolve(overrides)
    }
    fn display(k: &Keystroke) -> String {
        if MAC {
            let hint = k.display(OS).to_string();
            return if k.key.starts_with('f') && k.key[1..].parse::<u8>().is_ok() {
                hint.replace(&k.key, &k.key.to_ascii_uppercase())
            } else {
                hint
            };
        }
        // Elsewhere keys have names, not symbols. Write them as they are
        // printed on the keyboard, and spaced as the dialogs do.
        let mut key = match k.key.as_str() {
            "pageup" => "Page Up".to_owned(),
            "pagedown" => "Page Down".to_owned(),
            key => key.to_owned(),
        };
        if let Some(first) = key.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        let m = k.modifiers;
        [
            (m.control, "Ctrl"),
            (m.alt, "Alt"),
            (m.shift, "Shift"),
            (m.platform, if cfg!(windows) { "Win" } else { "Super" }),
        ]
        .into_iter()
        .filter_map(|(held, name)| held.then_some(name))
        .chain([key.as_str()])
        .collect::<Vec<_>>()
        .join(" ")
    }
    fn resolve(overrides: Overrides) -> Result<Self, String> {
        let mut bindings: Vec<Binding> = Vec::new();
        let mut actions = HashSet::new();
        for (terminal, layer) in [(false, &overrides.global), (true, &overrides.terminal)] {
            for (raw, name) in layer {
                let key = parse(raw)?;
                let action = Shortcut::ALL
                    .iter()
                    .copied()
                    .find(|a| a.id() == name)
                    .ok_or_else(|| format!("Unknown command for {raw} in keys.json."))?;
                if !actions.insert(action) {
                    return Err(format!("{} is assigned twice.", action.label()));
                }
                bindings.push(Binding {
                    action,
                    hint: Self::display(&key),
                    key,
                    terminal,
                });
            }
        }
        for &action in Shortcut::ALL {
            if !actions.contains(&action) && !action.default_key().is_empty() {
                let key = parse(action.default_key())?;
                bindings.push(Binding {
                    action,
                    hint: Self::display(&key),
                    key,
                    terminal: false,
                });
            }
        }
        for (i, b) in bindings.iter().enumerate() {
            if let Some(other) = bindings[..i]
                .iter()
                .find(|o| o.terminal == b.terminal && o.key == b.key)
            {
                return Err(format!(
                    "{} conflicts with {} and {}.",
                    b.hint,
                    other.action.label(),
                    b.action.label()
                ));
            }
        }
        Ok(Self {
            overrides,
            bindings,
        })
    }
    pub fn lookup(&self, k: &Keystroke, terminal: bool) -> Option<Shortcut> {
        let key = normalize(k.clone());
        self.bindings
            .iter()
            .find(|b| terminal && b.terminal && b.key == key)
            .or_else(|| self.bindings.iter().find(|b| !b.terminal && b.key == key))
            .map(|b| b.action)
    }
    pub fn hint(&self, action: Shortcut) -> &str {
        self.bindings
            .iter()
            .find(|b| b.action == action)
            .map_or("", |b| &b.hint)
    }
    pub fn custom(&self, action: Shortcut) -> bool {
        self.overrides
            .global
            .values()
            .chain(self.overrides.terminal.values())
            .any(|v| v == action.id())
    }
    pub fn terminal(&self, action: Shortcut) -> bool {
        self.overrides.terminal.values().any(|v| v == action.id())
    }
    pub fn edit(&self, action: Shortcut, stroke: Option<&Keystroke>) -> Result<Self, String> {
        let mut next = self.overrides.clone();
        next.global.retain(|_, v| v != action.id());
        next.terminal.retain(|_, v| v != action.id());
        if let Some(k) = stroke {
            let raw = normalize(k.clone()).unparse(OS);
            let key = parse(&raw)?;
            let scope = self.terminal(action);
            if let Some(existing) = self
                .bindings
                .iter()
                .find(|b| b.key == key && b.terminal == scope && b.action != action)
            {
                return Err(format!(
                    "{} already uses {}.",
                    existing.action.label(),
                    existing.hint
                ));
            }
            let layer = if scope {
                &mut next.terminal
            } else {
                &mut next.global
            };
            if scope || parse(action.default_key()).ok().as_ref() != Some(&key) {
                layer.insert(raw, action.id().to_owned());
            }
        }
        Self::resolve(next)
    }
    pub fn bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(&self.overrides).unwrap()
    }
}

impl Shell {
    pub fn hint(&self, action: Shortcut) -> &str {
        let keys = &self.preferences.keys;
        let Some(binding) = keys.bindings.iter().find(|b| b.action == action) else {
            return "";
        };
        // A terminal-specific binding may shadow a global one. Don't
        // advertise a chord that will do something else at the current pane.
        if keys.lookup(&binding.key, self.terminal().is_some()) == Some(action) {
            &binding.hint
        } else {
            ""
        }
    }
}
