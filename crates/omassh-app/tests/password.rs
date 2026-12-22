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
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        let ready = cx.update(|cx| view.read(cx).visible_text().contains("omassh $"));
        if ready {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "OpenSSH never reached the remote prompt"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
    cx.update(|cx| view.update(cx, |t, _| t.stop()));
    drop(server.stdin.take());
    assert!(server.wait().unwrap().success());
}
