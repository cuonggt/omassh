//! Deterministic data for exercising the shell. Input is never passed to a shell.
use crate::catalog::{Catalog, Connection, Credential, Group, Host, Method, Profile};

pub const PRODUCTION: usize = 9;
pub const EAST: usize = 10;
pub const EUROPE: usize = 11;
pub const STAGING: usize = 12;
pub const PERSONAL: usize = 13;
pub const DEPLOY: usize = 14;

pub fn sample() -> Catalog {
    let mut data = Catalog::default();
    for (name, user, addr, group, tags) in [
        ("web-01", "", "10.0.1.11", EAST, "api nginx"),
        ("worker-02", "ops", "10.0.1.24", EAST, "redis jobs"),
        ("db-01", "postgres", "10.0.2.10", EAST, "postgres data"),
        ("edge-01", "ops", "10.1.3.17", EUROPE, "gateway"),
        ("web-02", "", "10.1.3.18", EUROPE, "api nginx"),
        ("web-stage", "", "192.0.2.18", STAGING, "api preview"),
        ("build-01", "", "192.0.2.35", STAGING, "ci runner"),
        ("homelab", "", "192.0.2.46", PERSONAL, "linux"),
        ("studio", "", "192.0.2.56", PERSONAL, "media"),
    ] {
        let id = data.allocate();
        data.hosts.insert(
            id,
            Host {
                name: name.into(),
                addr: addr.into(),
                tags: tags.split_whitespace().map(String::from).collect(),
                profile: Profile {
                    group: Some(group),
                    user: user.into(),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
    }
    for (name, group, credential, jump) in [
        ("Production", None, Some(DEPLOY), ""),
        ("US East", Some(PRODUCTION), None, "edge-01"),
        ("Europe", Some(PRODUCTION), None, ""),
        ("Staging", None, Some(DEPLOY + 1), ""),
        ("Personal", None, Some(DEPLOY + 2), ""),
    ] {
        let id = data.allocate();
        data.groups.insert(
            id,
            Group {
                name: name.into(),
                profile: Profile {
                    group,
                    credential,
                    jump: jump.into(),
                    ..Default::default()
                },
            },
        );
    }
    for (name, method, user, key) in [
        ("Prod deploy", Method::Key, "deploy", "~/.ssh/prod_ed25519"),
        ("Development", Method::Agent, "dev", ""),
        ("Home lab", Method::Password, "alex", ""),
    ] {
        let id = data.allocate();
        data.credentials.insert(
            id,
            Credential {
                name: name.into(),
                method,
                secret: None,
                user: user.into(),
                key: key.into(),
            },
        );
    }
    data
}

#[derive(Clone, Copy)]
pub enum Ink {
    Text,
    Dim,
    Success,
    Blue,
    Accent,
    Warn,
}
use Ink::*;
pub type Line = Vec<(Ink, String)>;
pub struct Session {
    /// None for a shell on this computer, which belongs to no saved host.
    pub host: Option<usize>,
    pub connection: Connection,
    pub name: String,
    pub unread: bool,
    pub last_find: String,
    pub input: String,
    pub lines: Vec<Line>,
    pub path: &'static str,
    history: Vec<String>,
    position: usize,
    draft: String,
}

impl Session {
    pub fn title(&self) -> &str {
        if self.name.is_empty() {
            &self.connection.name
        } else {
            &self.name
        }
    }

    pub fn new(index: usize, connection: Connection) -> Self {
        let mut s = Self::empty(Some(index), connection);
        s.seed(index);
        s
    }
    pub fn empty(index: Option<usize>, connection: Connection) -> Self {
        Self {
            host: index,
            connection,
            name: String::new(),
            unread: false,
            last_find: String::new(),
            input: String::new(),
            lines: vec![],
            path: match index {
                Some(0) => "/srv/api",
                Some(1) => "/srv/queue",
                Some(2) => "/var/lib/postgresql",
                _ => "~",
            },
            history: vec![],
            position: 0,
            draft: String::new(),
        }
    }
    fn seed(&mut self, index: usize) {
        let s = self;
        s.line(
            Dim,
            format!(
                "Last login: Mon Dec 21 14:{:02}:16 from 10.0.0.5",
                index % 60
            ),
        );
        s.line(Text, "");
        if index < 3 {
            for command in match index {
                0 => ["uptime", "docker compose ps", "tail -6 access.log"],
                1 => ["hostname", "uptime", "jobs"],
                _ => ["whoami", "uptime", "df -h"],
            } {
                s.input = command.into();
                s.submit();
            }
        } else {
            s.line(
                Success,
                format!("Connected to {} ({})", s.connection.name, s.connection.addr),
            );
            s.line(Text, "");
        }
    }
    pub fn prompt(&self) -> Line {
        let h = &self.connection;
        vec![
            (Success, format!("{}@{} ", h.user, h.name)),
            (Blue, format!("{} ", self.path)),
            (Accent, "❯ ".into()),
            (Text, self.input.clone()),
        ]
    }
    fn line(&mut self, color: Ink, value: impl Into<String>) {
        self.lines.push(vec![(color, value.into())])
    }
    pub fn recall(&mut self, back: bool) {
        if self.position == self.history.len() {
            self.draft = self.input.clone()
        }
        self.position = if back {
            self.position.saturating_sub(1)
        } else {
            (self.position + 1).min(self.history.len())
        };
        self.input = self
            .history
            .get(self.position)
            .unwrap_or(&self.draft)
            .clone();
    }
    pub fn submit(&mut self) {
        self.lines.drain(..self.lines.len().saturating_sub(490));
        self.lines.push(self.prompt());
        let h = &self.connection;
        let command = std::mem::take(&mut self.input);
        let query = command.trim();
        if !query.is_empty() {
            self.history.push(query.into());
        }
        if self.history.len() > 100 {
            self.history.remove(0);
        }
        self.position = self.history.len();
        self.draft.clear();
        match query {
            "clear" => {
                self.lines.clear();
                return;
            }
            "help" => self.line(
                Blue,
                concat!(
                    "Mock commands: hostname, whoami, pwd, uptime, ls, df -h, ",
                    "jobs, logs, docker compose ps, clear, exit"
                ),
            ),
            "whoami" => self.line(Text, h.user.clone()),
            "hostname" => self.line(Text, h.name.clone()),
            "pwd" => self.line(Text, self.path),
            "ls" | "ls -la" => {
                self.line(Blue, "config    logs    releases    shared    compose.yml")
            }
            "uptime" => self.line(Text, " 14:28:03 up 47 days,  load: 0.12, 0.16, 0.09"),
            "df -h" => {
                self.line(Dim, "Filesystem      Size   Used  Avail  Use%  Mounted on");
                self.line(Text, "/dev/vda1       200G    74G   126G   37%  /");
            }
            "docker compose ps" => {
                self.line(Dim, "NAME      IMAGE         STATUS       PORTS");
                for (n, img, port) in [
                    ("api-1", "api:2.14.0", "8080/tcp"),
                    ("api-2", "api:2.14.0", "8081/tcp"),
                    ("cache", "redis:7.4", "6379/tcp"),
                    ("proxy", "nginx:1.27", "80/tcp"),
                ] {
                    self.lines.push(vec![
                        (Blue, format!("{n:<10}")),
                        (Text, format!("{img:<14}")),
                        (Success, "Up 3 days    ".into()),
                        (Text, port.into()),
                    ]);
                }
            }
            "jobs" => {
                for i in 0..8 {
                    self.lines.push(vec![
                        (Dim, format!("14:27:{:02}   ", i * 5)),
                        (Success, "DONE  ".into()),
                        (
                            Text,
                            format!("sync_inventory   #{}   {} ms", 7840 + i, 12 + i),
                        ),
                    ])
                }
            }
            "logs" | "tail -6 access.log" => {
                for (time, method, url, code, ms) in [
                    ("42", "GET", "/v1/orders", "200", 16),
                    ("43", "POST", "/v1/checkout", "201", 42),
                    ("45", "GET", "/healthz", "200", 2),
                    ("47", "GET", "/v1/catalog", "304", 8),
                    ("49", "GET", "/v1/orders", "200", 14),
                    ("52", "GET", "/healthz", "200", 2),
                ] {
                    self.lines.push(vec![
                        (Dim, format!("14:28:{time}  ")),
                        (
                            if method == "GET" { Blue } else { Accent },
                            format!("{method:<6}"),
                        ),
                        (Text, format!("{url:<19}")),
                        (if code == "304" { Warn } else { Success }, code.into()),
                        (Dim, format!("    {ms:>2} ms")),
                    ])
                }
            }
            "" => return,
            _ => self.line(
                Warn,
                "Sample terminal. Type help to see available commands.",
            ),
        }
        self.line(Text, "");
        self.lines.drain(..self.lines.len().saturating_sub(500));
    }
}

#[test]
fn history_preserves_the_current_draft() {
    let mut session = Session::new(0, sample().connect(0));
    session.input = "draft".into();
    session.recall(true);
    assert!(session.input.starts_with("tail"));
    session.recall(false);
    assert_eq!(session.input, "draft");
}
