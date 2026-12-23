//! A saved rule is independent of its running copy. OpenSSH accepts a
//! single bracket-aware argument, never arbitrary flags or a shell command.
use crate::catalog::Id;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv6Addr};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Forward {
    #[default]
    Local,
    Remote,
    Dynamic,
}

impl Forward {
    pub const ALL: [Self; 3] = [Self::Local, Self::Remote, Self::Dynamic];
    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::Remote => "Remote",
            Self::Dynamic => "Dynamic",
        }
    }
    pub fn flag(self) -> &'static str {
        match self {
            Self::Local => "-L",
            Self::Remote => "-R",
            Self::Dynamic => "-D",
        }
    }
    pub fn explanation(self) -> &'static str {
        match self {
            Self::Local => "Listen on this computer. The SSH host connects to the destination.",
            Self::Remote => {
                "Listen on the SSH host. This computer connects to the destination. The server controls the actual bind address."
            }
            Self::Dynamic => {
                "Listen on this computer as a SOCKS proxy. Each client chooses its destination through the SSH host."
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tunnel {
    pub host: Id,
    pub kind: Forward,
    pub listen: String,
    pub listen_port: u16,
    pub dest: String,
    pub dest_port: u16,
}

pub(crate) fn pair(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn valid_host(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok()
        || host.trim_end_matches('.').split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        }) && !host.ends_with("..")
}

pub fn parse_endpoint(value: &str, listen: bool) -> Option<(String, u16)> {
    let (host, port) = match value.rsplit_once(':') {
        Some((host, port)) => (host, port),
        None if listen => ("127.0.0.1", value),
        _ => return None,
    };
    if !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port = port.parse::<u16>().ok().filter(|n| *n != 0)?;
    let host = if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        inner.parse::<Ipv6Addr>().ok()?;
        inner
    } else if host.contains(':') {
        return None;
    } else {
        host
    };
    if !valid_host(host) || (listen && host != "localhost" && host.parse::<IpAddr>().is_err()) {
        return None;
    }
    Some((host.into(), port))
}

impl Tunnel {
    pub fn listen_text(&self) -> String {
        pair(&self.listen, self.listen_port)
    }
    pub fn destination(&self) -> String {
        if self.kind == Forward::Dynamic {
            "SOCKS".into()
        } else {
            pair(&self.dest, self.dest_port)
        }
    }
    pub fn route(&self) -> String {
        format!("{} → {}", self.listen_text(), self.destination())
    }
    pub fn exposed(&self) -> bool {
        self.listen != "localhost"
            && !self
                .listen
                .parse::<IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    }
    pub fn spec(&self) -> Option<String> {
        let local = self.listen_text();
        parse_endpoint(&local, true)?;
        if self.kind == Forward::Dynamic {
            return (self.dest.is_empty() && self.dest_port == 0).then_some(local);
        }
        let target = self.destination();
        parse_endpoint(&target, false)?;
        Some(format!("{local}:{target}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forwarding_is_a_single_validated_argument() {
        assert_eq!(
            parse_endpoint("6432", true),
            Some(("127.0.0.1".into(), 6432))
        );
        for input in [
            "0",
            "65536",
            "*:-1",
            "::1:22",
            "a:b:c:2",
            "bad port:22",
            "-o:22",
            "/path:22",
            "abc:0",
            "a:+2",
            "[127.0.0.1]:2",
        ] {
            assert_eq!(parse_endpoint(input, false), None);
        }
        let mut t = Tunnel {
            host: 0,
            kind: Forward::Local,
            listen: "::1".into(),
            listen_port: 5555,
            dest: "fd00::2".into(),
            dest_port: 443,
        };
        assert_eq!(t.spec().unwrap(), "[::1]:5555:[fd00::2]:443");
        assert!(!t.exposed());
        t.listen = "0.0.0.0".into();
        assert!(t.exposed());
        t.kind = Forward::Dynamic;
        assert!(t.spec().is_none());
        t.dest.clear();
        t.dest_port = 0;
        assert_eq!(t.spec().unwrap(), "0.0.0.0:5555");
    }
}
