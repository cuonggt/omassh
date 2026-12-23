use super::*;
use crate::{connect::plan, library::Database, mock};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use std::{fs, path::Path};

const CONFIG: &str = "\
Host github.com
  IdentityFile ~/.ssh/id
Host web1 web2
  HostName %h.internal
  User deploy
  ProxyJump bastion
Host bastion
  User ops
Host bad+name
Host WEB1
Host *
  Compression yes
";

fn primary(cx: &mut VisualTestContext, key: &str) {
    cx.simulate_keystrokes(&format!(
        "{}-{key}",
        if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        }
    ));
}

/// A saved profile in `dir`, with the SSH config beside it.
fn start<'a>(
    cx: &'a mut TestAppContext,
    dir: &Path,
    config: Option<&str>,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    if let Some(text) = config {
        fs::write(dir.join("config"), text).unwrap();
    }
    let dir = dir.to_owned();
    cx.add_window_view(move |window, cx| {
        let mut s = Shell::new(window, cx);
        (s.database, s.ws) = Database::open(Some(&dir));
        s.test_config = Some(dir.join("config"));
        s
    })
}

fn open(cx: &mut VisualTestContext) {
    primary(cx, "shift-p");
    cx.simulate_input("import from ssh");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, label: &'static str) {
    let bounds = cx
        .debug_bounds(label)
        .unwrap_or_else(|| panic!("{label} is not visible"));
    cx.simulate_click(bounds.center(), Modifiers::default());
}

fn chosen(s: &Shell) -> Vec<&str> {
    s.import
        .chosen
        .iter()
        .map(|&i| s.import.found[i].name.as_str())
        .collect()
}

#[gpui::test]
fn hosts_named_in_the_config_are_saved_by_name_in_a_new_group(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (shell, cx) = start(cx, dir.path(), Some(CONFIG));
    // A first launch offers it before there is anything else to open.
    click(cx, "Import from SSH config");
    cx.run_until_parked();
    shell.read_with(cx, |s, _| {
        assert_eq!(chosen(s), ["web1", "web2", "bastion"]);
        let note = |i: usize| s.import.found[i].note;
        assert_eq!(note(0), Some(Note::Git));
        assert_eq!(note(4), Some(Note::Unsupported));
        assert_eq!(note(5), Some(Note::NameUsed));
        assert_eq!(s.import.found[1].route, "deploy@web1.internal via bastion");
    });
    cx.simulate_input("web2");
    cx.simulate_keystrokes("space enter");
    cx.simulate_input("On call");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    shell.read_with(cx, |s, _| assert_eq!(s.overlay, None));
    let (_, saved) = Database::open(Some(dir.path()));
    let data = saved.catalog;
    let names: Vec<_> = data.hosts.values().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["web1", "bastion"]);
    let id = data.named(Kind::Host, "web1").unwrap();
    assert_eq!(data.path(data.hosts[&id].profile.group), "On call");
    // The user, port, key and route stay in the config, for ssh to apply.
    let args = plan(&data, id).unwrap().args;
    assert_eq!(args[args.len() - 2..], ["--", "web1"]);
    for flag in ["-l", "-p", "-i", "-J"] {
        assert!(!args.iter().any(|a| a == flag), "{flag}");
    }
}

#[gpui::test]
fn importing_again_offers_only_what_is_missing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (shell, cx) = start(cx, dir.path(), Some(CONFIG));
    for (name, addr) in [
        ("jump", "bastion"),
        ("Web2", "10.0.0.2"),
        ("first", "web1.internal"),
    ] {
        cx.update(|_, cx| {
            shell.update(cx, |s, cx| {
                let mut next = s.ws.catalog.clone();
                let id = next.allocate();
                next.put_host(
                    id,
                    Host {
                        name: name.into(),
                        addr: addr.into(),
                        ..Default::default()
                    },
                );
                s.persist(next, id, cx);
            })
        });
        cx.run_until_parked();
    }
    open(cx);
    shell.read_with(cx, |s, _| {
        let note = |i: usize| s.import.found[i].note;
        assert_eq!(note(3), Some(Note::Added));
        assert_eq!(note(2), Some(Note::NameUsed));
        assert!(matches!(note(1), Some(Note::SameAddress(_))));
        assert!(chosen(s).is_empty());
    });
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.import.page, Page::Hosts);
        assert_eq!(s.import.error, Some("Choose at least one host."));
    });
    // Neither the keyboard nor the mouse can add a host twice. A guess about
    // the address can be overruled.
    click(cx, "bastion");
    click(cx, "web2");
    shell.read_with(cx, |s, _| assert!(chosen(s).is_empty()));
    primary(cx, "a");
    shell.read_with(cx, |s, _| assert_eq!(chosen(s), ["github.com", "web1"]));
    primary(cx, "a");
    shell.read_with(cx, |s, _| assert!(chosen(s).is_empty()));
    click(cx, "web1");
    cx.simulate_keystrokes("enter enter");
    cx.run_until_parked();
    let (_, saved) = Database::open(Some(dir.path()));
    let names: Vec<_> = saved.catalog.hosts.values().map(|h| &h.name).collect();
    assert_eq!(names, ["jump", "Web2", "first", "web1"]);
    fs::write(dir.path().join("config"), "Host web1 bastion\n").unwrap();
    open(cx);
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.import.error, Some("There is nothing new here to add."))
    });
}

#[gpui::test]
fn choosing_a_group_can_be_undone_and_a_route_through_itself_is_refused(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (shell, cx) = start(cx, dir.path(), Some(CONFIG));
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.database = Database::Demo;
            s.ws.catalog = mock::sample();
            let group = s.ws.catalog.groups.get_mut(&mock::EUROPE).unwrap();
            group.profile.jump = "bastion".into();
            s.ws.collapsed.insert(mock::STAGING);
            cx.notify();
        })
    });
    open(cx);
    cx.simulate_input("bastion");
    cx.simulate_keystrokes("enter");
    // The filter on the first page never becomes a group name.
    shell.read_with(cx, |s, _| assert_eq!(s.query, ""));
    cx.simulate_input("europe");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.import_places(), [Place::Group(mock::EUROPE)]);
        assert_eq!(
            s.group_settings(Place::Group(mock::EUROPE)),
            "deploy  ·  prod_ed25519  ·  via bastion"
        );
    });
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert!(s.import.error.unwrap().contains("Choose another group"));
        assert!(s.ws.catalog.named(Kind::Host, "bastion").is_none());
    });
    cx.simulate_keystrokes("escape");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.import.page, Page::Hosts);
        assert_eq!(s.import.error, None);
        assert_eq!(chosen(s), ["web1", "web2", "bastion"]);
    });
    cx.simulate_keystrokes("enter");
    cx.simulate_input("staging");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, None);
        let id = s.ws.catalog.named(Kind::Host, "bastion").unwrap();
        assert_eq!(s.ws.catalog.hosts[&id].profile.group, Some(mock::STAGING));
        // The group was folded, which would hide what just arrived in it.
        assert!(!s.ws.collapsed.contains(&mock::STAGING));
    });
}

#[gpui::test]
fn a_missing_config_or_a_failed_save_explains_itself_and_adds_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    let (shell, cx) = start(cx, dir.path(), None);
    open(cx);
    cx.simulate_keystrokes("enter space w e b");
    shell.read_with(cx, |s, _| {
        assert!(s.import.error.unwrap().contains("No SSH config"));
        assert_eq!(s.import.page, Page::Hosts);
    });
    cx.simulate_keystrokes("escape");
    fs::write(&config, "Host *.lan\n  User me\n").unwrap();
    open(cx);
    shell.read_with(cx, |s, _| {
        assert!(s.import.found.is_empty() && s.import.error.is_none())
    });
    cx.simulate_keystrokes("escape");
    fs::write(&config, "Host web\n").unwrap();
    open(cx);
    // Another window saves while this one is still choosing.
    let (mut other, mut data) = omassh_core::store::Store::open(dir.path()).unwrap();
    other
        .save(&mut data, None, &omassh_core::vault::System)
        .unwrap();
    cx.simulate_keystrokes("enter enter");
    cx.run_until_parked();
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Import));
        assert!(s.import.error.unwrap().contains("Another window"));
        assert!(s.ws.catalog.hosts.is_empty());
        assert_eq!(chosen(s), ["web"]);
    });
}

#[cfg(unix)]
#[gpui::test]
#[ignore = "requires OpenSSH, a local PTY and loopback"]
fn an_imported_host_logs_in_with_what_its_config_says(cx: &mut TestAppContext) {
    use omassh_loopback::{Login, Server};
    use std::time::{Duration, Instant};
    let temp = tempfile::tempdir_in("/tmp").unwrap();
    let dir = temp.path().join("home");
    std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700)
        .create(&dir)
        .unwrap();
    let server = Server::start(&dir, Login::Key);
    // The app is never told any of this. It only learns the name.
    let config = format!(
        "Include \"{0}/ssh_config\"\n\
         Host imported\n  HostName 127.0.0.1\n  Port {1}\n  User tester\n\
         \x20 IdentityFile \"{0}/test-key\"\n  IdentitiesOnly yes\n",
        dir.display(),
        server.port
    );
    cx.executor().allow_parking();
    let (shell, cx) = start(cx, &dir, Some(&config));
    cx.update(|_, cx| {
        shell.update(cx, |s, _| {
            s.database = Database::Demo;
            s.ssh = Some(crate::openssh::isolated_report());
        })
    });
    open(cx);
    // Reading the file happens off the main thread.
    let begun = Instant::now();
    while shell.read_with(cx, |s, _| s.import.reading.is_some()) {
        assert!(begun.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
    shell.read_with(cx, |s, _| assert!(chosen(s).contains(&"imported")));
    cx.simulate_keystrokes("enter enter");
    primary(cx, "shift-o");
    cx.simulate_input("imported");
    cx.simulate_keystrokes("enter enter");
    let view = shell.read_with(cx, |s, _| s.terminal().expect("a session").clone());
    // The server knows one user with one key, so a prompt means both arrived.
    let begun = Instant::now();
    loop {
        cx.run_until_parked();
        let screen = view.read_with(cx, |t, _| t.visible_text());
        if screen.contains("omassh $") {
            break;
        }
        assert!(begun.elapsed() < Duration::from_secs(8), "{screen}");
        std::thread::sleep(Duration::from_millis(15));
    }
    server.stop();
}
