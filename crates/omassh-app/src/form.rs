//! Editor state is separate from saved records. The preview and Save both use
//! Catalog::resolve, and the form never copies inherited text into an override.
use crate::catalog::*;
use omassh_core::tunnel::{Forward, Tunnel, parse_endpoint};
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub enum Field {
    Name,
    Address,
    Port,
    Group,
    Tags,
    Credential,
    User,
    Key,
    Jump,
    AtLogin,
    Method,
    Password,
    TunnelHost,
    Listen,
    Destination,
}
use Field::*;

impl Field {
    pub fn label(self, kind: Kind) -> &'static str {
        match self {
            Name => "Name",
            Address => "Address",
            Port => "Port",
            Group if kind == Kind::Group => "Parent group",
            Group => "Group",
            Tags => "Tags",
            Credential => "Credential",
            User => "Username",
            Key => "Private key path",
            Jump => "Jump host",
            AtLogin => "Run at login",
            Method if kind == Kind::Tunnel => "Forwarding",
            TunnelHost => "SSH host",
            Listen => "Listen address and port",
            Destination => "Destination and port",
            Method => "Authentication",
            Password => "Password",
        }
    }

    pub fn offers_choices(self) -> bool {
        matches!(
            self,
            Group | Tags | Credential | Key | Jump | AtLogin | TunnelHost
        )
    }
}

#[derive(Default)]
pub struct Selection {
    pub anchor: usize,
    pub caret: usize,
}

impl Selection {
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub fn move_to(&mut self, index: usize, extend: bool) {
        if !extend {
            self.anchor = index;
        }
        self.caret = index;
    }
}

pub type Errors = BTreeMap<Field, &'static str>;

pub struct Editor {
    pub kind: Kind,
    pub id: Option<Id>,
    pub forward: Forward,
    pub method: crate::catalog::Method,
    pub focus: Field,
    pub selection: Selection,
    pub values: BTreeMap<Field, String>,
    pub errors: Errors,
    pub password: omassh_core::vault::Secret,
    pub save_error: Option<&'static str>,
    pub picker: Option<usize>,
    pub local_keys: Vec<String>,
    pub deleting: bool,
    pub blocked: Option<&'static str>,
}

pub fn tags(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && seen.insert(s.to_lowercase()))
        .map(str::to_owned)
        .collect()
}

pub(crate) fn valid_address(addr: &str) -> bool {
    if addr.starts_with('[') || addr.ends_with(']') {
        return addr
            .strip_prefix('[')
            .and_then(|v| v.strip_suffix(']'))
            .is_some_and(|v| v.parse::<std::net::Ipv6Addr>().is_ok());
    }
    if addr.contains(':') {
        return addr.parse::<std::net::Ipv6Addr>().is_ok();
    }
    if addr.split('.').count() == 4 && addr.bytes().all(|b| b == b'.' || b.is_ascii_digit()) {
        return addr.parse::<std::net::Ipv4Addr>().is_ok();
    }
    addr.trim_end_matches('.').split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|c| c.is_alphanumeric() || "-_".contains(c))
    }) && !addr.ends_with("..")
}

pub(crate) fn valid_jump(value: &str) -> bool {
    let addr = match value.split_once('@') {
        Some((user, addr))
            if !user.is_empty()
                && !user.starts_with('-')
                && !user.contains(char::is_whitespace) =>
        {
            addr
        }
        Some(_) => return false,
        None => value,
    };
    valid_address(addr)
        || addr.rsplit_once(':').is_some_and(|(host, port)| {
            valid_address(host) && port.parse::<u16>().is_ok_and(|p| p > 0)
        })
}

impl Editor {
    pub fn new(data: &Catalog, kind: Kind, id: Option<Id>) -> Self {
        let mut e = Self {
            kind,
            id,
            forward: Default::default(),
            method: Default::default(),
            focus: Name,
            selection: Selection::default(),
            values: BTreeMap::new(),
            errors: Errors::new(),
            password: Default::default(),
            save_error: None,
            picker: None,
            local_keys: vec![],
            deleting: false,
            blocked: None,
        };
        if let Some(id) = id {
            let (name, profile) = match kind {
                Kind::Tunnel => {
                    let t = &data.tunnels[&id];
                    e.forward = t.kind;
                    e.values
                        .insert(TunnelHost, data.hosts[&t.host].name.clone());
                    e.values.insert(Listen, t.listen_text());
                    if t.kind != Forward::Dynamic {
                        e.values.insert(Destination, t.destination());
                    }
                    e.focus_on(Listen);
                    return e;
                }
                Kind::Host => {
                    let h = &data.hosts[&id];
                    e.values.insert(Address, h.addr.clone());
                    if let Some(port) = h.port {
                        e.values.insert(Port, port.to_string());
                    }
                    e.values.insert(Tags, h.tags.join(", "));
                    (&h.name, Some(&h.profile))
                }
                Kind::Group => {
                    let g = &data.groups[&id];
                    (&g.name, Some(&g.profile))
                }
                Kind::Credential => {
                    let c = &data.credentials[&id];
                    e.method = c.method;
                    e.values.insert(User, c.user.clone());
                    e.values.insert(Key, c.key.clone());
                    (&c.name, None)
                }
            };
            e.values.insert(Name, name.clone());
            if let Some(p) = profile {
                e.values.insert(User, p.user.clone());
                e.values.insert(Key, p.key.clone());
                e.values.insert(Jump, p.jump.clone());
                if let Some(id) = p.group {
                    e.values.insert(Group, data.groups[&id].name.clone());
                }
                if let Some(id) = p.credential {
                    e.values
                        .insert(Credential, data.credentials[&id].name.clone());
                }
                if let Some(s) = p.at_login.and_then(|id| data.snippets.get(&id)) {
                    e.values.insert(AtLogin, s.name.clone());
                }
            }
        }
        e.focus_on(if kind == Kind::Tunnel {
            TunnelHost
        } else {
            Name
        });
        e
    }

    pub fn rows(&self) -> &'static [&'static [Field]] {
        match self.kind {
            Kind::Tunnel if self.forward == Forward::Dynamic => {
                &[&[TunnelHost], &[Method], &[Listen]]
            }
            Kind::Tunnel => &[&[TunnelHost], &[Method], &[Listen], &[Destination]],
            Kind::Host => &[
                &[Name],
                &[Address, Port],
                &[Group, Tags],
                &[Credential, User],
                &[Key],
                &[Jump, AtLogin],
            ],
            Kind::Group => &[
                &[Name],
                &[Group],
                &[Credential, User],
                &[Key],
                &[Jump, AtLogin],
            ],
            Kind::Credential => match self.method {
                crate::catalog::Method::Key => &[&[Name], &[Method], &[User], &[Key]],
                crate::catalog::Method::Agent => &[&[Name], &[Method], &[User]],
                crate::catalog::Method::Password => &[&[Name], &[Method], &[User], &[Password]],
            },
        }
    }

    pub fn fields(&self) -> impl Iterator<Item = Field> {
        self.rows().iter().flat_map(|r| r.iter().copied())
    }

    pub fn text(&self, f: Field) -> &str {
        self.values.get(&f).map(String::as_str).unwrap_or("")
    }

    pub fn value(&self, f: Field) -> &str {
        self.text(f).trim()
    }

    pub fn focus_on(&mut self, f: Field) {
        self.focus = f;
        self.picker = None;
        self.selection.move_to(self.text(f).len(), false);
    }

    pub fn advance(&mut self, back: bool) {
        let fields: Vec<_> = self.fields().collect();
        let i = fields.iter().position(|f| *f == self.focus).unwrap();
        self.focus_on(fields[crate::workspace::wrap(i, fields.len(), back)]);
    }

    pub fn set_method(&mut self, method: crate::catalog::Method) {
        if self.method != method {
            self.method = method;
            self.values.remove(&Password);
            self.password = Default::default();
            self.errors.retain(|f, _| *f == Name);
        }
        self.focus_on(Method);
    }

    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        let f = self.focus;
        self.save_error = None;
        // All UI offsets address the mask. Only this buffer ever contains
        // the actual characters, including for selection and IME replacement.
        let inserted = if f == Password {
            let offset = |i: usize| {
                self.password
                    .char_indices()
                    .nth(i / '•'.len_utf8())
                    .map_or(self.password.len(), |(i, _)| i)
            };
            let (start, end) = (offset(range.start), offset(range.end));
            let mut next =
                zeroize::Zeroizing::new(String::with_capacity(self.password.len() + text.len()));
            next.push_str(&self.password[..start]);
            next.push_str(text);
            next.push_str(&self.password[end..]);
            self.password = next;
            "•".repeat(text.chars().count())
        } else {
            text.to_owned()
        };
        let caret = range.start + inserted.len();
        self.values
            .entry(f)
            .or_default()
            .replace_range(range, &inserted);
        self.selection.move_to(caret, false);
        self.picker = None;
    }

    pub fn step(&self, left: bool, edge: bool) -> usize {
        let text = self.text(self.focus);
        let pos = self.selection.caret;
        if edge {
            if left { 0 } else { text.len() }
        } else if left {
            text[..pos]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        } else {
            pos + text[pos..].graphemes(true).next().map_or(0, str::len)
        }
    }

    pub fn choices(&self, data: &Catalog) -> Vec<String> {
        let mut items: Vec<_> = match self.focus {
            Group => data
                .groups
                .iter()
                .filter(|(id, _)| {
                    self.kind != Kind::Group
                        || !data.ancestors(Some(**id)).any(|g| Some(g) == self.id)
                })
                .map(|(_, g)| g.name.clone())
                .collect(),
            Credential => data.credentials.values().map(|c| c.name.clone()).collect(),
            AtLogin => data.snippets.values().map(|s| s.name.clone()).collect(),
            TunnelHost => data.hosts.values().map(|h| h.name.clone()).collect(),
            Jump => data
                .hosts
                .iter()
                .filter(|(id, _)| Some(**id) != self.id)
                .map(|(_, h)| h.name.clone())
                .collect(),
            Key => data
                .profiles()
                .map(|p| &p.key)
                .chain(data.credentials.values().map(|c| &c.key))
                .chain(self.local_keys.iter())
                .filter(|v| !v.is_empty())
                .cloned()
                .collect(),
            Tags => data
                .hosts
                .values()
                .flat_map(|h| h.tags.iter().cloned())
                .collect(),
            _ => vec![],
        };
        if self.focus == Key {
            items.sort();
            items.dedup();
        } else {
            items.sort_by_key(|v| v.to_lowercase());
            items.dedup_by(|a, b| same(a, b));
        }
        if self.focus != Tags {
            items.push(String::new());
        }
        items
    }

    pub fn choose(&mut self, data: &Catalog, index: usize) {
        let Some(mut item) = self.choices(data).into_iter().nth(index) else {
            return;
        };
        if self.focus == Tags {
            let mut selected = tags(self.text(Tags));
            if selected.iter().any(|tag| same(tag, &item)) {
                selected.retain(|tag| !same(tag, &item));
            } else {
                selected.push(item);
            }
            item = selected.join(", ");
        }
        self.save_error = None;
        self.values.insert(self.focus, item);
        self.focus_on(self.focus);
        if self.focus == Tags {
            self.picker = Some(index);
        }
    }

    pub fn profile(&self, data: &Catalog) -> Profile {
        Profile {
            group: data.named(Kind::Group, self.value(Group)),
            credential: data.named(Kind::Credential, self.value(Credential)),
            user: self.value(User).into(),
            key: self.value(Key).into(),
            jump: self.value(Jump).into(),
            at_login: data.snippet_named(self.value(AtLogin)),
        }
    }

    pub fn tunnel(&self, data: &Catalog) -> Result<Tunnel, Errors> {
        let mut errors = Errors::new();
        let host = data.named(Kind::Host, self.value(TunnelHost));
        if host.is_none() {
            errors.insert(TunnelHost, "Choose a saved SSH host.");
        }
        let listen = parse_endpoint(self.value(Listen), true);
        if listen.is_none() {
            errors.insert(Listen, "Use a port from 1–65535 or an IP and port.");
        }
        let target = if self.forward == Forward::Dynamic {
            Some((String::new(), 0))
        } else {
            parse_endpoint(self.value(Destination), false)
        };
        if target.is_none() {
            errors.insert(Destination, "Use host:port or [IPv6]:port.");
        }
        let (Some(host), Some((listen, listen_port)), Some((dest, dest_port))) =
            (host, listen, target)
        else {
            return Err(errors);
        };
        let rule = Tunnel {
            host,
            kind: self.forward,
            listen,
            listen_port,
            dest,
            dest_port,
        };
        if data
            .tunnels
            .iter()
            .any(|(id, t)| Some(*id) != self.id && t == &rule)
        {
            errors.insert(Listen, "This tunnel already exists.");
            return Err(errors);
        }
        Ok(rule)
    }

    pub fn existing_password(&self, data: &Catalog) -> bool {
        self.kind == Kind::Credential
            && self
                .id
                .is_some_and(|id| data.credentials[&id].method == crate::catalog::Method::Password)
    }

    // Build the exact candidate before committing. A failed validation must
    // never leave a stray auto-created group or partially rewired jump route.
    pub fn candidate(&self, data: &Catalog) -> Result<(Catalog, Id), Errors> {
        if self.kind == Kind::Tunnel {
            let rule = self.tunnel(data)?;
            let mut next = data.clone();
            let id = self.id.unwrap_or_else(|| next.allocate());
            next.tunnels.insert(id, rule);
            return Ok((next, id));
        }
        let mut errors = Errors::new();
        let name = self.value(Name);
        if name.is_empty() {
            errors.insert(Name, "Enter a name.");
        } else if data
            .named(self.kind, name)
            .is_some_and(|id| Some(id) != self.id)
        {
            errors.insert(Name, "This name is already in use.");
        }
        let mut p = self.profile(data);
        if !p.user.is_empty()
            && (p.user.starts_with('-')
                || p.user.contains(char::is_whitespace)
                || p.user.contains('@'))
        {
            errors.insert(User, "Enter a username without a host.");
        }
        if self.kind == Kind::Credential {
            use crate::catalog::Method as Auth;
            if self.method != Auth::Key && p.user.is_empty() {
                errors.insert(User, "Enter a username.");
            }
            if self.method == Auth::Key && p.key.is_empty() {
                errors.insert(Key, "Enter a private key path.");
            }
            if self.method == Auth::Password
                && self.text(Password).is_empty()
                && !self.existing_password(data)
            {
                errors.insert(
                    Password,
                    "Enter a password to store in the system keychain.",
                );
            }
        } else {
            if !self.value(Credential).is_empty() && p.credential.is_none() {
                errors.insert(Credential, "Choose an existing credential.");
            }
            if self.kind == Kind::Group {
                if !self.value(Group).is_empty() && p.group.is_none() {
                    errors.insert(Group, "Choose an existing parent group.");
                } else if data.ancestors(p.group).any(|g| Some(g) == self.id) {
                    errors.insert(Group, "Choose a parent outside this group.");
                }
            }
            if !p.jump.is_empty()
                && data.named(Kind::Host, &p.jump).is_none()
                && !valid_jump(&p.jump)
            {
                errors.insert(Jump, "Use a saved host or user@host with an optional port.");
            }
            if !self.value(AtLogin).is_empty() && p.at_login.is_none() {
                errors.insert(AtLogin, "Choose a saved snippet.");
            }
        }
        if (self.kind != Kind::Credential || self.method == crate::catalog::Method::Key)
            && (p.key.starts_with('-')
                || p.key.ends_with(".pub")
                || p.key.contains("PRIVATE KEY-----"))
        {
            errors.insert(Key, "Enter a private key file path.");
        }
        let port = self.value(Port).parse::<u16>().ok().filter(|p| *p > 0);
        if self.kind == Kind::Host {
            if !valid_address(self.value(Address)) {
                errors.insert(Address, "Enter a hostname or IP address.");
            }
            if !self.value(Port).is_empty()
                && (port.is_none() || !self.value(Port).bytes().all(|b| b.is_ascii_digit()))
            {
                errors.insert(Port, "Use 1–65535.");
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        let mut next = data.clone();
        let id = self.id.unwrap_or_else(|| next.allocate());
        match self.kind {
            Kind::Tunnel => unreachable!(),
            Kind::Host => {
                if p.group.is_none() && !self.value(Group).is_empty() {
                    let group = next.allocate();
                    next.groups.insert(
                        group,
                        crate::catalog::Group {
                            name: self.value(Group).into(),
                            ..Default::default()
                        },
                    );
                    p.group = Some(group);
                }
                next.put_host(
                    id,
                    Host {
                        name: name.into(),
                        addr: self.value(Address).into(),
                        port,
                        tags: tags(self.text(Tags)),
                        profile: p,
                    },
                );
            }
            Kind::Group => {
                next.groups.insert(
                    id,
                    crate::catalog::Group {
                        name: name.into(),
                        profile: p,
                    },
                );
            }
            Kind::Credential => {
                next.credentials.insert(
                    id,
                    crate::catalog::Credential {
                        name: name.into(),
                        user: p.user,
                        method: self.method,
                        secret: if self.method == crate::catalog::Method::Password {
                            data.credentials.get(&id).and_then(|c| c.secret.clone())
                        } else {
                            None
                        },
                        key: if self.method == crate::catalog::Method::Key {
                            p.key
                        } else {
                            String::new()
                        },
                    },
                );
            }
        }
        if let Err(error) = next.check_routes() {
            errors.insert(Jump, error);
            return Err(errors);
        }
        Ok((next, id))
    }
}
