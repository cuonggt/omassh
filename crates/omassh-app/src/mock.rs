//! Deterministic data for exercising the shell. Input is never passed to a shell.
pub struct Host {
    pub name: &'static str,
    pub user: &'static str,
    pub addr: &'static str,
    pub group: &'static str,
    pub tags: &'static str,
}

const fn host(
    name: &'static str,
    user: &'static str,
    addr: &'static str,
    group: &'static str,
    tags: &'static str,
) -> Host {
    Host {
        name,
        user,
        addr,
        group,
        tags,
    }
}

pub const HOSTS: &[Host] = &[
    host(
        "web-01",
        "deploy",
        "10.0.1.11",
        "Production / US East",
        "api nginx",
    ),
    host(
        "worker-02",
        "ops",
        "10.0.1.24",
        "Production / US East",
        "redis jobs",
    ),
    host(
        "db-01",
        "postgres",
        "10.0.2.10",
        "Production / US East",
        "postgres data",
    ),
    host(
        "edge-01",
        "ops",
        "10.1.3.17",
        "Production / Europe",
        "gateway",
    ),
    host(
        "web-02",
        "deploy",
        "10.1.3.18",
        "Production / Europe",
        "api nginx",
    ),
    host("web-stage", "dev", "192.0.2.18", "Staging", "api preview"),
    host("build-01", "dev", "192.0.2.35", "Staging", "ci runner"),
    host("homelab", "alex", "192.0.2.46", "Personal", "linux"),
    host("studio", "alex", "192.0.2.56", "Personal", "media"),
];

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
    pub host: usize,
    pub input: String,
    pub lines: Vec<Line>,
    pub path: &'static str,
    history: Vec<String>,
    position: usize,
    draft: String,
}

impl Session {
    pub fn new(index: usize) -> Self {
        let host = &HOSTS[index];
        let mut s = Self {
            host: index,
            input: String::new(),
            lines: vec![],
            path: match index {
                0 => "/srv/api",
                1 => "/srv/queue",
                2 => "/var/lib/postgresql",
                _ => "~",
            },
            history: vec![],
            position: 0,
            draft: String::new(),
        };
        s.line(
            Dim,
            format!("Last login: Mon Dec 21 14:0{}:16 from 10.0.0.5", index),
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
                format!("Connected to {} ({})", host.name, host.addr),
            );
            s.line(Text, "");
        }
        s
    }
    pub fn prompt(&self) -> Line {
        let h = &HOSTS[self.host];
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
        let h = &HOSTS[self.host];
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
            "whoami" => self.line(Text, h.user),
            "hostname" => self.line(Text, h.name),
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
    let mut session = Session::new(0);
    session.input = "draft".into();
    session.recall(true);
    assert!(session.input.starts_with("tail"));
    session.recall(false);
    assert_eq!(session.input, "draft");
}
