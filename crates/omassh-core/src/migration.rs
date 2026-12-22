//! Preview and commit use the same in-memory snapshot. The CLI can continue
//! writing immediately after the short read-only bbolt transaction finishes.
use crate::{catalog::*, vault::Reference};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    process::{Command, Stdio},
};

#[derive(Deserialize)]
struct Snapshot {
    version: u32,
    hosts: Vec<Record>,
    groups: Vec<Record>,
    credentials: Vec<Record>,
    forwards: usize,
    #[serde(default)]
    tunnels: Vec<serde_json::Value>,
    snippets: usize,
    scripts: Option<Vec<LegacySnippet>>,
    history: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    id: String,
    name: String,
    #[serde(default)]
    addr: String,
    #[serde(default)]
    port: u16,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    user: String,
    #[serde(default)]
    identity: String,
    #[serde(default)]
    proxy_jump: String,
    #[serde(default)]
    group_id: String,
    #[serde(default)]
    parent_id: String,
    #[serde(default)]
    credential_id: String,
    kind: Option<Method>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacySnippet {
    id: String,
    name: String,
    script: String,
}

#[derive(Deserialize)]
struct LegacyTunnel {
    id: String,
    host_id: String,
    kind: crate::tunnel::Forward,
    #[serde(default)]
    listen: String,
    listen_port: u16,
    #[serde(default)]
    dest: String,
    #[serde(default)]
    dest_port: u16,
}

pub struct Preview {
    pub snippets: usize,
    pub available_snippets: usize,
    pub tunnels: usize,
    pub additions: [usize; 3],
    pub skipped: usize,
    pub remaining: usize,
    pub missing: Vec<String>,
    pub conflicts: Vec<String>,
    pub candidate: Option<Catalog>,
}

const INVALID: &str = "Choose a readable Omassh database with valid hosts and groups.";
const LINKS: &str = "A linked record is missing. Check the original groups and credentials.";
const HELPER: &str = "The import helper is missing. Reinstall Omassh Desktop.";

pub fn read(
    helper: &Path,
    file: &Path,
    base: &Catalog,
    home: Option<&Path>,
) -> Result<Preview, &'static str> {
    read_with_snippets(helper, file, base, home, false)
}

pub fn read_with_snippets(
    helper: &Path,
    file: &Path,
    base: &Catalog,
    home: Option<&Path>,
    include: bool,
) -> Result<Preview, &'static str> {
    let mut command = Command::new(helper);
    command.arg(file);
    if include {
        command.arg("--include-snippets");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let out = command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| HELPER)?;
    match out.status.code() {
        Some(0) => {
            let bytes = zeroize::Zeroizing::new(out.stdout);
            let source: Snapshot = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            if include != source.scripts.is_some() {
                return Err(HELPER);
            }
            prepare(source, base, home)
        }
        Some(3) => Err("Omassh is writing this database. Try again in a moment."),
        Some(4) => Err("Reading timed out. Try a local copy of the database."),
        _ => Err(INVALID),
    }
}

pub fn preview(json: &[u8], base: &Catalog, home: Option<&Path>) -> Result<Preview, &'static str> {
    let source: Snapshot = serde_json::from_slice(json).map_err(|_| INVALID)?;
    prepare(source, base, home)
}

fn prepare(source: Snapshot, base: &Catalog, home: Option<&Path>) -> Result<Preview, &'static str> {
    if source.version != 1 {
        return Err("Update Omassh to read this import format.");
    }
    let mut plan = Preview {
        additions: [0; 3],
        snippets: 0,
        available_snippets: source.snippets,
        tunnels: 0,
        skipped: 0,
        remaining: source
            .forwards
            .saturating_add(source.snippets)
            .saturating_add(source.history),
        missing: vec![],
        conflicts: vec![],
        candidate: None,
    };
    let mut data = base.clone();
    let mut seen = HashSet::new();
    let mut new = vec![];
    let mut key_paths = HashSet::new();
    let mut jumps = HashMap::new();
    let key = |kind: Kind, id: &str| format!("{}:{id}", kind.label());
    // Allocate all IDs before resolving links. bbolt iterates by random ID,
    // so a group's parent can easily be the last record in the file.
    for (index, (kind, entries)) in [
        (Kind::Host, source.hosts),
        (Kind::Group, source.groups),
        (Kind::Credential, source.credentials),
    ]
    .into_iter()
    .enumerate()
    {
        let mut names = HashSet::new();
        for record in entries {
            let token = key(kind, &record.id);
            if record.id.is_empty() || !seen.insert(token.clone()) {
                return Err(INVALID);
            }
            let name = record.name.to_lowercase();
            if !names.insert(name.clone()) {
                plan.conflicts.push(record.name.clone());
            }
            let id = if let Some(id) = base.imported.get(&token) {
                plan.skipped += 1;
                *id
            } else {
                // A new host with the name of a literal jump destination
                // would silently change how an existing host is reached.
                if base.named(kind, &name).is_some()
                    || (kind == Kind::Host && base.profiles().any(|p| same(&p.jump, &name)))
                {
                    plan.conflicts.push(record.name.clone());
                }
                let id = data.allocate();
                data.imported.insert(token, id);
                plan.additions[index] += 1;
                if !record.identity.is_empty() {
                    key_paths.insert(record.identity.clone());
                }
                new.push((kind, id, record));
                id
            };
            if kind == Kind::Host {
                jumps.insert(name, id);
            }
        }
    }
    for path in key_paths {
        let exists = if let Some(rest) = path.strip_prefix("~/") {
            home.is_some_and(|dir| dir.join(rest).is_file())
        } else {
            Path::new(&path).is_absolute() && Path::new(&path).is_file()
        };
        if !exists {
            plan.missing.push(path);
        }
    }
    plan.missing.sort();
    if let Some(records) = source.scripts {
        if records.len() != source.snippets {
            return Err(INVALID);
        }
        plan.remaining = plan.remaining.saturating_sub(source.snippets);
        let mut names: HashSet<_> = base
            .snippets
            .values()
            .map(|s| s.name.trim().to_lowercase())
            .collect();
        for item in records {
            let token = format!("snippet:{}", item.id);
            if item.id.is_empty() || !seen.insert(token.clone()) {
                return Err(INVALID);
            }
            if base.imported.contains_key(&token) {
                plan.skipped += 1;
                continue;
            }
            let snippet = Snippet {
                name: item.name,
                script: item.script,
            };
            snippet.validate()?;
            if !names.insert(snippet.name.trim().to_lowercase()) {
                plan.conflicts.push(snippet.name);
                continue;
            }
            let id = data.allocate();
            data.imported.insert(token, id);
            data.snippets.insert(id, snippet);
            plan.snippets += 1;
        }
    }
    if !plan.conflicts.is_empty() {
        return Ok(plan);
    }
    for (kind, id, r) in new {
        let link = |kind: Kind, source: &str| {
            if source.is_empty() {
                return Ok(None);
            }
            let token = key(kind, source);
            if !seen.contains(&token) {
                return Err(LINKS);
            }
            Ok(Some(data.imported[&token]))
        };
        if kind == Kind::Credential {
            let method = r.kind.ok_or(INVALID)?;
            data.credentials.insert(
                id,
                Credential {
                    name: r.name,
                    user: r.user,
                    key: r.identity,
                    method,
                    secret: (method == Method::Password).then_some(Reference::Legacy(r.id)),
                },
            );
            continue;
        }
        let mut jump = r.proxy_jump;
        if !jump.is_empty() {
            if let Some(target) = jumps.get(&jump.to_lowercase()) {
                if let Some(host) = base.hosts.get(target) {
                    jump = host.name.clone();
                } else if *target < base.next {
                    return Err("Restore the missing jump host before importing.");
                }
            } else if base.named(Kind::Host, &jump).is_some() {
                return Err(
                    "A jump destination matches a different desktop host. Rename it first.",
                );
            }
        }
        let profile = Profile {
            group: link(
                Kind::Group,
                if kind == Kind::Host {
                    &r.group_id
                } else {
                    &r.parent_id
                },
            )?,
            credential: link(Kind::Credential, &r.credential_id)?,
            user: r.user,
            key: r.identity,
            jump,
        };
        if kind == Kind::Host {
            data.hosts.insert(
                id,
                Host {
                    name: r.name,
                    addr: r.addr,
                    port: (r.port != 0).then_some(r.port),
                    tags: r.tags,
                    profile,
                },
            );
        } else {
            data.groups.insert(
                id,
                Group {
                    name: r.name,
                    profile,
                },
            );
        }
    }
    for value in source.tunnels {
        // Older or newer CLI variants can still supply a valid host catalog.
        // Keep unsupported rules in the remaining count and in the CLI.
        let Ok(record) = serde_json::from_value::<LegacyTunnel>(value) else {
            continue;
        };
        let token = key(Kind::Tunnel, &record.id);
        if record.id.is_empty() || !seen.insert(token.clone()) {
            return Err(INVALID);
        }
        if base.imported.contains_key(&token) {
            plan.skipped += 1;
            plan.remaining = plan.remaining.saturating_sub(1);
            continue;
        }
        let host_key = key(Kind::Host, &record.host_id);
        let Some(&host) = data.imported.get(&host_key) else {
            continue;
        };
        if !seen.contains(&host_key) || !data.hosts.contains_key(&host) {
            continue;
        }
        let rule = crate::tunnel::Tunnel {
            host,
            kind: record.kind,
            listen: if record.listen.is_empty() {
                "127.0.0.1".into()
            } else {
                record.listen
            },
            listen_port: record.listen_port,
            dest: record.dest,
            dest_port: record.dest_port,
        };
        if rule.spec().is_none() {
            continue;
        }
        let id = data.allocate();
        data.imported.insert(token, id);
        data.tunnels.insert(id, rule);
        plan.tunnels += 1;
        plan.remaining = plan.remaining.saturating_sub(1);
    }
    if plan.additions == [0; 3] && plan.tunnels == 0 && plan.snippets == 0 {
        return Ok(plan);
    }
    data.validate()?;
    plan.candidate = Some(data);
    Ok(plan)
}
