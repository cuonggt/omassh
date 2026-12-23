//! The machines an OpenSSH client config names, for the import screen.
//!
//! ssh picks a host's settings by the name on its command line. An imported
//! host keeps its config name as its address, so ssh goes on applying them.
//! What is worked out here only helps someone choose what to import. It decides
//! nothing about a connection, and it never runs a command.
use crate::tunnel::pair;
use glob::{MatchOptions, Pattern, glob_with};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

const MISSING: &str = "No SSH config yet. You can still add hosts by hand.";
const UNREADABLE: &str = "Cannot read the SSH config. Check its permissions.";
const INCLUDED: &str = "Cannot read a file the SSH config includes. Check its permissions.";
const NESTED: &str = "The SSH config includes files too many levels deep. Check its Include lines.";

/// Where ssh gives up too. A file that includes itself always gets here.
const DEPTH: usize = 16;

/// How ssh reaches the host, as far as the config says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Route {
    #[default]
    Direct,
    Jump(String),
    /// A program only ssh knows how to run.
    Command,
}

/// One name from a `Host` line, and where it leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alias {
    pub name: String,
    /// Empty where the config leaves it to ssh.
    pub user: String,
    pub host: String,
    /// Left out for 22, which ssh uses anyway.
    pub port: Option<u16>,
    pub route: Route,
}

impl Alias {
    pub fn destination(&self) -> String {
        let place = match self.port {
            Some(port) => pair(&self.host, port),
            None => self.host.clone(),
        };
        if self.user.is_empty() {
            place
        } else {
            format!("{}@{place}", self.user)
        }
    }
}

/// Every machine the config names, in the order it names them. `home` is what
/// `~` stands for in an `Include`.
pub fn read(path: &Path, home: Option<&Path>) -> Result<Vec<Alias>, &'static str> {
    let text = fs::read(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => MISSING,
        _ => UNREADABLE,
    })?;
    let folder = path.parent().unwrap_or(Path::new(""));
    let lines = Reader { folder, home }.parse(&text, 0)?;
    let mut names = Vec::new();
    machines(&lines, &mut names);
    let mut seen = HashSet::new();
    Ok(names
        .into_iter()
        .filter(|name| seen.insert(*name))
        .filter_map(|name| Settings::of(name, &lines))
        .collect())
}

enum Key {
    HostName,
    User,
    Port,
    Jump,
    Command,
}

enum Line {
    Host(Vec<String>),
    Match(Vec<String>),
    /// One included file. Its last block ends where the file does.
    Include(Vec<Line>),
    Set(Key, String),
}

struct Reader<'a> {
    folder: &'a Path,
    home: Option<&'a Path>,
}

impl Reader<'_> {
    fn parse(&self, text: &[u8], depth: usize) -> Result<Vec<Line>, &'static str> {
        let mut lines = Vec::new();
        for line in String::from_utf8_lossy(text).lines() {
            let Some((name, value)) = keyword(line.trim()) else {
                continue;
            };
            let key = match name.as_str() {
                "host" => {
                    lines.push(Line::Host(words(value)));
                    continue;
                }
                "match" => {
                    lines.push(Line::Match(words(value)));
                    continue;
                }
                "include" => {
                    for file in words(value).iter().flat_map(|name| self.files(name)) {
                        if depth == DEPTH {
                            return Err(NESTED);
                        }
                        match fs::read(file) {
                            Ok(text) => lines.push(Line::Include(self.parse(&text, depth + 1)?)),
                            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                            Err(_) => return Err(INCLUDED),
                        }
                    }
                    continue;
                }
                "hostname" => Key::HostName,
                "user" => Key::User,
                "port" => Key::Port,
                "proxyjump" => Key::Jump,
                // The rest of this line is a command, quotes and all.
                "proxycommand" => {
                    lines.push(Line::Set(Key::Command, value.into()));
                    continue;
                }
                _ => continue,
            };
            if let Some(value) = words(value).into_iter().next() {
                lines.push(Line::Set(key, value));
            }
        }
        Ok(lines)
    }

    /// A relative path starts from the config's own folder, as it does for ssh
    /// in `~/.ssh`. A `*` passes over hidden files, and a folder is no config.
    fn files(&self, name: &str) -> Vec<PathBuf> {
        let within = |folder: &Path, rest: &str| {
            format!("{}/{rest}", Pattern::escape(&folder.to_string_lossy()))
        };
        let below_home = name
            .strip_prefix("~/")
            .or_else(|| name.strip_prefix(r"~\").filter(|_| cfg!(windows)));
        let pattern = match (below_home, self.home) {
            (Some(rest), Some(home)) => within(home, rest),
            _ if Path::new(name).is_absolute() => name.into(),
            _ => within(self.folder, name),
        };
        let options = MatchOptions {
            case_sensitive: true,
            require_literal_separator: true,
            require_literal_leading_dot: true,
        };
        glob_with(&pattern, options)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|file| !file.is_dir())
            .collect()
    }
}

/// `Port 22`, `Port=22` and `port = 22` are the same setting.
fn keyword(line: &str) -> Option<(String, &str)> {
    let (name, rest) = line.split_at(line.find([' ', '\t', '='])?);
    let rest = rest.trim_start();
    let value = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    (!name.starts_with('#') && !value.is_empty()).then(|| (name.to_ascii_lowercase(), value))
}

/// The arguments on a line, split the way ssh splits them. A word that starts
/// with `#` begins a comment. An unclosed quote gives nothing, since ssh
/// refuses the line.
fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
        if matches!(chars.peek(), None | Some('#')) {
            return words;
        }
        let mut word = String::new();
        let mut quote = None;
        while let Some(c) = chars.next() {
            match c {
                '\\' => word.push(
                    chars
                        .next_if(|n| matches!(n, '\'' | '"' | '\\') || *n == ' ' && quote.is_none())
                        .unwrap_or(c),
                ),
                ' ' | '\t' if quote.is_none() => break,
                '\'' | '"' if quote.is_none() => quote = Some(c),
                _ if quote == Some(c) => quote = None,
                _ => word.push(c),
            }
        }
        if quote.is_some() {
            return Vec::new();
        }
        words.push(word);
    }
}

/// A pattern covers machines. Only a plain name is one.
fn machines<'a>(lines: &'a [Line], names: &mut Vec<&'a str>) {
    for line in lines {
        match line {
            Line::Host(patterns) => names.extend(
                patterns
                    .iter()
                    .map(String::as_str)
                    .filter(|p| !p.is_empty() && !p.starts_with('!') && !p.contains(['*', '?'])),
            ),
            Line::Include(lines) => machines(lines, names),
            _ => (),
        }
    }
}

/// ssh keeps the first value it meets for each of these.
#[derive(Default)]
struct Settings {
    named: bool,
    user: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    jump: Option<String>,
    command: Option<String>,
}

fn none(value: &str) -> bool {
    value.eq_ignore_ascii_case("none")
}

impl Settings {
    /// Nothing for a name no block applies to. An `Include` below a `Host`
    /// line is read for that host alone, so ssh never matches the names in it.
    fn of(name: &str, lines: &[Line]) -> Option<Alias> {
        let mut found = Self::default();
        found.apply(lines, name, true);
        let given = |value: Option<String>| value.filter(|v| !none(v));
        found.named.then(|| Alias {
            name: name.into(),
            host: found.target(name),
            user: found.user.unwrap_or_default(),
            port: found.port.filter(|port| *port != 22),
            route: match (given(found.jump), given(found.command)) {
                (Some(jump), _) => Route::Jump(jump),
                (_, Some(_)) => Route::Command,
                _ => Route::Direct,
            },
        })
    }

    fn apply(&mut self, lines: &[Line], name: &str, applies: bool) {
        let mut active = applies;
        for line in lines {
            match line {
                Line::Host(patterns) => {
                    active = applies && host_line(patterns, name);
                    self.named |= active && patterns.iter().any(|p| p == name);
                }
                Line::Match(criteria) => active = applies && self.matches(criteria, name),
                Line::Include(lines) => self.apply(lines, name, active),
                Line::Set(key, value) if active => self.set(key, value),
                Line::Set(..) => (),
            }
        }
    }

    fn set(&mut self, key: &Key, value: &str) {
        let setting = match key {
            Key::User => &mut self.user,
            Key::HostName => &mut self.host,
            Key::Port => {
                self.port = self.port.or(value.parse().ok().filter(|p| *p > 0));
                return;
            }
            // Whichever comes first rules out the other, except that a jump of
            // none leaves a later command standing.
            Key::Jump if self.command.is_none() => &mut self.jump,
            Key::Command if self.jump.as_deref().is_none_or(none) => &mut self.command,
            Key::Jump | Key::Command => return,
        };
        setting.get_or_insert_with(|| value.into());
    }

    /// The address so far. `%h` in a `HostName` is the name itself, so one
    /// block can serve many machines.
    fn target(&self, name: &str) -> String {
        match &self.host {
            Some(host) => host
                .split("%%")
                .map(|part| part.replace("%h", name))
                .collect::<Vec<_>>()
                .join("%"),
            None => name.into(),
        }
    }

    /// Only the names can be answered from here. `exec`, `user` and the rest
    /// depend on the moment ssh connects, so a block that asks about one is
    /// passed over. ssh still applies it whenever it holds.
    fn matches(&self, criteria: &[String], name: &str) -> bool {
        let mut rest = criteria.iter().map(String::as_str);
        while let Some(word) = rest.next() {
            let (key, value) = match word.split_once('=') {
                Some((key, value)) => (key, Some(value)),
                None => (word, None),
            };
            let key = key.to_ascii_lowercase();
            let subject = match key.trim_start_matches('!') {
                "all" => return key == "all" && criteria.len() == 1,
                "host" => self.target(name),
                "originalhost" => name.into(),
                _ => return false,
            };
            let Some(list) = value.or_else(|| rest.next()) else {
                return false;
            };
            if listed(list, &subject) == key.starts_with('!') {
                return false;
            }
        }
        !criteria.is_empty()
    }
}

/// `Host` compares names exactly, and one `!` match rules out the whole line.
fn host_line(patterns: &[String], name: &str) -> bool {
    let mut found = false;
    for pattern in patterns {
        match pattern.strip_prefix('!') {
            Some(pattern) if wildcard(pattern, name) => return false,
            Some(_) => (),
            None => found |= wildcard(pattern, name),
        }
    }
    found
}

/// `Match` takes one comma-separated list, and ignores case.
fn listed(list: &str, name: &str) -> bool {
    let patterns: Vec<_> = list.to_lowercase().split(',').map(str::to_owned).collect();
    host_line(&patterns, &name.to_lowercase())
}

fn wildcard(pattern: &str, name: &str) -> bool {
    let (pattern, name) = (pattern.as_bytes(), name.as_bytes());
    let (mut p, mut n) = (0, 0);
    let mut star = None;
    while n < name.len() {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(c) if *c == b'?' || *c == name[n] => {
                p += 1;
                n += 1;
            }
            // Give the last star one more letter and try again from there.
            _ => match &mut star {
                Some((at, taken)) => {
                    *taken += 1;
                    (p, n) = (*at + 1, *taken);
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == b'*')
}
