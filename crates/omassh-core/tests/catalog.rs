use omassh_core::{
    catalog::*,
    store::Store,
    vault::{Reference, Vault},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
};

#[derive(Default)]
struct Keychain {
    items: RefCell<HashMap<String, String>>,
    locked: Cell<bool>,
}
impl Vault for Keychain {
    fn set(&self, account: &str, password: &str) -> Result<(), &'static str> {
        if self.locked.get() {
            return Err("locked");
        }
        self.items
            .borrow_mut()
            .insert(account.into(), password.into());
        Ok(())
    }
    fn remove(&self, account: &str) -> Result<(), &'static str> {
        if self.locked.get() {
            return Err("locked");
        }
        self.items.borrow_mut().remove(account);
        Ok(())
    }
}

/// Two hosts. One sits in nested groups that supply its login and its jump
/// through the other. The password is an item the terminal client saved.
fn sample() -> Catalog {
    let mut data = Catalog::default();
    let team = data.allocate();
    data.credentials.insert(
        team,
        Credential {
            name: "Team".into(),
            method: Method::Password,
            user: "deploy".into(),
            secret: Some(Reference::Legacy("c".into())),
            ..Default::default()
        },
    );
    let mut group = |name: &str, profile| {
        let id = data.allocate();
        let name = name.into();
        data.groups.insert(id, Group { name, profile });
        id
    };
    let production = group(
        "Production",
        Profile {
            credential: Some(team),
            ..Default::default()
        },
    );
    let east = group(
        "East",
        Profile {
            group: Some(production),
            jump: "gateway".into(),
            ..Default::default()
        },
    );
    let web = data.allocate();
    data.put_host(
        web,
        Host {
            name: "web".into(),
            addr: "10.0.1.1".into(),
            port: Some(2222),
            tags: vec!["api".into(), "live".into()],
            profile: Profile {
                group: Some(east),
                ..Default::default()
            },
        },
    );
    let gateway = data.allocate();
    data.put_host(
        gateway,
        Host {
            name: "gateway".into(),
            addr: "10.0.0.1".into(),
            ..Default::default()
        },
    );
    data
}

#[test]
fn links_renames_and_deletions_survive_reopening() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let vault = Keychain::default();
    let (mut store, empty) = Store::open(dir).unwrap();
    assert!(empty.hosts.is_empty());
    store.save(&mut sample(), None, &vault).unwrap();
    let (mut store, mut data) = Store::open(dir).unwrap();
    let web = data.named(Kind::Host, "web").unwrap();
    let jump = data.named(Kind::Host, "gateway").unwrap();
    let h = &data.hosts[&web];
    assert_eq!(h.tags, ["api", "live"]);
    assert_eq!(h.port, Some(2222));
    assert_eq!(data.path(h.profile.group), "Production / East");
    let r = data.resolve(&h.profile);
    assert_eq!(r.user.text, "deploy");
    assert_eq!(r.secret, Some(Reference::Legacy("c".into())));
    let mut updated = data.hosts[&jump].clone();
    updated.name = "edge".into();
    data.put_host(jump, updated);
    let id = data.named(Kind::Group, "Production").unwrap();
    data.remove(Kind::Group, id).unwrap();
    let id = data.named(Kind::Credential, "Team").unwrap();
    data.remove(Kind::Credential, id).unwrap();
    store.save(&mut data, None, &vault).unwrap();
    let (_, mut data) = Store::open(dir).unwrap();
    assert_eq!(data.connect(web).jump, "edge");
    assert_eq!(data.path(data.hosts[&web].profile.group), "East");
    assert_eq!(data.hosts[&jump].name, "edge");
    assert!(data.credentials.is_empty());
    assert!(data.allocate() > jump);
}

#[test]
fn a_bad_record_or_link_never_reaches_the_saved_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, _) = Store::open(dir.path()).unwrap();
    let vault = Keychain::default();
    let mut good = sample();
    store.save(&mut good, None, &vault).unwrap();
    let web = good.named(Kind::Host, "web").unwrap();
    let east = good.named(Kind::Group, "East").unwrap();
    let outer = good.named(Kind::Group, "Production").unwrap();
    let team = good.named(Kind::Credential, "Team").unwrap();
    type Change<'a> = &'a dyn Fn(&mut Catalog);
    let host =
        |change: fn(&mut Host)| move |c: &mut Catalog| change(c.hosts.get_mut(&web).unwrap());
    let changes: [(&str, Change); 10] = [
        ("a name in use", &host(|h| h.name = "GATEWAY".into())),
        ("a padded name", &host(|h| h.name = " web".into())),
        ("no address", &host(|h| h.addr.clear())),
        ("port zero", &host(|h| h.port = Some(0))),
        ("a missing group", &host(|h| h.profile.group = Some(99))),
        (
            "a missing login",
            &host(|h| h.profile.credential = Some(99)),
        ),
        ("a jump to itself", &host(|h| h.profile.jump = "web".into())),
        (
            "key contents",
            &host(|h| h.profile.key = "-----BEGIN PRIVATE KEY-----".into()),
        ),
        ("a parent loop", &|c| {
            c.groups.get_mut(&outer).unwrap().profile.group = Some(east)
        }),
        ("a password with no keychain item", &|c| {
            c.credentials.get_mut(&team).unwrap().secret = None
        }),
    ];
    for (name, change) in changes {
        let mut bad = good.clone();
        change(&mut bad);
        assert!(store.save(&mut bad, None, &vault).is_err(), "{name}");
        assert!(Store::open(dir.path()).unwrap().1 == good, "{name}");
    }
}

// Earlier builds could import the terminal client's database. They recorded
// where each entry came from, and a password stayed in that client's item.
#[test]
fn a_catalog_that_was_imported_by_an_earlier_build_still_opens_and_saves() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Keychain::default();
    let (mut store, _) = Store::open(dir.path()).unwrap();
    store.save(&mut sample(), None, &vault).unwrap();
    let db = rusqlite::Connection::open(dir.path().join("catalog.sqlite3")).unwrap();
    db.execute_batch(
        r#"CREATE TABLE imported (source TEXT PRIMARY KEY, local INTEGER UNIQUE NOT NULL) STRICT;
           INSERT INTO imported VALUES('credential:x1',0),('host:h1',3);
           UPDATE records SET data=json_set(data,'$.secret',json('{"Legacy":"x1"}'))
           WHERE kind='credential';"#,
    )
    .unwrap();
    let (mut store, mut data) = Store::open(dir.path()).unwrap();
    let web = data.named(Kind::Host, "web").unwrap();
    let login = data.resolve(&data.hosts[&web].profile).secret;
    assert_eq!(login, Some(Reference::Legacy("x1".into())));
    data.hosts.get_mut(&web).unwrap().addr = "10.0.1.2".into();
    store.save(&mut data, None, &vault).unwrap();
    assert!(Store::open(dir.path()).unwrap().1 == data);
    // The build that wrote the ledger cannot open a catalog without it.
    let kept: i64 = db
        .query_row("SELECT count(*) FROM imported", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 2);
}

#[test]
fn a_failed_save_or_stale_window_cannot_publish_partial_changes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, _) = Store::open(dir.path()).unwrap();
    let (mut stale, mut old) = Store::open(dir.path()).unwrap();
    let path = dir.path().join("catalog.sqlite3");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TRIGGER interrupt BEFORE INSERT ON records WHEN new.kind='credential' BEGIN SELECT RAISE(ABORT,'interrupted'); END;").unwrap();
    let mut data = sample();
    let vault = Keychain::default();
    assert!(store.save(&mut data, None, &vault).is_err());
    assert!(Store::open(dir.path()).unwrap().1.hosts.is_empty());
    db.execute_batch("DROP TRIGGER interrupt").unwrap();
    store.save(&mut data, None, &vault).unwrap();
    assert!(stale.save(&mut old, None, &vault).is_err());
    assert!(Store::open(dir.path()).unwrap().1 == data);
    db.execute_batch("PRAGMA user_version=99").unwrap();
    assert!(Store::open(dir.path()).is_err());
    assert!(store.save(&mut data, None, &vault).is_err());
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM records", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        5
    );
}

#[test]
fn unreadable_databases_are_not_replaced_with_a_fresh_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("catalog.sqlite3");
    fs::write(&file, b"not sqlite").unwrap();
    assert!(Store::open(dir.path()).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"not sqlite");
}

#[test]
fn replacing_and_deleting_passwords_leaves_an_imported_one_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, _) = Store::open(dir.path()).unwrap();
    let vault = Keychain::default();
    let imported = HashMap::from([("c".to_owned(), "not ours".to_owned())]);
    vault.items.borrow_mut().clone_from(&imported);
    let mut data = sample();
    let id = data.named(Kind::Credential, "Team").unwrap();
    db.save(&mut data, None, &vault).unwrap();
    assert_eq!(*vault.items.borrow(), imported);
    vault.locked.set(true);
    let mut change = data.clone();
    assert!(
        db.save(&mut change, Some((id, "discarded")), &vault)
            .is_err()
    );
    assert!(Store::open(dir.path()).unwrap().1 == data);
    assert!(change == data);
    vault.locked.set(false);
    db.save(&mut data, Some((id, "unique-test-credential")), &vault)
        .unwrap();
    let initial = data.credentials[&id].secret.clone();
    assert!(matches!(initial, Some(Reference::Desktop(_))));
    data.credentials.get_mut(&id).unwrap().name = "Renamed".into();
    db.save(&mut data, None, &vault).unwrap();
    assert_eq!(
        Store::open(dir.path()).unwrap().1.credentials[&id].secret,
        initial
    );
    let file = dir.path().join("catalog.sqlite3");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o077, 0);
    }
    assert!(!String::from_utf8_lossy(&fs::read(file).unwrap()).contains("unique-test-credential"));
    db.save(&mut data, Some((id, "another")), &vault).unwrap();
    assert_ne!(data.credentials[&id].secret, initial);
    assert_eq!(vault.items.borrow().len(), 2);
    data.remove(Kind::Credential, id).unwrap();
    vault.locked.set(true);
    assert_eq!(db.save(&mut data, None, &vault).unwrap(), Some("locked"));
    assert!(Store::open(dir.path()).unwrap().1.credentials.is_empty());
    vault.locked.set(false);
    db.save(&mut data, None, &vault).unwrap();
    assert_eq!(*vault.items.borrow(), imported);
}

#[test]
fn only_catalogs_with_tunnel_records_require_a_v2_reader() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut store, _) = Store::open(tmp.path()).unwrap();
    let sqlite = rusqlite::Connection::open(tmp.path().join("catalog.sqlite3")).unwrap();
    let version = || {
        sqlite
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let mut data = sample();
    let vault = Keychain::default();
    store.save(&mut data, None, &vault).unwrap();
    assert_eq!(version(), 1);
    let id = data.allocate();
    data.tunnels.insert(
        id,
        omassh_core::tunnel::Tunnel {
            host: data.named(Kind::Host, "web").unwrap(),
            kind: omassh_core::tunnel::Forward::Dynamic,
            listen: "127.0.0.1".into(),
            listen_port: 1080,
            dest: String::new(),
            dest_port: 0,
        },
    );
    store.save(&mut data, None, &vault).unwrap();
    assert_eq!(version(), 2);
    let (mut store, mut data) = Store::open(tmp.path()).unwrap();
    data.remove(Kind::Tunnel, id).unwrap();
    store.save(&mut data, None, &vault).unwrap();
    assert_eq!(version(), 1);
    assert!(Store::open(tmp.path()).unwrap().1 == data);
}

#[test]
fn launches_upgrade_v1_preserve_snapshots_and_expire_without_editing_hosts() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let (mut store, mut data) = Store::open(path).unwrap();
    let vault = Keychain::default();
    let id = data.allocate();
    data.put_host(
        id,
        Host {
            name: "web".into(),
            addr: "127.0.0.1".into(),
            port: Some(2222),
            profile: Profile {
                user: "tester".into(),
                key: "/private/key-file".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    store.save(&mut data, None, &vault).unwrap();
    let db = rusqlite::Connection::open(path.join("catalog.sqlite3")).unwrap();
    db.execute("DROP TABLE launches", []).unwrap();
    let (other, original) = Store::open(path).unwrap();
    assert!(original == data);
    assert!(other.history().unwrap().is_empty());
    let target = data.connect(id);
    other.record_launch(id, &target, false).unwrap();
    data.hosts.get_mut(&id).unwrap().name = "renamed".into();
    store.save(&mut data, None, &vault).unwrap();
    let new = data.connect(id);
    store.record_launch(id, &new, true).unwrap();
    let list = Store::open(path).unwrap().0.history().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list[0].external);
    assert_eq!(list[0].name, "renamed");
    assert!(!list[1].external);
    assert_eq!(list[1].name, "web");
    assert_eq!(list[1].destination, "tester@127.0.0.1:2222");
    assert_eq!(list[1].local_time.len(), 16);
    // Seed the retention boundary in one transaction.
    db.execute_batch(
        "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<249)
                      INSERT INTO launches(host,name,destination,external)
                      SELECT 0,'old','old',0 FROM n;",
    )
    .unwrap();
    store.record_launch(id, &new, false).unwrap();
    let list = store.history().unwrap();
    assert_eq!(list.len(), 250);
    assert_eq!(list.last().unwrap().name, "old");
    assert_eq!(
        db.query_row("SELECT count(*) FROM launches", [], |row| row
            .get::<_, usize>(0))
            .unwrap(),
        250
    );
    store.clear_history().unwrap();
    assert!(other.history().unwrap().is_empty());
    store.record_launch(id, &new, false).unwrap();
    data.remove(Kind::Host, id).unwrap();
    store.save(&mut data, None, &vault).unwrap();
    assert!(store.history().unwrap().is_empty());
}

#[test]
fn snippets_validate_and_change_the_minimum_reader_only_while_present() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut store, mut data) = Store::open(tmp.path()).unwrap();
    let db = rusqlite::Connection::open(tmp.path().join("catalog.sqlite3")).unwrap();
    let version = || {
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let keychain = Keychain::default();
    let id = data.allocate();
    let mut snippet = Snippet {
        name: "Health".into(),
        script: "echo ✓\nid".into(),
    };
    for bad in [
        "",
        " ",
        "echo \x1b[31m",
        "echo \u{202e}",
        "-----BEGIN PRIVATE KEY-----",
    ] {
        assert!(
            Snippet {
                script: bad.into(),
                ..snippet.clone()
            }
            .validate()
            .is_err()
        );
    }
    data.snippets.insert(id, snippet.clone());
    store.save(&mut data, None, &keychain).unwrap();
    assert_eq!(version(), 3);
    assert_eq!(
        Store::open(tmp.path()).unwrap().1.snippets[&id].script,
        snippet.script
    );
    let other = data.allocate();
    snippet.name = " health ".into();
    data.snippets.insert(other, snippet);
    assert!(store.save(&mut data, None, &keychain).is_err());
    assert_eq!(Store::open(tmp.path()).unwrap().1.snippets.len(), 1);
    data.snippets.clear();
    store.save(&mut data, None, &keychain).unwrap();
    assert_eq!(version(), 1);
}

#[test]
fn a_login_snippet_is_inherited_and_only_then_needs_the_newest_reader() {
    let tmp = tempfile::tempdir().unwrap();
    let keychain = Keychain::default();
    let (mut store, _) = Store::open(tmp.path()).unwrap();
    let db = rusqlite::Connection::open(tmp.path().join("catalog.sqlite3")).unwrap();
    let version = || {
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let mut data = sample();
    let mut snippet = |name: &str| {
        let id = data.allocate();
        let (name, script) = (name.into(), "cd /srv".into());
        data.snippets.insert(id, Snippet { name, script });
        id
    };
    let (shared, own) = (snippet("Shared"), snippet("Own"));
    store.save(&mut data, None, &keychain).unwrap();
    // An earlier Omassh can still read this, and refuses a field it does not
    // know, so nothing may mention one.
    assert_eq!(version(), 3);
    let mentions = || {
        db.query_row(
            "SELECT count(*) FROM records WHERE data LIKE '%at_login%'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert_eq!(mentions(), 0);

    let web = data.named(Kind::Host, "web").unwrap();
    let group = data.named(Kind::Group, "Production").unwrap();
    data.groups.get_mut(&group).unwrap().profile.at_login = Some(shared);
    store.save(&mut data, None, &keychain).unwrap();
    assert_eq!((version(), mentions()), (4, 1));
    let (_, mut data) = Store::open(tmp.path()).unwrap();
    let login = |data: &Catalog| {
        let r = data.resolve(&data.hosts[&web].profile);
        (r.snippet, r.at_login.text, r.at_login.from)
    };
    let from = Some("Production".into());
    assert_eq!(login(&data), (Some(shared), "Shared".into(), from));
    data.hosts.get_mut(&web).unwrap().profile.at_login = Some(own);
    assert_eq!(login(&data), (Some(own), "Own".into(), None));

    let mut dangling = data.clone();
    dangling.snippets.remove(&own);
    assert!(store.save(&mut dangling, None, &keychain).is_err());
    data.remove_snippet(own);
    assert_eq!(login(&data).0, Some(shared));
    data.remove_snippet(shared);
    assert_eq!(login(&data), (None, String::new(), None));
    store.save(&mut data, None, &keychain).unwrap();
    assert_eq!((version(), mentions()), (1, 0));
}
