//! Only run on explicit review actions. Resolve OpenSSH aliases before
//! choosing the network path. A proxy failure must never trigger local DNS
//! or a local TCP connection to the destination.
use super::*;
use crate::theme::*;
use async_io::{Async, Timer};
use futures_lite::{future, io::AsyncReadExt};
use std::{
    ffi::OsString,
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Open(u128),
    ViaJump,
    Refused,
    Unknown(&'static str),
}
use Status::*;

const ROUTE: Status = Unknown("Route unavailable");
const JUMP: Status = Unknown("Check jump login");
const TIMEOUT: Status = Unknown("Timed out");

struct Target {
    host: String,
    port: u16,
    jump: Option<String>,
    family: String,
}

fn parse_config(config: &str) -> Option<Target> {
    let field = |name: &str| {
        config.lines().find_map(|line| {
            let (key, value) = line.split_once(' ')?;
            (key == name).then(|| value.trim())
        })
    };
    if field("proxycommand").is_some_and(|v| v != "none") {
        return None;
    }
    let host = field("hostname")?;
    let port = field("port")?.parse().ok()?;
    if !form::valid_address(host) || port == 0 {
        return None;
    }
    Some(Target {
        host: host.trim_matches(['[', ']']).into(),
        port,
        jump: field("proxyjump").filter(|v| *v != "none").map(Into::into),
        family: field("addressfamily").unwrap_or("any").to_owned(),
    })
}

async fn resolve(client: &Path, args: &[OsString]) -> Option<Target> {
    let mut child = openssh::probe_command(client, "-G")
        .args(args)
        .stderr(async_process::Stdio::null())
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()?
        .take(65537)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    if bytes.len() > 65536 || !child.status().await.ok()?.success() {
        return None;
    }
    parse_config(std::str::from_utf8(&bytes).ok()?)
}

async fn direct(target: Target) -> Status {
    let addrs =
        blocking::unblock(move || (target.host.as_str(), target.port).to_socket_addrs()).await;
    let Ok(addrs) = addrs else {
        return Unknown("Name lookup failed");
    };
    let mut status = Unknown("No route");
    let start = Instant::now();
    for addr in addrs {
        if (target.family == "inet" && addr.is_ipv6())
            || (target.family == "inet6" && addr.is_ipv4())
        {
            continue;
        }
        match Async::<TcpStream>::connect(addr).await {
            Ok(_) => return Open(start.elapsed().as_millis()),
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => status = Refused,
            Err(_) => (),
        }
    }
    status
}

// ssh -G may bracket any host with an explicit port, including IPv4 and aliases.
fn jump_args(jump: &str) -> Option<Vec<OsString>> {
    let mut args = vec![];
    let address = if let Some((user, address)) = jump.split_once('@') {
        if user.is_empty() || !connect::valid_login(user) {
            return None;
        }
        args.extend(["-l".into(), user.into()]);
        address
    } else {
        jump
    };
    let host = if form::valid_address(address) {
        address
    } else {
        let (host, port) = address.rsplit_once(':')?;
        if port.parse::<u16>().ok()? == 0 {
            return None;
        }
        args.extend(["-p".into(), port.into()]);
        host
    };
    let host = host
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .unwrap_or(host);
    if !form::valid_address(host) {
        return None;
    }
    args.extend(["--".into(), host.into()]);
    Some(args)
}

async fn via_jump(client: &Path, config: &[OsString], target: &Target, jump: &str) -> Status {
    // A nested ProxyJump would spawn another SSH without these noninteractive
    // options. Leave chains and custom proxies unknown.
    let Some(hop) = jump_args(jump) else {
        return ROUTE;
    };
    let mut args = config.to_vec();
    for opt in [
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "UpdateHostKeys=no",
        "AddKeysToAgent=no",
        "ControlMaster=no",
        "ControlPath=none",
        "ForwardAgent=no",
        "ForwardX11=no",
        "PermitLocalCommand=no",
        "RemoteCommand=none",
        "ClearAllForwardings=yes",
        "ConnectTimeout=2",
        "RequestTTY=no",
        "ForkAfterAuthentication=no",
    ] {
        args.extend(["-o".into(), opt.into()]);
    }
    args.extend(hop);
    if !resolve(client, &args)
        .await
        .is_some_and(|t| t.jump.is_none())
    {
        return ROUTE;
    }
    let Ok(mut child) = openssh::probe_command(client, "-W")
        .arg(format!("[{}]:{}", target.host, target.port))
        .args(["-o", "ProxyCommand=none"])
        .args(args)
        .spawn()
    else {
        return JUMP;
    };
    // No stdin, no destination authentication. Only an SSH greeting counts.
    let mut prefix = [0; 4];
    if child
        .stdout
        .take()
        .unwrap()
        .read_exact(&mut prefix)
        .await
        .is_ok()
    {
        return if prefix == *b"SSH-" {
            ViaJump
        } else {
            Unknown("No SSH greeting")
        };
    }
    let mut error = String::new();
    let _ = child
        .stderr
        .take()
        .unwrap()
        .take(4096)
        .read_to_string(&mut error)
        .await;
    if error.contains("open failed: connect failed: Connection refused") {
        Refused
    } else {
        JUMP
    }
}

async fn check(client: &Path, args: &[OsString], expected_jump: bool) -> Status {
    future::or(
        async {
            let Some(target) = resolve(client, args).await else {
                return ROUTE;
            };
            if let Some(jump) = &target.jump {
                let config = if args.first().is_some_and(|arg| arg == "-F") {
                    &args[..2]
                } else {
                    &[]
                };
                via_jump(client, config, &target, jump).await
            } else if expected_jump {
                ROUTE
            } else {
                direct(target).await
            }
        },
        async {
            Timer::after(Duration::from_secs(3)).await;
            TIMEOUT
        },
    )
    .await
}

impl Shell {
    pub fn check_port(&mut self, cx: &mut Context<Self>) {
        let Some((host, _, _)) = self.review_target(self.overlay) else {
            return;
        };
        if self.checking.is_some() {
            return;
        }
        let (Ok(plan), Ok(client)) = (self.launch_plan(host), self.client()) else {
            return;
        };
        let client = client.to_owned();
        self.reachability = None;
        let check = cx.background_spawn(async move {
            check(&client, &plan.args, !plan.connection.jump.is_empty()).await
        });
        self.checking = Some(cx.spawn(async move |this, cx| {
            let status = check.await;
            let _ = this.update(cx, |s, cx| {
                s.checking = None;
                s.reachability = Some(status);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn probe_row(&self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let (message, color) = match self.reachability {
            Some(Open(0)) => ("TCP open  ·  <1 ms".into(), c.green),
            Some(Open(ms)) => (format!("TCP open  ·  {ms} ms"), c.green),
            Some(ViaJump) => ("SSH answered via jump".into(), c.green),
            Some(Refused) => ("Connection refused".into(), c.amber),
            Some(Unknown(reason)) => (format!("Unknown  ·  {reason}"), c.amber),
            None if self.checking.is_some() => ("Checking route…".into(), c.blue),
            None => ("Unchecked".into(), c.dim),
        };
        row()
            .gap(px(10.))
            .child(
                div()
                    .w(px(108.))
                    .text_color(rgb(c.muted))
                    .child("Reachability"),
            )
            .child(dot(color))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(color))
                    .child(message),
            )
            .child(spacer())
            .child(
                self.button("probe", "Check port", Cmd::Probe, cx)
                    .h(px(26.))
                    .px(px(7.))
                    .gap(px(6.))
                    .text_color(rgb(c.blue))
                    .child("Check port")
                    .child(key("P", c)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{jump_args, parse_config};

    #[test]
    fn a_proxy_or_invalid_route_never_becomes_a_direct_target() {
        let host = "hostname 127.0.0.1\nport 2222\n";
        assert!(parse_config(&format!("{host}proxycommand custom %h")).is_none());
        assert!(parse_config("hostname .\nport 22").is_none());
        assert!(parse_config("hostname alias\nport 0").is_none());
        let target = parse_config(&format!("{host}proxyjump ops@one,two\n")).unwrap();
        assert!(jump_args(target.jump.as_deref().unwrap()).is_none());
        for bad in [
            "-oProxyCommand=x",
            "bad user@host",
            "host:0",
            "host:65536",
            "user@host:22;evil",
            "",
        ] {
            assert!(jump_args(bad).is_none());
        }
    }

    #[test]
    fn ssh_config_aliases_and_bracketed_hops_keep_their_ports() {
        for (hop, host) in [("edge", "edge"), ("127.0.0.1", "127.0.0.1"), ("::1", "::1")] {
            let args = jump_args(&format!("alice@[{hop}]:2222")).unwrap();
            assert_eq!(args, ["-l", "alice", "-p", "2222", "--", host]);
        }
        let target = parse_config("hostname ::1\nport 23\nproxyjump none\n").unwrap();
        assert_eq!(target.host, "::1");
        assert_eq!(target.port, 23);
        assert!(target.jump.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn custom_proxy_and_unresolved_jump_do_not_touch_a_local_listener() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        for proxy in ["ProxyCommand false", "ProxyJump one,two", "ProxyJump none"] {
            let args = [
                "-F",
                "/dev/null",
                "-o",
                proxy,
                "-p",
                &port.to_string(),
                "--",
                "127.0.0.1",
            ]
            .map(Into::into);
            let result = futures_lite::future::block_on(super::check(
                std::path::Path::new("/usr/bin/ssh"),
                &args,
                true,
            ));
            assert_eq!(result, super::ROUTE);
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        }
    }
}
