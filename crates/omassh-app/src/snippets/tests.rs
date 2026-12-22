use super::*;
use crate::{
    catalog::{Catalog, Host, Profile},
    connect, openssh,
};

#[test]
fn script_login_is_noninteractive_and_never_carries_the_body_in_argv() {
    let mut catalog = Catalog::default();
    let id = catalog.allocate();
    catalog.put_host(
        id,
        Host {
            name: "worker".into(),
            addr: "127.0.0.1".into(),
            port: Some(2212),
            ..Default::default()
        },
    );
    let args = connect::plan(&catalog, id)
        .unwrap()
        .into_script()
        .unwrap()
        .args;
    assert_eq!(args[args.len() - 4..], ["--", "127.0.0.1", "sh", "-s"]);
    for option in [
        "-T",
        "ClearAllForwardings=yes",
        "StrictHostKeyChecking=yes",
        "BatchMode=yes",
        "ControlPath=none",
        "ForwardAgent=no",
        "PermitLocalCommand=no",
        "RemoteCommand=none",
    ] {
        assert!(args.iter().any(|v| v == option));
    }
    assert!(!args.iter().any(|v| v == "-tt" || v == "-N"));
}

#[test]
fn results_are_plain_text_and_keep_utf8_across_reads() {
    assert_eq!(
        run::display("ok\r\n✓\r\x1b[31mred\x1b[0m\u{202e}\0".as_bytes()),
        "ok\n✓\nred"
    );
}

#[gpui::test]
fn edit_review_recheck_and_delete_with_the_keyboard(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.test_config = Some(dir.path().join("config"));
            s.ssh = Some(openssh::Report {
                path: None,
                socket_set: false,
                helper: None,
                agent: openssh::Agent::NoSocket,
                client: Ok(openssh::Client {
                    executable: dir.path().join("ssh"),
                    version: "fixture".into(),
                    source: openssh::Source::Path,
                }),
            });
            s.dispatch(Cmd::Show(Overlay::Snippets), cx);
        })
    });
    let primary = |key: &str| {
        format!(
            "{}-{key}",
            if cfg!(target_os = "macos") {
                "cmd"
            } else {
                "ctrl"
            }
        )
    };
    cx.simulate_keystrokes(&primary("n"));
    cx.simulate_keystrokes(&primary("s"));
    shell.read_with(cx, |s, _| assert!(s.snippets.error.is_some()));
    cx.simulate_input("Health");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("echo ✓🙂");
    cx.simulate_keystrokes("backspace enter");
    cx.simulate_input("id");
    cx.simulate_keystrokes(&primary("s"));
    shell.read_with(cx, |s, _| {
        assert_eq!(s.snippets.page, Page::Library);
        assert_eq!(
            s.ws.catalog.snippets.values().next().unwrap().script,
            "echo ✓\nid"
        );
    });
    cx.simulate_keystrokes(&primary("n"));
    cx.simulate_input("health");
    cx.simulate_keystrokes("tab i d");
    cx.simulate_keystrokes(&primary("s"));
    shell.read_with(cx, |s, _| {
        assert_eq!(s.snippets.error, Some("A snippet already has that name."))
    });
    cx.simulate_keystrokes("escape h e enter");
    cx.simulate_keystrokes(&primary("a"));
    cx.simulate_keystrokes("enter");
    // One demo host needs an interactive password. Review should identify it.
    cx.update(|_, cx| {
        shell.update(cx, |s, _| {
            assert!(s.snippets.error.is_some());
            assert!(!s.snippets.busy());
            for h in s.ws.catalog.hosts.values_mut() {
                h.profile = Profile::default();
            }
        })
    });
    cx.simulate_keystrokes("enter enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.snippets.page, Page::Review, "{:?}", s.snippets.error);
        assert_eq!(s.snippets.selected.len(), s.ws.catalog.hosts.len());
        assert!(!s.snippets.busy());
    });
    cx.update(|_, cx| {
        shell.update(cx, |s, _| {
            s.ws.catalog
                .snippets
                .values_mut()
                .next()
                .unwrap()
                .script
                .push_str("\nid")
        })
    });
    cx.simulate_keystrokes(&primary("enter"));
    shell.read_with(cx, |s, _| {
        assert!(s.snippets.error.unwrap().contains("changed"));
        assert!(!s.snippets.busy());
    });
    cx.simulate_keystrokes("escape escape");
    cx.simulate_keystrokes(&primary("shift-backspace"));
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.catalog.snippets.len(), 1));
    cx.simulate_keystrokes(&primary("enter"));
    shell.read_with(cx, |s, _| assert!(s.ws.catalog.snippets.is_empty()));
}

#[cfg(unix)]
#[test]
#[ignore = "requires Go, OpenSSH and private loopback sockets"]
fn loopback_reports_per_host_exit_limits_and_cancels_the_queue() {
    use std::{
        fs,
        io::{BufRead, BufReader},
        os::unix::fs::PermissionsExt,
        process::{Command, Stdio},
    };
    let temp = tempfile::tempdir_in("/tmp").unwrap();
    let server = temp.path().join("server");
    assert!(
        Command::new("go")
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .args(["build", "-mod=readonly", "-o"])
            .arg(&server)
            .arg("./hack/desktop-loopback")
            .status()
            .unwrap()
            .success()
    );
    let profile = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(temp.path())
        .unwrap();
    let dir = profile.path();
    let mut server = Command::new(server)
        .arg("--snippets")
        .current_dir(dir)
        .env("PWD", dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let port = BufReader::new(server.stdout.take().unwrap())
        .lines()
        .next()
        .unwrap()
        .unwrap()
        .parse()
        .unwrap();
    let login = |user: &str| {
        let mut catalog = Catalog::default();
        let id = catalog.allocate();
        catalog.put_host(
            id,
            Host {
                name: user.into(),
                addr: "127.0.0.1".into(),
                port: Some(port),
                profile: Profile {
                    user: user.into(),
                    key: dir.join("test-key").to_str().unwrap().into(),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let mut args = connect::plan(&catalog, id)
            .unwrap()
            .into_script()
            .unwrap()
            .args;
        args.splice(0..0, ["-F".into(), dir.join("ssh_config").into_os_string()]);
        Launch {
            client: "/usr/bin/ssh".into(),
            args,
            saved: None,
            login: String::new(),
        }
    };
    let collect = |users: &[&str], script: &str, cancel: bool| {
        let handle = run::start(users.iter().map(|user| login(user)).collect(), script).unwrap();
        let mut states = vec![State::Queued; users.len()];
        let mut output = vec![Vec::new(); users.len()];
        let mut truncated = vec![false; users.len()];
        let mut started = 0;
        futures_lite::future::block_on(futures_lite::future::or(
            async {
                while let Ok(event) = handle.events.recv().await {
                    match event {
                        Event::Started(i) => {
                            started += 1;
                            states[i] = State::Running;
                        }
                        Event::Output(i, data, limit) => {
                            output[i].extend(data);
                            truncated[i] |= limit;
                        }
                        Event::Ended(i, s, _) => states[i] = s,
                    }
                    if cancel && states[0] == State::Exit(0) && !output[1].is_empty() {
                        handle.cancel.close();
                    }
                }
                handle.closed.recv().await.unwrap();
            },
            async {
                async_io::Timer::after(Duration::from_secs(15)).await;
                panic!("SSH batch timed out")
            },
        ));
        (states, output, truncated, started)
    };
    let (states, output, _, _) = collect(
        &["tester", "failed"],
        "echo \"$USER ✓\"\r\nif [ \"$USER\" = failed ]; then echo diagnostic >&2; exit 7; fi",
        false,
    );
    assert_eq!(
        states,
        [State::Exit(0), State::Exit(7)],
        "{:?}",
        output.iter().map(|v| run::display(v)).collect::<Vec<_>>()
    );
    assert!(run::display(&output[0]).contains("tester ✓"));
    assert!(run::display(&output[1]).contains("diagnostic"));
    let (states, output, truncated, _) = collect(&["tester"], "yes line | head -n 120000", false);
    assert_eq!(states, [State::Exit(0)]);
    assert!(truncated[0]);
    assert_eq!(output[0].len(), 256 * 1024);
    let (states, output, _, started) = collect(
        &["tester", "slow", "slow", "slow", "slow", "slow", "slow"],
        "echo ready; if [ \"$USER\" = slow ]; then exec sleep 30; fi",
        true,
    );
    assert_eq!(states[0], State::Exit(0));
    assert!(
        states[1..].iter().all(|s| *s == State::Cancelled),
        "{states:?}"
    );
    assert!(run::display(&output[1]).contains("ready"));
    assert!((4..=5).contains(&started));
    drop(server.stdin.take());
    server.wait().unwrap();
}

#[gpui::test]
fn desktop_shortcut_opens_a_scrollable_preview_and_selects_filtered_hosts(
    cx: &mut gpui::TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let (shell, cx) = cx.add_window_view(Shell::new);
    let (db, mut ws) = crate::library::Database::open(Some(dir.path()));
    let snippet = ws.catalog.allocate();
    ws.catalog.snippets.insert(
        snippet,
        Snippet {
            name: "Long".into(),
            script: format!("echo {}\n{}", "data".repeat(50), "echo test\n".repeat(45)),
        },
    );
    for (name, tag) in [("api", "web"), ("worker", "jobs"), ("store", "db")] {
        let id = ws.catalog.allocate();
        ws.catalog.put_host(
            id,
            Host {
                name: name.into(),
                addr: "127.0.0.1".into(),
                tags: vec![tag.into()],
                ..Default::default()
            },
        );
    }
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.database = db;
            s.ws = ws;
            cx.notify();
        })
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-x"
    } else {
        "ctrl-shift-x"
    });
    cx.simulate_keystrokes("pagedown right");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Snippets));
        let offset = s.snippets.detail.offset();
        assert!(
            offset.x < gpui::px(0.) && offset.y < gpui::px(0.),
            "{offset:?}"
        );
    });
    cx.simulate_keystrokes("enter j o b s space");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.snippets.selected, BTreeSet::from([2]))
    });
    cx.simulate_keystrokes("backspace backspace backspace backspace w e b space");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.snippets.selected, BTreeSet::from([1, 2]))
    });
}

#[gpui::test]
fn activity_tracks_the_same_host_as_runs_finish_and_never_restarts_them(
    cx: &mut gpui::TestAppContext,
) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            let rows = ["api", "worker"]
                .into_iter()
                .map(|name| ResultRow {
                    name: name.into(),
                    route: format!("tester@{name}"),
                    state: State::Running,
                    output: b"secret-output".to_vec(),
                    truncated: false,
                    duration: Duration::ZERO,
                })
                .collect();
            s.snippets.results = Some(Results {
                name: "Health".into(),
                rows,
                cancelling: false,
            });
            s.dispatch(Cmd::Show(Overlay::Activity), cx);
        })
    });
    cx.simulate_keystrokes("down space");
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.snippets
                .event(Event::Ended(1, State::Exit(7), Duration::from_secs(1)));
            cx.notify();
        })
    });
    assert!(cx.debug_bounds("Peek Run · Health worker").is_some());
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Snippets));
        assert_eq!(s.snippets.page, Page::Results);
        assert_eq!(s.choice, 1);
        assert!(!s.snippets.busy());
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-a"
    } else {
        "ctrl-shift-a"
    });
    shell.read_with(cx, |s, _| assert_eq!(s.overlay, None));
    cx.update(|_, cx| shell.update(cx, |s, cx| s.dispatch(Cmd::Show(Overlay::Activity), cx)));
    cx.simulate_input("secret-output");
    assert!(cx.debug_bounds("Open results").is_none());
}
