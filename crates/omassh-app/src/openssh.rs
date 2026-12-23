//! Resolve tools from this process's launch environment. Finder and a login
//! shell can have different PATHs and different agents. Don't source dotfiles,
//! change the process environment, or guess at other users' sockets.
use async_io::Timer;
use async_process::{Command, Stdio};
use futures_lite::{
    future,
    io::{self, AsyncRead, AsyncReadExt},
};
use std::{
    collections::HashSet,
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_secs(3);
const SSH: &str = if cfg!(windows) { "ssh.exe" } else { "ssh" };
const ADD: &str = if cfg!(windows) {
    "ssh-add.exe"
} else {
    "ssh-add"
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Path,
    Fallback,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Client {
    pub executable: PathBuf,
    pub version: String,
    pub source: Source,
}

impl Client {
    /// The one that comes with Windows. It finds its agent, a service, by a
    /// fixed name. Git's client looks for a socket, as clients do elsewhere.
    pub fn microsoft(&self) -> bool {
        self.version.starts_with("OpenSSH_for_Windows_")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Missing,
    Invalid,
    Failed,
    Timeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Available,
    Empty,
    NoSocket,
    Unreachable,
    MissingHelper,
    Failed,
    Timeout,
}

#[derive(Debug)]
pub struct Report {
    pub path: Option<OsString>,
    pub socket_set: bool,
    pub client: Result<Client, Problem>,
    pub helper: Option<PathBuf>,
    pub agent: Agent,
}

struct Environment {
    path: Option<OsString>,
    socket: Option<OsString>,
    fallback: Vec<PathBuf>,
}

impl Environment {
    fn current() -> Self {
        #[cfg(target_os = "macos")]
        let fallback = [
            "/usr/bin",
            "/opt/homebrew/opt/openssh/bin",
            "/usr/local/opt/openssh/bin",
            "/opt/homebrew/bin",
            "/usr/local/bin",
        ]
        .map(PathBuf::from)
        .to_vec();
        #[cfg(windows)]
        let fallback = vec![
            PathBuf::from(env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
                .join(r"System32\OpenSSH"),
            PathBuf::from(
                env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into()),
            )
            .join(r"Git\usr\bin"),
        ];
        #[cfg(not(any(target_os = "macos", windows)))]
        let fallback = ["/usr/bin", "/bin", "/usr/local/bin"]
            .map(PathBuf::from)
            .to_vec();
        Self {
            path: env::var_os("PATH"),
            socket: env::var_os("SSH_AUTH_SOCK").filter(|s| !s.is_empty()),
            fallback,
        }
    }

    fn directories(&self) -> Vec<(PathBuf, Source)> {
        let mut seen = HashSet::new();
        self.path
            .iter()
            .flat_map(env::split_paths)
            .map(|p| (p, Source::Path))
            .chain(self.fallback.iter().cloned().map(|p| (p, Source::Fallback)))
            // A blank PATH element normally searches the working directory.
            .filter(|(p, _)| p.is_absolute() && seen.insert(p.clone()))
            .collect()
    }

    async fn client(&self, dirs: &[(PathBuf, Source)]) -> Result<Client, Problem> {
        let mut problem = Problem::Missing;
        for (dir, source) in dirs {
            let executable = dir.join(SSH);
            if !executable_file(&executable) {
                continue;
            }
            let mut cmd = probe_command(&executable, "-V");
            // Version discovery doesn't need an agent.
            cmd.env_remove("SSH_AUTH_SOCK");
            let Ok(result) = run(cmd).await else {
                problem = Problem::Failed;
                continue;
            };
            if result.code == Some(0)
                && let Some(version) = version(&result.stderr).or_else(|| version(&result.stdout))
            {
                return Ok(Client {
                    executable,
                    version,
                    source: *source,
                });
            }
            problem = Problem::Invalid;
        }
        Err(problem)
    }

    async fn agent(&self, helper: Option<&Path>, service: bool) -> Agent {
        if self.socket.is_none() && !service {
            return Agent::NoSocket;
        }
        let Some(helper) = helper else {
            return Agent::MissingHelper;
        };
        let mut cmd = probe_command(helper, "-l");
        if let Some(socket) = &self.socket {
            cmd.env("SSH_AUTH_SOCK", socket);
        } else {
            cmd.env_remove("SSH_AUTH_SOCK");
        }
        match run(cmd).await {
            Ok(result) => result.agent_status(),
            Err(_) => Agent::Failed,
        }
    }

    async fn inspect(self, timeout: Duration) -> Report {
        let dirs = self.directories();
        let client = future::or(self.client(&dirs), async {
            Timer::after(timeout).await;
            Err(Problem::Timeout)
        })
        .await;
        // Prefer the helper from the selected installation. On Windows the
        // Microsoft and Git distributions may be talking to different agents.
        let helper = client
            .as_ref()
            .ok()
            .map(|c| c.executable.with_file_name(ADD))
            .filter(|p| executable_file(p))
            .or_else(|| {
                dirs.iter()
                    .map(|(dir, _)| dir.join(ADD))
                    .find(|p| executable_file(p))
            });
        let service = client.as_ref().is_ok_and(Client::microsoft);
        let agent = future::or(self.agent(helper.as_deref(), service), async {
            Timer::after(timeout).await;
            Agent::Timeout
        })
        .await;
        Report {
            path: self.path,
            socket_set: self.socket.is_some(),
            client,
            helper,
            agent,
        }
    }
}

pub async fn inspect() -> Report {
    Environment::current().inspect(TIMEOUT).await
}

fn executable_file(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    metadata.is_file()
}

pub fn find_tool(name: &str, client: Option<&Path>) -> Option<PathBuf> {
    let name = format!("{name}{}", env::consts::EXE_SUFFIX);
    client
        .map(|ssh| ssh.with_file_name(&name))
        .into_iter()
        .chain(
            Environment::current()
                .directories()
                .into_iter()
                .map(|(dir, _)| dir.join(&name)),
        )
        .find(|path| executable_file(path))
}

pub fn probe_command(program: &Path, flag: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.arg(flag)
        .env("LC_ALL", "C")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        use async_process::windows::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

// Never save or render raw process output. ssh-add -l may print fingerprints
// and comments. Only an exact empty-agent response disambiguates exit code 1.
struct Response {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Response {
    fn agent_status(&self) -> Agent {
        match self.code {
            Some(0) => Agent::Available,
            Some(2) => Agent::Unreachable,
            Some(1)
                if [&self.stdout, &self.stderr]
                    .iter()
                    .any(|line| line.trim_ascii() == b"The agent has no identities.") =>
            {
                Agent::Empty
            }
            _ => Agent::Failed,
        }
    }
}

// Drain both pipes concurrently, bounding memory even for a noisy wrapper.
// Dropping the probe on timeout kills and reaps the child, including when
// some descendant has inherited an open output pipe.
async fn prefix(mut pipe: impl AsyncRead + Unpin) -> io::Result<Vec<u8>> {
    let mut prefix = Vec::new();
    (&mut pipe).take(128).read_to_end(&mut prefix).await?;
    let mut rest = [0; 4096];
    while pipe.read(&mut rest).await? > 0 {
        future::yield_now().await;
    }
    Ok(prefix)
}

async fn run(mut cmd: Command) -> io::Result<Response> {
    let mut child = cmd.spawn()?;
    let (stdout, stderr) = future::zip(
        prefix(child.stdout.take().expect("piped stdout")),
        prefix(child.stderr.take().expect("piped stderr")),
    )
    .await;
    Ok(Response {
        code: child.status().await?.code(),
        stdout: stdout?,
        stderr: stderr?,
    })
}

// OpenSSH prints its version to stderr. Some wrappers redirect that to
// stdout. Keep only the client identifier, never an arbitrary banner.
fn version(bytes: &[u8]) -> Option<String> {
    let token = std::str::from_utf8(bytes)
        .ok()?
        .trim_start()
        .split([',', ' ', '\n', '\r'])
        .next()?;
    let release = token
        .strip_prefix("OpenSSH_for_Windows_")
        .or_else(|| token.strip_prefix("OpenSSH_"))?;
    let (major, suffix) = release.split_once('.')?;
    let (minor, patch) = suffix.split_once('p').unwrap_or((suffix, "0"));
    for field in [major, minor, patch] {
        if field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    Some(token.to_owned())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub fn isolated_report() -> Report {
    let client = Path::new(omassh_loopback::CLIENT);
    future::block_on(
        Environment {
            path: client.parent().map(Into::into),
            // Windows asks a well-known pipe when nothing names one, and that
            // is the agent of whoever runs this.
            socket: cfg!(windows).then(|| r"\\.\pipe\omassh-no-agent".into()),
            fallback: vec![],
        }
        .inspect(TIMEOUT),
    )
}
