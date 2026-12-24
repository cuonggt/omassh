use super::{
    fs::{Kind, Side},
    transfer::{CopySpec, Outcome},
    worker::{Event, Launch, Request},
};
use crate::catalog::{Catalog, Host, Profile};
use crate::{connect, mock};

#[test]
fn only_one_path_component_can_cross_between_panes() {
    for name in [
        ".",
        "..",
        "a/b",
        "/escape",
        r"..\foo",
        "name\nother",
        "file\x1b[31m",
        "a\u{202e}b",
        "",
    ] {
        assert!(Side::Remote.join("/home", name).is_err());
        assert!(Side::Local.join("/home", name).is_err());
    }
    assert_eq!(
        Side::Remote.join("/", "résumé $'.pdf").unwrap(),
        "/résumé $'.pdf"
    );
    // Windows has no way to keep a file under these names.
    for name in ["a*", "a:b", "what?", "NUL", "com1.txt", "dot."] {
        let kept = Side::Remote.join("/", name).is_ok();
        assert_eq!(kept, !cfg!(windows), "{name}");
    }
    assert_eq!(Side::Remote.parent("/home"), "/");
    assert_eq!(Side::Remote.parent("/"), "/");
}

fn plan(data: &Catalog, id: crate::Id) -> connect::Plan {
    connect::build(data, id, connect::Use::Files, Default::default()).unwrap()
}

#[test]
fn subsystem_keeps_inherited_route_without_a_terminal_or_forwarding() {
    let mut data = mock::sample();
    data.hosts.get_mut(&0).unwrap().profile.jump = "ops@edge.example".into();
    let original = connect::plan(&data, 0).unwrap().args;
    let args = plan(&data, 0).args;
    for flag in ["-i", "-J", "-l", "--"] {
        let pair = original.windows(2).find(|p| p[0] == flag).unwrap();
        assert!(args.windows(2).any(|p| p == pair))
    }
    for arg in [
        "-s",
        "-T",
        "ClearAllForwardings=yes",
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "ControlPath=none",
        "ForwardAgent=no",
    ] {
        assert!(args.iter().any(|v| v == arg))
    }
    assert_eq!(args.last().unwrap(), "sftp");
    assert!(!args.iter().any(|v| v == "-tt" || v == "-N"))
}

fn event(w: &super::worker::Worker) -> Event {
    futures_lite::future::block_on(futures_lite::future::or(
        async { w.events.recv().await.expect("worker stopped") },
        async {
            async_io::Timer::after(std::time::Duration::from_secs(15)).await;
            panic!("event timed out")
        },
    ))
}

/// Something a copy has to step over, never follow.
fn link(to: &std::path::Path, at: &std::path::Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, at).unwrap();
    // A symbolic link needs special rights on Windows. A junction does not.
    #[cfg(windows)]
    assert!(
        std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([at, to])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
#[ignore = "requires OpenSSH and private loopback sockets"]
fn loopback_sftp_transfers_and_recovers() {
    use super::{transfer::Cancel, worker};
    use omassh_loopback::{CLIENT, Login, Server};
    use std::fs;
    let temp = omassh_loopback::scratch();
    let profile = tempfile::tempdir_in(temp.path()).unwrap();
    let local = tempfile::tempdir_in(temp.path()).unwrap();
    let dir = local.path();
    let server = Server::start(profile.path(), Login::Key);
    let port = server.port;
    let mut catalog = Catalog::default();
    let id = catalog.allocate();
    catalog.put_host(
        id,
        Host {
            name: "loopback".into(),
            addr: "127.0.0.1".into(),
            port: Some(port),
            profile: Profile {
                user: "tester".into(),
                key: profile.path().join("test-key").to_str().unwrap().into(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let mut args = plan(&catalog, id).args;
    args.splice(
        0..0,
        [
            "-F".into(),
            profile.path().join("ssh_config").into_os_string(),
        ],
    );
    let launch = Launch {
        client: CLIENT.into(),
        args,
        saved: None,
        login: String::new(),
    };
    let w = worker::start(launch.clone()).unwrap();
    let remote = match event(&w) {
        Event::Ready(path) => path,
        e => panic!("{e:?}"),
    };
    // The server Windows borrows spells this folder its own way.
    #[cfg(unix)]
    assert_eq!(remote, server.files.to_str().unwrap());
    let root = dir.to_str().unwrap();
    let send = |from: Side, name: &str, kind, approved, cancel_after_start| {
        let (a, b) = if from == Side::Local {
            (root, remote.as_str())
        } else {
            (remote.as_str(), root)
        };
        let spec = CopySpec {
            from,
            source_dir: a.into(),
            destination_dir: b.into(),
            name: name.into(),
            kind,
        };
        let cancel = Cancel::default();
        w.requests
            .try_send(Request::Copy(1, spec, approved, cancel.clone()))
            .unwrap();
        loop {
            match event(&w) {
                Event::Progress(_, _) => {
                    if cancel_after_start {
                        cancel.set()
                    }
                }
                Event::Finished(_, result, p) => return (result, p),
                e => panic!("{e:?}"),
            }
        }
    };
    let upload = Side::Local;
    let download = Side::Remote;
    let name = "data $' [λ].bin";
    let file = dir.join(name);
    let data = (0..400_123).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    fs::write(&file, &data).unwrap();
    assert_eq!(send(upload, name, Kind::File, None, false).0, Outcome::Done);
    fs::write(&file, b"keep").unwrap();
    let Outcome::Confirm(target) = send(download, name, Kind::File, None, false).0 else {
        panic!("missing overwrite review")
    };
    assert_eq!(fs::read(&file).unwrap(), b"keep");
    assert_eq!(
        send(download, name, Kind::File, Some(target), false).0,
        Outcome::Done
    );
    assert_eq!(fs::read(&file).unwrap(), data);
    fs::write(&file, vec![7; 12 * 1024 * 1024]).unwrap();
    let Outcome::Confirm(target) = send(upload, name, Kind::File, None, false).0 else {
        panic!("missing remote overwrite review")
    };
    assert_eq!(
        send(upload, name, Kind::File, Some(target), true).0,
        Outcome::Cancelled
    );
    w.requests
        .try_send(Request::List(download, remote.clone()))
        .unwrap();
    let Event::Listed(_, _, Ok(list)) = event(&w) else {
        panic!("listing failed")
    };
    assert_eq!(list.entries.len(), 1);
    assert_eq!(list.entries[0].info.size, data.len() as u64);
    assert_eq!(
        send(upload, name, Kind::File, Some(target), false).0,
        Outcome::Done
    );
    fs::write(&file, b"keep").unwrap();
    let Outcome::Confirm(target) = send(download, name, Kind::File, None, false).0 else {
        panic!("missing local overwrite review")
    };
    assert_eq!(
        send(download, name, Kind::File, Some(target), true).0,
        Outcome::Cancelled
    );
    assert_eq!(fs::read(&file).unwrap(), b"keep");
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    fs::write(&file, b"unexpected change").unwrap();
    assert!(matches!(
        send(download, name, Kind::File, Some(target), false).0,
        Outcome::Confirm(_)
    ));
    let tree = dir.join("project");
    fs::create_dir_all(tree.join("src/empty")).unwrap();
    fs::write(tree.join("src/data"), b"contents").unwrap();
    fs::write(tree.join("zero"), b"").unwrap();
    link(&tree, &tree.join("loop"));
    let (out, p) = send(upload, "project", Kind::Folder, None, false);
    assert_eq!(out, Outcome::Done);
    assert_eq!((p.files, p.bytes, p.skipped), (2, 8, 1));
    fs::rename(&tree, dir.join("original")).unwrap();
    assert_eq!(
        send(download, "project", Kind::Folder, None, false).0,
        Outcome::Done
    );
    assert!(tree.join("src/empty").is_dir());
    assert_eq!(fs::read(tree.join("src/data")).unwrap(), b"contents");
    fs::write(tree.join("extra"), b"local").unwrap();
    let Outcome::Confirm(folder) = send(download, "project", Kind::Folder, None, false).0 else {
        panic!("missing merge review")
    };
    assert_eq!(
        send(download, "project", Kind::Folder, Some(folder), false).0,
        Outcome::Done
    );
    assert_eq!(fs::read(tree.join("extra")).unwrap(), b"local");
    assert!(matches!(
        send(download, "missing", Kind::File, None, false).0,
        Outcome::Failed(_)
    ));
    w.requests.close();
    w.closed.recv_blocking().unwrap();
    // A new connection can inspect the same files. No job is replayed.
    let reconnect = worker::start(launch).unwrap();
    assert!(matches!(event(&reconnect), Event::Ready(_)));
    reconnect
        .requests
        .try_send(Request::List(download, remote.clone()))
        .unwrap();
    let Event::Listed(_, _, Ok(restored)) = event(&reconnect) else {
        panic!("missing listing")
    };
    assert_eq!(restored.entries.len(), 2);
    server.stop();
    assert!(matches!(event(&reconnect), Event::Offline(_)));
}

fn spec(name: &str) -> CopySpec {
    CopySpec {
        from: Side::Local,
        source_dir: "/local".into(),
        destination_dir: "/remote".into(),
        name: name.into(),
        kind: Kind::File,
    }
}

fn file_info() -> super::fs::Info {
    super::fs::Info {
        kind: Kind::File,
        size: 40,
        mode: Some(0o600),
        modified: Some(1),
    }
}

#[test]
fn queue_stops_at_review_and_retry_never_inherits_overwrite_consent() {
    use super::queue::Queue;
    let mut q = Queue::default();
    q.enqueue(spec("first"));
    q.enqueue(spec("second"));
    q.enqueue(spec("third"));
    assert!(matches!(q.next(), Some(Request::Copy(1, _, None, _))));
    assert!(q.next().is_none());
    q.finish(1, Outcome::Confirm(file_info()), Default::default());
    assert!(q.next().is_none());
    q.approve(9);
    assert!(q.next().is_none());
    q.approve(1);
    let Some(Request::Copy(1, _, Some(_), cancel)) = q.next() else {
        panic!()
    };
    q.cancel(1);
    q.cancel(3);
    assert!(cancel.requested() && q.next().is_none());
    q.finish(1, Outcome::Cancelled, Default::default());
    q.retry(1);
    assert!(matches!(q.next(), Some(Request::Copy(2, _, None, _))));
    q.finish(2, Outcome::Failed("busy".into()), Default::default());
    assert!(matches!(q.next(), Some(Request::Copy(4, _, None, _))));
    q.disconnected();
    assert_eq!(q.pending(), 0);
    assert!(q.jobs.iter().all(|j| j.retryable()));
    q.clear();
    assert!(q.jobs.is_empty());
}

#[gpui::test]
fn files_keyboard_navigation_queues_and_restores_focus(cx: &mut gpui::TestAppContext) {
    use super::{
        Browser, Pane, Status,
        fs::{Entry, Listing},
        transfer::Progress,
    };
    use crate::{Cmd, Overlay, Shell};
    use gpui::Task;
    let (shell, cx) = cx.add_window_view(Shell::new);
    let (requests, rx) = async_channel::unbounded();
    let local = tempfile::tempdir().unwrap();
    let dir = local.path().to_str().unwrap().to_owned();
    let pane = |path: String| Pane {
        home: path.clone(),
        path,
        rows: Listing {
            entries: vec![
                Entry {
                    name: "src".into(),
                    info: super::fs::Info {
                        kind: Kind::Folder,
                        ..file_info()
                    },
                },
                Entry {
                    name: "file.txt".into(),
                    info: file_info(),
                },
            ],
            skipped: 0,
        },
        ..Default::default()
    };
    cx.simulate_keystrokes("l s");
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.files = Some(Browser {
                host: 0,
                name: "web-01".into(),
                route: "tester@web-01".into(),
                launch: Launch {
                    client: "ssh".into(),
                    args: vec![],
                    saved: None,
                    login: String::new(),
                },
                local: pane(dir.clone()),
                remote: pane("/srv".into()),
                active: Side::Remote,
                in_queue: false,
                queue: Default::default(),
                queue_scroll: Default::default(),
                status: Status::Ready,
                notice: None,
                requests,
                closed: async_channel::bounded(1).1,
                _listener: Task::ready(()),
            });
            s.dispatch(Cmd::Show(Overlay::Files), cx);
        })
    });
    cx.simulate_keystrokes("ctrl-c ctrl-x");
    assert!(rx.try_recv().is_err());
    cx.simulate_keystrokes("tab down c right enter");
    let Request::Copy(1, copy, None, _) = rx.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(copy.name, "file.txt");
    assert_eq!(copy.from, Side::Local);
    assert_eq!(copy.destination_dir, "/srv");
    assert!(matches!(rx.try_recv(),Ok(Request::List(Side::Remote,p)) if p=="/srv/src"));
    let event = |cx: &mut gpui::VisualTestContext, e| {
        cx.update(|_, cx| {
            shell.update(cx, |s, cx| {
                s.files.as_mut().unwrap().handle(e);
                cx.notify();
            })
        })
    };
    event(
        cx,
        Event::Listed(Side::Remote, "/srv/src".into(), Ok(Listing::default())),
    );
    event(
        cx,
        Event::Finished(1, Outcome::Confirm(file_info()), Progress::default()),
    );
    let activity = if cfg!(target_os = "macos") {
        "cmd-shift-a"
    } else {
        "ctrl-shift-a"
    };
    cx.simulate_keystrokes(activity);
    cx.simulate_keystrokes("tab");
    shell.read_with(cx, |s, _| assert_eq!(s.overlay, Some(Overlay::Activity)));
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Files));
        assert_eq!(s.files.as_ref().unwrap().queue.review().unwrap().id, 1);
    });
    cx.simulate_keystrokes("enter c");
    assert!(rx.try_recv().is_err());
    cx.simulate_keystrokes("escape q r");
    let Request::Copy(2, retry, None, _) = rx.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(retry.destination_dir, "/srv");
    event(
        cx,
        Event::Finished(2, Outcome::Confirm(file_info()), Progress::default()),
    );
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    });
    assert!(matches!(rx.try_recv(), Ok(Request::Copy(2, _, Some(_), _))));
    cx.simulate_keystrokes("escape");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, None);
        assert_eq!(s.ws.sessions[&1].input, "ls");
        assert_eq!(s.files.as_ref().unwrap().queue.pending(), 1);
    });
    cx.simulate_keystrokes(activity);
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        let b = s.files.as_ref().unwrap();
        assert!(b.in_queue);
        assert_eq!(b.queue.selected().unwrap().id, 2);
    });
    cx.simulate_keystrokes(activity);
    shell.read_with(cx, |s, _| assert!(s.overlay.is_none()));
    event(cx, Event::Finished(2, Outcome::Done, Progress::default()));
    assert!(rx.try_recv().is_err());
    let bounds = cx.debug_bounds("Return to Files").unwrap();
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Files));
        assert_eq!(s.files.as_ref().unwrap().remote.path, "/srv/src");
    });
}
