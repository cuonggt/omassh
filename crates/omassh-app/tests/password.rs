#![cfg(unix)]
// Exercise the packaged askpass entry point with a one-use fixture secret.
// The test never accesses the operator's keychain, ssh config or agent.
use omassh_terminal::{Rgb, TerminalView, Theme, askpass::Password};
use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[gpui::test]
#[ignore = "requires Go, OpenSSH, a local PTY and loopback"]
fn a_saved_password_opens_a_verified_loopback_shell(cx: &mut gpui::TestAppContext) {
    loopback(cx, Mode::Interactive);
}

#[gpui::test]
#[ignore = "requires Go, OpenSSH, a local PTY and loopback"]
fn reattach_restores_the_same_shell_and_output_while_away(cx: &mut gpui::TestAppContext) {
    loopback(cx, Mode::Persistent);
}

fn wait_for(
    cx: &mut gpui::TestAppContext,
    view: &gpui::Entity<TerminalView>,
    check: impl Fn(&TerminalView) -> bool,
) {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if cx.update(|cx| check(view.read(cx))) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "Timed out in state {:?}",
            cx.update(|cx| view.read(cx).state)
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[gpui::test]
#[ignore = "requires Go, OpenSSH and loopback"]
fn a_verified_tunnel_uses_the_one_time_password_channel(cx: &mut gpui::TestAppContext) {
    loopback(cx, Mode::Tunnel);
}

enum Mode {
    Interactive,
    Persistent,
    Tunnel,
}

fn loopback(cx: &mut gpui::TestAppContext, mode: Mode) {
    use omassh_terminal::holder::{Endpoint, State};
    use std::os::unix::fs::DirBuilderExt;
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let server = tmp.path().join("sshd");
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
    let home = tmp.path().join("private");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&home)
        .unwrap();
    let mut server = Command::new(server)
        .arg("--password")
        .current_dir(&home)
        .env("PWD", &home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let password = Password {
        helper: env!("CARGO_BIN_EXE_omassh-app").into(),
        login: "tester@127.0.0.1".into(),
        value: zeroize::Zeroizing::new(lines.next().unwrap().unwrap()),
    };
    let port = lines.next().unwrap().unwrap();
    let theme = Theme {
        fg: Rgb::hex(0xffffff),
        bg: Rgb::hex(0),
        cursor: Rgb::hex(0xffffff),
        selection_bg: Rgb::hex(0x444444),
        palette16: [Rgb::hex(0xffffff); 16],
    };
    let args = [
        "-F",
        home.join("ssh_config").to_str().unwrap(),
        "-o",
        "PreferredAuthentications=password",
        "-o",
        "NumberOfPasswordPrompts=1",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "BatchMode=no",
        "-tt",
        "-l",
        "tester",
        "-p",
        &port,
        "--",
        "127.0.0.1",
    ]
    .map(Into::into);
    cx.executor().allow_parking();

    if matches!(mode, Mode::Tunnel) {
        use omassh_terminal::holder::TunnelState;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let bind = listener.local_addr().unwrap().port();
        let mut args = Vec::from(args);
        let tty = args.iter().position(|arg| arg == "-tt").unwrap();
        args.splice(
            tty..=tty,
            [
                "-v",
                "-T",
                "-N",
                "-o",
                "ExitOnForwardFailure=yes",
                "-D",
                &format!("127.0.0.1:{bind}"),
            ]
            .map(std::ffi::OsString::from),
        );
        let endpoint = Endpoint::create();
        drop(listener);
        endpoint
            .launch_tunnel(
                &home,
                Path::new(env!("CARGO_BIN_EXE_omassh-app")),
                Path::new("/usr/bin/ssh"),
                &args,
                Some(password),
            )
            .unwrap();
        let start = Instant::now();
        let state = loop {
            let status = endpoint.tunnel_state(&home);
            if matches!(status, TunnelState::Running | TunnelState::Failed(_))
                || start.elapsed() > Duration::from_secs(7)
            {
                break status;
            }
            std::thread::sleep(Duration::from_millis(30));
        };
        endpoint.end(&home).unwrap();
        endpoint.forget(&home);
        assert_eq!(state, TunnelState::Running);
    } else if matches!(mode, Mode::Persistent) {
        let endpoint = Endpoint::create();
        endpoint
            .launch(
                &home,
                Path::new(env!("CARGO_BIN_EXE_omassh-app")),
                Path::new("/usr/bin/ssh"),
                &args,
                Some(password),
                theme.clone(),
            )
            .unwrap();
        let attach = |cx: &mut gpui::TestAppContext, starting| {
            cx.update(|cx| {
                TerminalView::attach(&home, endpoint.clone(), starting, theme.clone(), 14, cx)
                    .unwrap()
            })
        };
        let first = attach(cx, true);
        wait_for(cx, &first, |t| {
            t.state == State::Live && t.visible_text().contains("omassh $")
        });
        cx.update(|cx| {
            first.update(cx, |t, cx| {
                t.input(
                    b"session=$$; echo before=$$; sleep 1; echo away=$((20+22))\r",
                    cx,
                )
            })
        });
        wait_for(cx, &first, |t| {
            t.visible_text().lines().any(|s| s.starts_with("before="))
        });
        let pid = cx.update(|cx| {
            first
                .read(cx)
                .visible_text()
                .lines()
                .find_map(|s| s.strip_prefix("before=")?.trim().parse::<u32>().ok())
                .unwrap()
        });
        cx.update(|cx| first.update(cx, |t, _| t.stop()));
        drop(first);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(1250));
        let second = attach(cx, false);
        wait_for(cx, &second, |t| {
            t.state == State::Live && t.visible_text().contains("away=42")
        });
        cx.update(|cx| second.update(cx, |t, cx| t.input(b"echo after=$session/$$\r", cx)));
        wait_for(cx, &second, |t| {
            t.visible_text().contains(&format!("after={pid}/{pid}"))
        });
        // A second viewer must not steal the first viewer's input channel.
        let busy = attach(cx, false);
        wait_for(cx, &busy, |t| t.state == State::Unavailable);
        cx.update(|cx|second.update(cx,|t,cx|t.input(
            b"printf '\\033[?1049h\\033[Hfull-%s' screen; read resume; printf '\\033[?1049l'; echo returned-$resume\r",cx
        )));
        wait_for(cx, &second, |t| t.visible_text().contains("full-screen"));
        cx.update(|cx| second.update(cx, |t, _| t.stop()));
        drop(second);
        cx.run_until_parked();
        let third = attach(cx, false);
        wait_for(cx, &third, |t| {
            t.state == State::Live && t.visible_text().contains("full-screen")
        });
        cx.update(|cx| third.update(cx, |t, cx| t.input(b"primary\r", cx)));
        wait_for(cx, &third, |t| {
            let text = t.visible_text();
            text.contains("returned-primary") && text.contains(&format!("after={pid}/{pid}"))
        });
        endpoint.end(&home).unwrap();
        wait_for(cx, &third, |t| matches!(t.state, State::Ended(_)));
        let ended = attach(cx, false);
        wait_for(cx, &ended, |t| matches!(t.state, State::Ended(_)));
        endpoint.forget(&home);
        let missing = attach(cx, false);
        wait_for(cx, &missing, |t| t.state == State::Lost);
    } else {
        let view = cx.update(|cx| {
            TerminalView::open(
                Path::new("/usr/bin/ssh"),
                &args,
                Some(password),
                theme,
                14,
                cx,
            )
            .unwrap()
        });
        wait_for(cx, &view, |t| t.visible_text().contains("omassh $"));
        cx.update(|cx| view.update(cx, |t, _| t.stop()));
    }
    drop(server.stdin.take());
    assert!(server.wait().unwrap().success());
}
