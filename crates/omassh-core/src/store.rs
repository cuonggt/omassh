//! The catalog is a unit of work. A rename can edit many jump routes, and
//! removing a credential can edit every profile. Publish only a complete graph.
use crate::{
    catalog::*,
    vault::{Reference, Vault},
};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, &'static str>;
const OPEN: &str = "Cannot open the host database. Check the desktop folder and restart.";
const BROKEN: &str = "Cannot read this host database. Restore a backup and restart.";
const NEWER: &str = "This database needs a newer version of Omassh.";
const WRITE: &str = "Could not save. Check free space and folder permissions, then retry.";
const CHANGED: &str = "Another window changed the catalog. Reopen Omassh before editing.";
const BUSY: &str = "The host database is busy. Try again in a moment.";

const SCHEMA: &str = "
    CREATE TABLE state (id INTEGER PRIMARY KEY CHECK(id=1), revision TEXT NOT NULL, next_id INTEGER NOT NULL) STRICT;
    CREATE TABLE records (id INTEGER PRIMARY KEY, kind TEXT NOT NULL, data TEXT NOT NULL CHECK(json_valid(data))) STRICT;
    CREATE TABLE retired (account TEXT PRIMARY KEY) STRICT;
    PRAGMA user_version=1;
";

/// The SSH client may still be prompting. A launch does not imply a login.
pub struct Launch {
    pub host: Id,
    pub name: String,
    pub destination: String,
    pub local_time: String,
    pub external: bool,
}

#[derive(Clone)]
pub struct Store {
    path: PathBuf,
    revision: String,
}

fn connect(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| OPEN)?;
    db.busy_timeout(Duration::from_millis(500))
        .map_err(|_| OPEN)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")
        .map_err(|_| OPEN)?;
    Ok(db)
}

/// How many earlier catalogs to keep beside the live one.
const COPIES: usize = 3;

fn spare(path: &Path, n: usize) -> PathBuf {
    path.with_extension(format!("sqlite3.{n}"))
}

/// Keeps the last few good catalogs beside the live one, so a version that
/// writes something an earlier Omassh cannot read does not cost the user their
/// hosts, and "Restore a backup" is advice they can actually follow. Called
/// once the catalog has been read and validated, before this run changes
/// anything. Failure is never allowed to stop Omassh opening.
fn keep_a_copy(path: &Path, db: &Connection) {
    // Only when the catalog has moved on since the newest copy, so launching
    // repeatedly does not push the older ones out with identical files.
    let newest = spare(path, 1);
    let changed = match (fs::metadata(path), fs::metadata(&newest)) {
        (Ok(live), Ok(kept)) => match (live.modified(), kept.modified()) {
            (Ok(live), Ok(kept)) => live > kept,
            _ => true,
        },
        (Ok(_), Err(_)) => true,
        _ => return,
    };
    if !changed {
        return;
    }
    let _ = fs::remove_file(spare(path, COPIES));
    for n in (1..COPIES).rev() {
        let _ = fs::rename(spare(path, n), spare(path, n + 1));
    }
    // A consistent snapshot even while another window is part way through a
    // save, which copying a journalled file is not. It refuses to overwrite,
    // so the rotation above has to happen first.
    if db
        .execute("VACUUM INTO ?1", [newest.to_string_lossy()])
        .is_err()
    {
        let _ = fs::remove_file(&newest);
        return;
    }
    keep_private(&newest);
}

/// A copy holds everything the catalog holds, so it is no more readable.
#[cfg(unix)]
fn keep_private(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn keep_private(_: &Path) {}

fn load(db: &Connection) -> Result<(String, Catalog)> {
    match db
        .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
        .map_err(|_| BROKEN)?
    {
        1..=4 => (),
        0 => return Err(BROKEN),
        _ => return Err(NEWER),
    }
    let (revision, next) = db
        .query_row("SELECT revision,next_id FROM state WHERE id=1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|_| BROKEN)?;
    let mut data = Catalog {
        next,
        ..Default::default()
    };
    let mut stmt = db
        .prepare("SELECT id,kind,data FROM records")
        .map_err(|_| BROKEN)?;
    let mut rows = stmt.query([]).map_err(|_| BROKEN)?;
    while let Some(row) = rows.next().map_err(|_| BROKEN)? {
        let id: Id = row.get(0).map_err(|_| BROKEN)?;
        let kind: String = row.get(1).map_err(|_| BROKEN)?;
        let json: String = row.get(2).map_err(|_| BROKEN)?;
        match kind.as_str() {
            "snippet" => {
                data.snippets
                    .insert(id, serde_json::from_str(&json).map_err(|_| BROKEN)?);
            }
            "tunnel" => {
                data.tunnels
                    .insert(id, serde_json::from_str(&json).map_err(|_| BROKEN)?);
            }
            "host" => {
                data.hosts
                    .insert(id, serde_json::from_str(&json).map_err(|_| BROKEN)?);
            }
            "group" => {
                data.groups
                    .insert(id, serde_json::from_str(&json).map_err(|_| BROKEN)?);
            }
            "credential" => {
                data.credentials
                    .insert(id, serde_json::from_str(&json).map_err(|_| BROKEN)?);
            }
            _ => return Err(BROKEN),
        }
    }
    data.validate()?;
    Ok((revision, data))
}

impl Catalog {
    pub(crate) fn validate(&self) -> Result<()> {
        let mut names = HashSet::new();
        let mut ids = HashSet::new();
        let mut record = |id: Id, kind: Kind, name: &str| -> Result<()> {
            if id >= self.next
                || !ids.insert(id)
                || name.trim().is_empty()
                || name.trim() != name
                || name.contains(char::is_control)
            {
                return Err("Check for invalid names or identifiers in the database.");
            }
            if !names.insert((kind.label(), name.to_lowercase())) {
                return Err("Give each host, group and credential a unique name.");
            }
            Ok(())
        };
        if self.next >= i64::MAX as usize {
            return Err(BROKEN);
        }
        for (&id, h) in &self.hosts {
            record(id, Kind::Host, &h.name)?;
            if h.addr.trim().is_empty()
                || h.addr.contains(char::is_control)
                || h.port == Some(0)
                || h.tags.iter().any(|t| t.contains(char::is_control))
            {
                return Err("Check the host addresses, ports and tags.");
            }
        }
        for (&id, g) in &self.groups {
            record(id, Kind::Group, &g.name)?;
            if self.ancestors(g.profile.group).any(|parent| parent == id) {
                return Err("Choose group parents without a loop.");
            }
        }
        let mut refs = HashSet::new();
        for (&id, c) in &self.credentials {
            record(id, Kind::Credential, &c.name)?;
            let valid = match c.method {
                Method::Key => !c.key.trim().is_empty() && c.secret.is_none(),
                Method::Agent => {
                    !c.user.trim().is_empty() && c.key.is_empty() && c.secret.is_none()
                }
                Method::Password => {
                    !c.user.trim().is_empty()
                        && c.key.is_empty()
                        && c.secret
                            .as_ref()
                            .is_some_and(|r| r.valid() && refs.insert(r))
                }
            };
            if !valid
                || c.user.contains(char::is_control)
                || c.key.contains(char::is_control)
                || c.key.contains("PRIVATE KEY-----")
            {
                return Err("Check the credential types, usernames and key paths.");
            }
        }
        let mut snippet_names = HashSet::new();
        for (&id, snippet) in &self.snippets {
            snippet.validate()?;
            if !ids.insert(id)
                || id >= self.next
                || !snippet_names.insert(snippet.name.trim().to_lowercase())
            {
                return Err("Give each snippet a unique name.");
            }
        }
        for (&id, t) in &self.tunnels {
            if !ids.insert(id)
                || id >= self.next
                || !self.hosts.contains_key(&t.host)
                || t.spec().is_none()
            {
                return Err("Check the tunnel addresses, ports and linked hosts.");
            }
        }
        for p in self.profiles() {
            if p.group.is_some_and(|id| !self.groups.contains_key(&id))
                || p.credential
                    .is_some_and(|id| !self.credentials.contains_key(&id))
            {
                return Err("A group or credential is missing. Repair its links first.");
            }
            if p.at_login
                .is_some_and(|id| !self.snippets.contains_key(&id))
            {
                return Err("A snippet that runs at login is missing. Choose another one.");
            }
            if [&p.user, &p.key, &p.jump]
                .iter()
                .any(|s| s.contains(char::is_control))
                || p.key.contains("PRIVATE KEY-----")
            {
                return Err("Use single-line settings and key paths only.");
            }
        }
        self.check_routes()
    }
}

impl Store {
    pub fn open(directory: &Path) -> Result<(Self, Catalog)> {
        let mut dir = fs::DirBuilder::new();
        let mut file = fs::OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
            dir.mode(0o700);
            file.mode(0o600);
        }
        dir.recursive(true).create(directory).map_err(|_| OPEN)?;
        // macOS resolves /var and /tmp through symlinks. Resolve the parent
        // first so SQLite can still refuse a symlink at the database itself.
        let path = directory
            .canonicalize()
            .map_err(|_| OPEN)?
            .join("catalog.sqlite3");
        let fresh = match file.write(true).create_new(true).open(&path) {
            Ok(_) => true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(_) => return Err(OPEN),
        };
        let mut db = connect(&path)?;
        let tx = db.transaction().map_err(|_| BUSY)?;
        if fresh {
            tx.execute_batch(SCHEMA).map_err(|_| WRITE)?;
            tx.execute(
                "INSERT INTO state VALUES(1,?1,0)",
                [Uuid::new_v4().to_string()],
            )
            .map_err(|_| WRITE)?;
        }
        let (revision, data) = load(&tx)?;
        // Additive for version 1 profiles. Keep launch writes independent of
        // catalog revisions so they cannot invalidate an editor draft.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS launches (
            id INTEGER PRIMARY KEY, host INTEGER NOT NULL, name TEXT NOT NULL,
            destination TEXT NOT NULL, external INTEGER NOT NULL,
            started INTEGER NOT NULL DEFAULT(unixepoch())
        ) STRICT;",
        )
        .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)?;
        // A fresh profile has nothing worth keeping yet.
        if !fresh {
            keep_a_copy(&path, &db);
        }
        Ok((Self { path, revision }, data))
    }

    pub fn history(&self) -> Result<Vec<Launch>> {
        connect(&self.path)?
            .prepare(
                "SELECT host, name, destination, external,
                      strftime('%Y-%m-%d %H:%M',started,'unixepoch','localtime')
                      FROM launches ORDER BY id DESC LIMIT 250",
            )
            .map_err(|_| BROKEN)?
            .query_map([], |r| {
                Ok(Launch {
                    host: r.get(0)?,
                    name: r.get(1)?,
                    destination: r.get(2)?,
                    external: r.get(3)?,
                    local_time: r.get(4)?,
                })
            })
            .map_err(|_| BROKEN)?
            .collect::<rusqlite::Result<_>>()
            .map_err(|_| BROKEN)
    }

    pub fn record_launch(
        &self,
        host: Id,
        connection: &crate::catalog::Connection,
        external: bool,
    ) -> Result<()> {
        let mut db = connect(&self.path)?;
        let tx = db.transaction().map_err(|_| BUSY)?;
        let dest = if connection.user.is_empty() {
            connection.addr.clone()
        } else {
            format!("{}@{}", connection.user, connection.addr)
        };
        tx.execute(
            "INSERT INTO launches(host,name,destination,external)
                    SELECT id,?2,?3,?4 FROM records WHERE kind='host' AND id=?1",
            params![host, connection.name, dest, external],
        )
        .map_err(|_| WRITE)?;
        tx.execute(
            "DELETE FROM launches WHERE id <=
                    (SELECT id FROM launches ORDER BY id DESC LIMIT 1 OFFSET 250)",
            [],
        )
        .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)
    }

    pub fn clear_history(&self) -> Result<()> {
        connect(&self.path)?
            .execute("DELETE FROM launches", [])
            .map_err(|_| WRITE)?;
        Ok(())
    }

    /// Passwords are passed separately from serializable records. Write the
    /// replacement first. Only retire the old item once SQLite has committed.
    pub fn save(
        &mut self,
        data: &mut Catalog,
        password: Option<(Id, &str)>,
        vault: &impl Vault,
    ) -> Result<Option<&'static str>> {
        let mut db = connect(&self.path)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| BUSY)?;
        let (revision, old) = load(&tx)?;
        if revision != self.revision {
            return Err(CHANGED);
        }
        // Keep a replacement reference private until the provider and the
        // transaction have both succeeded. Failed edits can be safely retried.
        let mut staged = password.map(|_| data.clone());
        let fresh = if let Some((id, value)) = password {
            if value.is_empty() || value.contains(['\r', '\n', '\0']) {
                return Err("Enter a single-line password.");
            }
            let c = staged
                .as_mut()
                .ok_or(BROKEN)?
                .credentials
                .get_mut(&id)
                .filter(|c| c.method == Method::Password)
                .ok_or(BROKEN)?;
            c.secret = Some(Reference::fresh());
            let Some(Reference::Desktop(account)) = &c.secret else {
                unreachable!()
            };
            Some((account.clone(), value))
        } else {
            None
        };
        let original = data;
        let data = staged.as_ref().unwrap_or(original);
        data.validate()?;
        // The minimum reader version changes atomically with the records.
        let version = |c: &Catalog| {
            if c.profiles().any(|p| p.at_login.is_some()) {
                4
            } else if !c.snippets.is_empty() {
                3
            } else if !c.tunnels.is_empty() {
                2
            } else {
                1
            }
        };
        if version(&old) != version(data) {
            tx.pragma_update(None, "user_version", version(data))
                .map_err(|_| WRITE)?;
        }
        let revision = Uuid::new_v4().to_string();
        tx.execute(
            "UPDATE state SET revision=?1,next_id=?2 WHERE id=1",
            params![revision, data.next],
        )
        .map_err(|_| WRITE)?;
        {
            let mut put = tx
                .prepare(
                    "INSERT INTO records VALUES(?1,?2,?3)
                 ON CONFLICT(id) DO UPDATE SET data=excluded.data",
                )
                .map_err(|_| WRITE)?;
            let mut delete = tx
                .prepare("DELETE FROM records WHERE id=?1")
                .map_err(|_| WRITE)?;
            macro_rules! write_records {
                ($field:ident,$kind:literal) => {
                    for (&id, record) in &data.$field {
                        if old.$field.get(&id) != Some(record) {
                            put.execute(params![
                                id,
                                $kind,
                                serde_json::to_string(record).map_err(|_| WRITE)?
                            ])
                            .map_err(|_| WRITE)?;
                        }
                    }
                    for id in old.$field.keys().filter(|id| !data.$field.contains_key(id)) {
                        delete.execute([id]).map_err(|_| WRITE)?;
                    }
                };
            }
            write_records!(hosts, "host");
            write_records!(tunnels, "tunnel");
            write_records!(snippets, "snippet");
            tx.execute(
                "DELETE FROM launches WHERE host NOT IN
                        (SELECT id FROM records WHERE kind='host')",
                [],
            )
            .map_err(|_| WRITE)?;
            write_records!(groups, "group");
            write_records!(credentials, "credential");
        }
        for (id, c) in &old.credentials {
            if let Some(Reference::Desktop(account)) = &c.secret
                && data.credentials.get(id).and_then(|v| v.secret.as_ref()) != c.secret.as_ref()
            {
                tx.execute("INSERT INTO retired VALUES(?1)", [account])
                    .map_err(|_| WRITE)?;
            }
        }
        // Confirm the records and their links round-trip before making the
        // transaction visible to a second window.
        if load(&tx)?.1 != *data {
            return Err(WRITE);
        }
        let retired = tx
            .prepare("SELECT account FROM retired")
            .map_err(|_| WRITE)?
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|_| WRITE)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| WRITE)?;
        if let Some((account, value)) = &fresh {
            vault.set(account, value)?;
        }
        if tx.commit().is_err() {
            if let Some((account, _)) = fresh {
                let _ = vault.remove(&account);
            }
            return Err(WRITE);
        }
        self.revision = revision;
        let mut warning = None;
        for account in retired {
            if Uuid::try_parse(&account).is_err()
                || data
                    .credentials
                    .values()
                    .any(|c| matches!(&c.secret,Some(Reference::Desktop(id)) if id==&account))
            {
                continue;
            }
            match vault.remove(&account) {
                Ok(()) => {
                    let _ = db.execute("DELETE FROM retired WHERE account=?1", [account]);
                }
                Err(message) => warning = Some(message),
            }
        }
        if let Some(staged) = staged {
            *original = staged;
        }
        Ok(warning)
    }
}
