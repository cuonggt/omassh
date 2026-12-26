//! Relationships use stable IDs. Only the editable jump destination can also be
//! a literal SSH destination, so a rename has to follow those references too.
use crate::vault::Reference;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub type Id = usize;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Host,
    Group,
    Credential,
    Tunnel,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Group => "group",
            Self::Credential => "credential",
            Self::Tunnel => "tunnel",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    #[default]
    Key,
    Agent,
    Password,
}

impl Method {
    pub const ALL: [Self; 3] = [Self::Key, Self::Agent, Self::Password];
    pub fn label(self) -> &'static str {
        match self {
            Self::Key => "Private key",
            Self::Agent => "SSH agent",
            Self::Password => "Password",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Credential {
    pub secret: Option<Reference>,
    pub name: String,
    pub method: Method,
    pub user: String,
    pub key: String,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub group: Option<Id>,
    pub credential: Option<Id>,
    pub user: String,
    pub key: String,
    pub jump: String,
    /// The snippet for the first prompt of a new session. Left out when there
    /// is none, because earlier builds refuse a record with a field they do
    /// not know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_login: Option<Id>,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub name: String,
    pub profile: Profile,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Host {
    pub name: String,
    pub addr: String,
    pub port: Option<u16>,
    pub tags: Vec<String>,
    pub profile: Profile,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Snippet {
    pub name: String,
    pub script: String,
}

impl Snippet {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.name.trim().is_empty()
            || self.name.contains(char::is_control)
            || self.name.len() > 512
        {
            return Err("Enter a single-line name up to 512 bytes.");
        }
        if self.script.trim().is_empty() {
            return Err("Enter a script.");
        }
        if self.script.len() > 1024 * 1024 {
            return Err("Keep scripts under 1 MiB.");
        }
        if self.script.contains("PRIVATE KEY-----") {
            return Err("Keep private keys out of snippets.");
        }
        if self.script.replace("\r\n", "\n").chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\t'))
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        }) {
            return Err("Remove control characters from the script.");
        }
        Ok(())
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    pub hosts: BTreeMap<Id, Host>,
    pub snippets: BTreeMap<Id, Snippet>,
    pub tunnels: BTreeMap<Id, crate::tunnel::Tunnel>,
    pub groups: BTreeMap<Id, Group>,
    pub credentials: BTreeMap<Id, Credential>,
    pub(crate) next: Id,
}

#[derive(Default, Debug, PartialEq)]
pub struct Value {
    pub text: String,
    pub from: Option<String>,
}

impl Value {
    fn fill(&mut self, text: &str, source: Option<&str>) {
        if self.text.is_empty() && !text.is_empty() {
            self.text = text.into();
            self.from = source.map(str::to_owned);
        }
    }
}

#[derive(Default)]
pub struct Resolved {
    pub user: Value,
    pub key: Value,
    pub jump: Value,
    pub credential: Value,
    pub at_login: Value,
    pub snippet: Option<Id>,
    pub method: Option<Method>,
    pub secret: Option<Reference>,
}

// New sessions take a snapshot so saving a profile never rewrites who is
// logged in, even if a detached session is brought back later.
#[derive(Clone, Serialize, Deserialize)]
pub struct Connection {
    pub name: String,
    pub addr: String,
    pub user: String,
    pub jump: String,
}

pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl Catalog {
    pub fn allocate(&mut self) -> Id {
        let id = self.next;
        self.next += 1;
        id
    }

    pub fn named(&self, kind: Kind, name: &str) -> Option<Id> {
        macro_rules! find {
            ($map:expr) => {
                $map.iter()
                    .find(|(_, x)| same(&x.name, name))
                    .map(|(&id, _)| id)
            };
        }
        match kind {
            Kind::Host => find!(self.hosts),
            Kind::Group => find!(self.groups),
            Kind::Credential => find!(self.credentials),
            Kind::Tunnel => None,
        }
    }

    pub fn snippet_named(&self, name: &str) -> Option<Id> {
        self.snippets
            .iter()
            .find(|(_, s)| same(s.name.trim(), name))
            .map(|(&id, _)| id)
    }

    /// Whatever ran it at login goes on without it, the way deleting a
    /// credential clears its assignments.
    pub fn remove_snippet(&mut self, id: Id) {
        self.snippets.remove(&id);
        for p in self.profiles_mut().filter(|p| p.at_login == Some(id)) {
            p.at_login = None;
        }
    }

    pub fn ancestors(&self, mut group: Option<Id>) -> impl Iterator<Item = Id> + '_ {
        let mut seen = HashSet::new();
        std::iter::from_fn(move || {
            let id = group?;
            if !seen.insert(id) {
                return None;
            }
            group = self.groups.get(&id)?.profile.group;
            Some(id)
        })
    }

    pub fn path(&self, group: Option<Id>) -> String {
        let mut names: Vec<_> = self
            .ancestors(group)
            .map(|id| self.groups[&id].name.as_str())
            .collect();
        names.reverse();
        names.join(" / ")
    }

    pub fn resolve(&self, profile: &Profile) -> Resolved {
        let mut out = Resolved::default();
        let inherited = self.ancestors(profile.group).map(|id| {
            let group = &self.groups[&id];
            (&group.profile, Some(group.name.as_str()))
        });
        for (p, source) in std::iter::once((profile, None)).chain(inherited) {
            out.user.fill(&p.user, source);
            out.key.fill(&p.key, source);
            out.jump.fill(&p.jump, source);
            if out.snippet.is_none()
                && let Some((id, s)) = p
                    .at_login
                    .and_then(|id| Some((id, self.snippets.get(&id)?)))
            {
                out.at_login.fill(&s.name, source);
                out.snippet = Some(id);
            }
            if let Some(c) = p.credential.and_then(|id| self.credentials.get(&id)) {
                out.credential.fill(&c.name, source);
                if out.method.is_none() {
                    out.method = Some(c.method);
                    out.secret = c.secret.clone();
                }
                out.user.fill(&c.user, Some(&c.name));
                out.key.fill(&c.key, Some(&c.name));
            }
        }
        out
    }

    pub fn connect(&self, id: Id) -> Connection {
        let h = &self.hosts[&id];
        let resolved = self.resolve(&h.profile);
        Connection {
            name: h.name.clone(),
            addr: match h.port {
                Some(port) if h.addr.contains(':') && !h.addr.starts_with('[') => {
                    format!("[{}]:{port}", h.addr)
                }
                Some(port) => format!("{}:{port}", h.addr),
                None => h.addr.clone(),
            },
            user: if resolved.user.text.is_empty() {
                "demo".into()
            } else {
                resolved.user.text
            },
            jump: resolved.jump.text,
        }
    }

    pub fn host_count(&self, group: Id) -> usize {
        self.hosts
            .values()
            .filter(|h| self.ancestors(h.profile.group).any(|g| g == group))
            .count()
    }

    pub fn profiles(&self) -> impl Iterator<Item = &Profile> {
        self.hosts
            .values()
            .map(|h| &h.profile)
            .chain(self.groups.values().map(|g| &g.profile))
    }

    fn profiles_mut(&mut self) -> impl Iterator<Item = &mut Profile> {
        self.hosts
            .values_mut()
            .map(|h| &mut h.profile)
            .chain(self.groups.values_mut().map(|g| &mut g.profile))
    }

    pub fn put_host(&mut self, id: Id, host: Host) {
        if let Some(old) = self.hosts.get(&id).map(|h| h.name.clone())
            && old != host.name
        {
            for p in self.profiles_mut().filter(|p| same(&p.jump, &old)) {
                p.jump.clone_from(&host.name);
            }
        }
        self.hosts.insert(id, host);
    }

    // Check the whole proposed graph. Editing a parent can introduce a loop
    // in a host whose own jump field is blank.
    pub fn check_routes(&self) -> Result<(), &'static str> {
        let names: BTreeMap<_, _> = self
            .hosts
            .iter()
            .map(|(&id, h)| (h.name.to_lowercase(), id))
            .collect();
        let links: BTreeMap<_, _> = self
            .hosts
            .iter()
            .map(|(&id, h)| {
                let jump = self.resolve(&h.profile).jump.text;
                (id, names.get(&jump.to_lowercase()).copied())
            })
            .collect();
        for &id in self.hosts.keys() {
            let mut seen = HashSet::from([id]);
            let mut next = links[&id];
            while let Some(hop) = next {
                if !seen.insert(hop) {
                    return Err("Choose a route without a jump loop.");
                }
                if seen.len() > 9 {
                    return Err("Use at most eight jump hosts.");
                }
                next = links[&hop];
            }
        }
        Ok(())
    }

    pub fn remove(&mut self, kind: Kind, id: Id) -> Result<(), &'static str> {
        match kind {
            Kind::Tunnel => {
                self.tunnels.remove(&id);
            }
            Kind::Host => {
                if self.tunnels.values().any(|t| t.host == id) {
                    return Err("Remove this host’s tunnel rules first.");
                }
                if self
                    .profiles()
                    .any(|p| same(&p.jump, &self.hosts[&id].name))
                {
                    return Err("Remove this host from jump routes first.");
                }
                self.hosts.remove(&id);
            }
            Kind::Group => {
                let parent = self.groups.remove(&id).unwrap().profile.group;
                for p in self.profiles_mut().filter(|p| p.group == Some(id)) {
                    p.group = parent;
                }
            }
            Kind::Credential => {
                self.credentials.remove(&id);
                for p in self.profiles_mut().filter(|p| p.credential == Some(id)) {
                    p.credential = None;
                }
            }
        }
        self.check_routes()
    }
}
