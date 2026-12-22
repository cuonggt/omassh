#![cfg(unix)]
// No external endpoints, user SSH config, SSH agent or keychain.
use omassh_loopback::{Login, Server, free_port};
use omassh_terminal::holder::{Endpoint, Failure, TunnelState};
use std::{
    io::{Read, Write},
    net::TcpStream,
    os::unix::fs::DirBuilderExt,
    path::Path,
    thread,
    time::{Duration, Instant},
};

struct Guard<'a>(&'a Path, Endpoint);
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        if self.1.end(self.0).is_ok() {
            self.1.forget(self.0)
        }
    }
}
impl Guard<'_> {
    fn wait(&self, expected: TunnelState) {
        let start = Instant::now();
        loop {
            let status = self.1.tunnel_state(self.0);
            if status == expected {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(6)
                    && !matches!(status, TunnelState::Failed(_)),
                "wanted {expected:?}, got {status:?}"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
}

fn banner(port: u16, socks: Option<u16>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    if let Some(target) = socks {
        stream.write_all(&[5, 1, 0]).unwrap();
        let mut ok = [0; 2];
        stream.read_exact(&mut ok).unwrap();
        assert_eq!(ok, [5, 0]);
        let [hi, lo] = target.to_be_bytes();
        stream
            .write_all(&[5, 1, 0, 1, 127, 0, 0, 1, hi, lo])
            .unwrap();
        let mut response = [0; 10];
        stream.read_exact(&mut response).unwrap();
        assert_eq!(&response[..2], &[5, 0]);
    }
    let mut prefix = [0; 4];
    stream.read_exact(&mut prefix).unwrap();
    assert_eq!(&prefix, b"SSH-");
}

#[test]
#[ignore = "requires OpenSSH and loopback sockets"]
fn held_forwards_deliver_traffic_persist_failures_and_release_ports() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let dir = tmp.path().join("profile");
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let server = Server::start(&dir, Login::Key);
    let port = server.port;
    let launch = |flag: &str, bind: u16, user: &str| {
        let spec = if flag == "-D" {
            format!("127.0.0.1:{bind}")
        } else {
            format!("127.0.0.1:{bind}:127.0.0.1:{port}")
        };
        let args = [
            "-F",
            dir.join("ssh_config").to_str().unwrap(),
            "-i",
            dir.join("test-key").to_str().unwrap(),
            "-T",
            "-N",
            "-v",
            "-o",
            "BatchMode=yes",
            "-o",
            "ExitOnForwardFailure=yes",
            "-o",
            "ControlPath=none",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ServerAliveInterval=15",
            "-p",
            &port.to_string(),
            "-l",
            user,
            flag,
            &spec,
            "--",
            "127.0.0.1",
        ]
        .map(Into::into);
        let endpoint = Endpoint::create();
        endpoint
            .launch_tunnel(
                &dir,
                Path::new(env!("CARGO_BIN_EXE_omassh-app")),
                Path::new("/usr/bin/ssh"),
                &args,
                None,
            )
            .unwrap();
        Guard(&dir, endpoint)
    };
    for flag in ["-L", "-R", "-D"] {
        let bind = free_port();
        let tunnel = launch(flag, bind, "tester");
        tunnel.wait(TunnelState::Running);
        let token = serde_json::to_vec(&tunnel.1).unwrap();
        let restored: Endpoint = serde_json::from_slice(&token).unwrap();
        assert_eq!(restored.tunnel_state(&dir), TunnelState::Running);
        banner(bind, (flag == "-D").then_some(port));
        restored.end(&dir).unwrap();
        tunnel.wait(TunnelState::Stopped);
        let begin = Instant::now();
        while TcpStream::connect(("127.0.0.1", bind)).is_ok() {
            assert!(
                begin.elapsed() < Duration::from_secs(2),
                "listener still active"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
    for (flag, bind, user, reason) in [
        ("-L", port, "tester", Failure::Port),
        ("-R", port, "tester", Failure::Remote),
        ("-D", free_port(), "other", Failure::Login),
    ] {
        let tunnel = launch(flag, bind, user);
        tunnel.wait(TunnelState::Failed(reason));
        assert_eq!(tunnel.1.tunnel_state(&dir), TunnelState::Failed(reason));
    }
    let tunnel = launch("-L", free_port(), "tester");
    tunnel.wait(TunnelState::Running);
    server.stop();
    tunnel.wait(TunnelState::Failed(Failure::Disconnected));
}
