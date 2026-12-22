use omassh_core::{
    catalog::*,
    migration::{self, preview},
    store::Store,
    vault::{Reference, Vault},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    process::Command,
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

const SOURCE:&[u8]=br#"{
    "version":1, "forwards":1,"snippets":1,"history":2,
    "hosts":[{"id":"a","name":"web","addr":"10.0.1.1","tags":["api","live"],"group_id":"b","port":2222},
    {"id":"jump","name":"gateway","addr":"10.0.0.1"}],
    "groups":[{"id":"b","name":"East","parent_id":"p","proxy_jump":"gateway"},
              {"id":"p","name":"Production","credential_id":"c"}],
    "credentials":[{"id":"c","name":"Team","kind":"password","user":"deploy"}]
}"#;

#[test]
fn preview_is_read_only_and_repeating_an_import_preserves_local_edits_and_deletes() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (mut store, empty) = Store::open(dir).unwrap();
    let p = preview(SOURCE, &empty, None).unwrap();
    assert_eq!(p.additions, [2, 2, 1]);
    assert_eq!(p.remaining, 4);
    assert!(Store::open(dir).unwrap().1.hosts.is_empty());
    let mut data = p.candidate.unwrap();
    let vault = Keychain::default();
    store.save(&mut data, None, &vault).unwrap();
    let web = data.named(Kind::Host, "web").unwrap();
    let jump = data.named(Kind::Host, "gateway").unwrap();
    let (mut store, mut data) = Store::open(dir).unwrap();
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
    let p = preview(SOURCE, &data, None).unwrap();
    assert_eq!(p.skipped, 5);
    assert!(p.candidate.is_none());
    assert_eq!(data.connect(web).jump, "edge");
    assert_eq!(data.path(data.hosts[&web].profile.group), "East");
    assert_eq!(data.hosts[&jump].name, "edge");
    assert!(data.credentials.is_empty());
    assert!(data.allocate() > jump);
}

#[test]
fn a_conflict_or_bad_link_never_yields_a_partial_plan() {
    let mut base = Catalog::default();
    let id = base.allocate();
    base.put_host(
        id,
        Host {
            name: "WEB".into(),
            addr: "localhost".into(),
            ..Default::default()
        },
    );
    let conflict = preview(SOURCE, &base, None).unwrap();
    assert!(conflict.candidate.is_none());
    assert_eq!(conflict.conflicts, ["web"]);
    for (old, new) in [
        (r#""version":1"#, r#""version":2"#),
        (r#""parent_id":"p""#, r#""parent_id":"bad""#),
        (r#""parent_id":"p""#, r#""parent_id":"b""#),
        (r#""credential_id":"c""#, r#""credential_id":"lost""#),
        ("2222", "70000"),
        ("password", "unsupported"),
        (r#""proxy_jump":"gateway""#, r#""proxy_jump":"web""#),
    ] {
        let text = String::from_utf8_lossy(SOURCE).replace(old, new);
        assert!(
            preview(text.as_bytes(), &Catalog::default(), None).is_err(),
            "{new}"
        );
    }
}

#[test]
fn a_failed_save_or_stale_window_cannot_publish_partial_changes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, empty) = Store::open(dir.path()).unwrap();
    let (mut stale, mut old) = Store::open(dir.path()).unwrap();
    let path = dir.path().join("catalog.sqlite3");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TRIGGER interrupt BEFORE INSERT ON records WHEN new.kind='credential' BEGIN SELECT RAISE(ABORT,'interrupted'); END;").unwrap();
    let mut data = preview(SOURCE, &empty, None).unwrap().candidate.unwrap();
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
fn rotating_and_deleting_desktop_passwords_leaves_the_cli_keychain_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, base) = Store::open(dir.path()).unwrap();
    let vault = Keychain::default();
    let mut data = preview(SOURCE, &base, None).unwrap().candidate.unwrap();
    let id = data.named(Kind::Credential, "Team").unwrap();
    db.save(&mut data, None, &vault).unwrap();
    assert!(vault.items.borrow().is_empty());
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
    assert_eq!(vault.items.borrow().len(), 1);
    data.remove(Kind::Credential, id).unwrap();
    vault.locked.set(true);
    assert_eq!(db.save(&mut data, None, &vault).unwrap(), Some("locked"));
    assert!(Store::open(dir.path()).unwrap().1.credentials.is_empty());
    vault.locked.set(false);
    db.save(&mut data, None, &vault).unwrap();
    assert!(vault.items.borrow().is_empty());
}

#[test]
#[ignore = "requires the Go toolchain"]
fn the_go_writer_migrates_to_sqlite_without_touching_the_original_file() {
    let dir = tempfile::tempdir().unwrap();
    let helper = dir
        .path()
        .join(format!("reader{}", std::env::consts::EXE_SUFFIX));
    let path = dir.path().join("omassh.db");
    for args in [
        vec![
            "build",
            "-mod=readonly",
            "-o",
            helper.to_str().unwrap(),
            "./hack/desktop-import",
        ],
        vec![
            "run",
            "-mod=readonly",
            "./hack/desktop-import/testdata/fixture.go",
            path.to_str().unwrap(),
        ],
    ] {
        assert!(
            Command::new("go")
                .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let original = fs::read(&path).unwrap();
    let (mut db, base) = Store::open(dir.path()).unwrap();
    let plan = migration::read(&helper, &path, &base, Some(dir.path())).unwrap();
    assert_eq!(plan.additions, [5, 3, 3]);
    assert_eq!(plan.tunnels, 3);
    assert_eq!(plan.remaining, 1);
    assert_eq!(plan.missing, ["~/.ssh/omassh_fixture_key"]);
    let mut data = plan.candidate.unwrap();
    db.save(&mut data, None, &Keychain::default()).unwrap();
    let (_, data) = Store::open(dir.path()).unwrap();
    assert_eq!(data.tunnels.len(), 3);
    let specs: Vec<_> = data
        .tunnels
        .values()
        .map(|rule| rule.spec().unwrap())
        .collect();
    assert!(specs.contains(&"127.0.0.1:15432:db.internal:5432".to_owned()));
    assert!(specs.contains(&"127.0.0.1:8000:[::1]:8080".to_owned()));
    assert!(specs.contains(&"[::1]:1080".to_owned()));
    let mut edited = data.clone();
    let tunnel = *edited.tunnels.keys().next().unwrap();
    let parent = edited.tunnels[&tunnel].host;
    assert!(edited.remove(Kind::Host, parent).is_err());
    edited.remove(Kind::Tunnel, tunnel).unwrap();
    let again = migration::read(&helper, &path, &edited, Some(dir.path())).unwrap();
    assert_eq!(again.tunnels, 0);
    assert!(again.candidate.is_none());
    let host = &data.hosts[&data.named(Kind::Host, "web-01").unwrap()];
    let r = data.resolve(&host.profile);
    assert_eq!(r.user.text, "deploy");
    assert_eq!(r.key.text, "~/.ssh/omassh_fixture_key");
    assert_eq!(r.jump.text, "edge-01");
    assert_eq!(data.path(host.profile.group), "Production / US East");
    assert_eq!(
        data.connect(data.named(Kind::Host, "db-01").unwrap()).user,
        "postgres"
    );
    assert_eq!(original, fs::read(&path).unwrap());
    let bytes = fs::read(dir.path().join("catalog.sqlite3")).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("private snippet body"));
    let include = |current: &Catalog| {
        migration::read_with_snippets(&helper, &path, current, Some(dir.path()), true).unwrap()
    };
    let selected = include(&data);
    assert_eq!(selected.snippets, 1);
    assert_eq!(selected.remaining, 0);
    let mut added = selected.candidate.unwrap();
    db.save(&mut added, None, &Keychain::default()).unwrap();
    let (mut db, mut loaded) = Store::open(dir.path()).unwrap();
    assert_eq!(
        loaded.snippets.values().next().unwrap().script,
        "private snippet body"
    );
    assert!(include(&loaded).candidate.is_none());
    loaded.snippets.clear();
    db.save(&mut loaded, None, &Keychain::default()).unwrap();
    assert!(
        include(&Store::open(dir.path()).unwrap().1)
            .candidate
            .is_none()
    );
    assert_eq!(original, fs::read(path).unwrap());
}

#[test]
fn importing_tunnels_into_an_existing_catalog_links_by_cli_id() {
    let original = preview(SOURCE, &Catalog::default(), None)
        .unwrap()
        .candidate
        .unwrap();
    let mut input: serde_json::Value = serde_json::from_slice(SOURCE).unwrap();
    input["forwards"] = 3.into();
    input["tunnels"] = serde_json::json!([
        {"id":"one","host_id":"a","kind":"dynamic","listen_port":1080},
        {"id":"two","host_id":"a","kind":"other","listen_port":9000},
        {"id":"three","host_id":"missing","kind":"dynamic","listen_port":8080},
    ]);
    let result = preview(&serde_json::to_vec(&input).unwrap(), &original, None).unwrap();
    assert_eq!(result.tunnels, 1);
    assert_eq!(result.remaining, 5);
    let data = result.candidate.unwrap();
    let rule = data.tunnels.values().next().unwrap();
    assert_eq!(rule.host, original.named(Kind::Host, "web").unwrap());
    assert_eq!(rule.listen_text(), "127.0.0.1:1080");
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
    let mut data = preview(SOURCE, &Catalog::default(), None)
        .unwrap()
        .candidate
        .unwrap();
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
