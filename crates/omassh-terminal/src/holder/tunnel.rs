//! One detached owner per forward. Clients can ask for state or request
//! termination. No shell, terminal input, log replay or PID-based control.
use super::*;
use std::{sync::mpsc, thread, time::Instant};

const STATUS: u8 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    Port,
    Remote,
    Login,
    Trust,
    Network,
    Config,
    Timeout,
    Disconnected,
    Launch,
    Lost,
}

impl Failure {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Port => "Cannot bind the listening address. Check the port and permissions.",
            Self::Remote => {
                "The SSH server refused the remote port. Check forwarding permissions and port availability."
            }
            Self::Login => {
                "Authentication failed. Check the username and credential or unlock the key in your agent."
            }
            Self::Trust => {
                "Host key verification failed. Verify the fingerprint in an interactive login first."
            }
            Self::Network => {
                "SSH could not reach the host. Check its address, port and jump route."
            }
            Self::Config => "Check the OpenSSH configuration and forwarding options.",
            Self::Timeout => "SSH did not confirm forwarding before the startup deadline.",
            Self::Disconnected => "The SSH connection closed. Check the network before retrying.",
            Self::Launch => {
                "OpenSSH could not start the tunnel. Check the client and host settings."
            }
            Self::Lost => "The tunnel process is gone. Check the listening port before retrying.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TunnelState {
    Starting,
    Running,
    Stopped,
    Failed(Failure),
    Unavailable,
}

impl Endpoint {
    pub fn tunnel_state(&self, profile: &Path) -> TunnelState {
        let dir = self.dir(profile);
        let query = || -> Result<TunnelState> {
            private(&dir)?;
            if let Ok(data) = fs::read(dir.join("result")) {
                return Ok(serde_json::from_slice(&data)?);
            }
            if self.status(profile).is_some() {
                return Ok(TunnelState::Failed(Failure::Launch));
            }
            let (mut stream, _) = self.connect(profile, STATUS)?;
            let (kind, data) = receive(&mut stream, 128)?;
            ensure!(kind == STATUS, "Unexpected reply");
            Ok(serde_json::from_slice(&data)?)
        };
        match query() {
            Ok(state) => state,
            Err(e) if missing(&e) && matches!(dir.try_exists(), Ok(false)) => {
                TunnelState::Failed(Failure::Lost)
            }
            Err(_) => TunnelState::Unavailable,
        }
    }
}

#[derive(Default)]
struct Monitor {
    authenticated: bool,
    listening: bool,
    ready: bool,
    fault: Option<Failure>,
}

impl Monitor {
    // Consume only fixed diagnostics from the local OpenSSH client. A TCP
    // listener can appear before login, and -R must wait for the server ACK.
    fn line(&mut self, line: &str, remote: bool) {
        if self.ready {
            return;
        }
        if line.starts_with("Authenticated to ")
            || line.starts_with("debug1: Authentication succeeded")
        {
            self.authenticated = true;
        }
        if line.starts_with("debug1: Local forwarding listening on ") {
            self.listening = true;
        }
        if self.authenticated
            && (if remote {
                line.starts_with("debug1: remote forward success for:")
            } else {
                self.listening && line.starts_with("debug1: Entering interactive session.")
            })
        {
            self.ready = true;
        }
        use Failure::*;
        let issue = if line.contains("Host key verification failed")
            || line.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")
        {
            Trust
        } else if line.contains("remote port forwarding failed")
            || line.contains("remote forward failure")
        {
            Remote
        } else if line.starts_with("bind ")
            || line.contains("cannot listen to port")
            || line.contains("Could not request local forwarding")
        {
            Port
        } else if line.contains("Permission denied")
            || line.contains("Too many authentication failures")
            || line.contains("No more authentication methods")
        {
            Login
        } else if line.contains("Could not resolve hostname")
            || line.contains("connect to host")
            || line.contains("Connection timed out")
            // Microsoft's client gives only this when nothing listens there.
            || line.contains("Connection refused")
        {
            Network
        } else if line.contains("Bad configuration option") || line.contains("Bad forwarding") {
            Config
        } else {
            return;
        };
        self.fault = Some(issue);
    }
}

enum Event {
    Status(UnixStream),
    Stop(UnixStream),
    Data(Vec<u8>),
    Eof,
}

pub(super) fn run(
    dir: &Path,
    endpoint: Endpoint,
    program: &Path,
    args: &[OsString],
    password: Option<Password>,
) -> Result<()> {
    let listener = UnixListener::bind(dir.join("pty"))?;
    let (tx, rx) = mpsc::sync_channel(16);
    let control = tx.clone();
    thread::Builder::new()
        .name("tunnel-control".into())
        .spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let event = match server::authorize(&mut stream, &endpoint) {
                    Ok(STATUS) => Event::Status(stream),
                    Ok(STOP) => Event::Stop(stream),
                    _ => continue,
                };
                if control.send(event).is_err() {
                    break;
                }
            }
        })?;
    let remote = args.iter().any(|a| a == "-R");
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .env("LC_ALL", "C")
        .env("SSH_ASKPASS_REQUIRE", "never");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let channel = password.map(crate::askpass::Channel::open).transpose()?;
    if let Some(channel) = &channel {
        channel.configure_process(&mut command)
    }
    let mut child = command.spawn()?;
    let mut stderr = child.stderr.take().context("Missing tunnel diagnostics")?;
    let reader = thread::Builder::new()
        .name("tunnel-events".into())
        .spawn(move || {
            let mut bytes = [0; 4096];
            loop {
                match stderr.read(&mut bytes) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.send(Event::Data(bytes[..n].to_vec())).is_err() {
                            return;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let _ = tx.send(Event::Eof);
        });
    if let Err(e) = reader {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e.into());
    }
    let mut monitor = Monitor::default();
    let mut line = Vec::new();
    let mut stop = None;
    let started = Instant::now();
    let mut exited = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(Event::Status(mut stream)) => {
                let state = if monitor.ready {
                    TunnelState::Running
                } else {
                    TunnelState::Starting
                };
                let _ = send(&mut stream, STATUS, &serde_json::to_vec(&state)?);
            }
            Ok(Event::Stop(stream)) => {
                stop = Some(stream);
                break;
            }
            Ok(Event::Data(bytes)) => {
                for b in bytes {
                    if b == b'\n' {
                        monitor.line(&String::from_utf8_lossy(&line), remote);
                        line.clear();
                    } else if line.len() < 4096 {
                        line.push(b)
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => (),
        }
        if !monitor.ready && started.elapsed() > Duration::from_secs(35) {
            monitor.fault = Some(Failure::Timeout);
            break;
        }
        // Give the reader time to drain a failed child's final diagnostics.
        if child.try_wait()?.is_some()
            && exited.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(500)
        {
            break;
        }
    }
    if child.try_wait()?.is_none() {
        let _ = child.kill();
    }
    child.wait()?;
    let state = if stop.is_some() {
        TunnelState::Stopped
    } else if monitor.ready {
        TunnelState::Failed(Failure::Disconnected)
    } else {
        TunnelState::Failed(monitor.fault.unwrap_or(Failure::Launch))
    };
    let mut result = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut result, &state)?;
    result.persist(dir.join("result"))?;
    fs::write(dir.join("exit"), b"null")?;
    if let Some(stream) = stop {
        farewell(stream, b"null");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readiness_requires_authentication_and_the_correct_forward_ack() {
        let mut m = Monitor::default();
        m.line("debug1: Entering interactive session.", false);
        assert!(!m.ready);
        m.line(
            "Authenticated to fixture ([127.0.0.1]:22) using publickey.",
            true,
        );
        m.line("debug1: Entering interactive session.", true);
        assert!(!m.ready);
        m.line(
            "debug1: remote forward success for: listen 8080, connect localhost:80",
            true,
        );
        assert!(m.ready);
    }

    #[test]
    fn a_host_that_is_not_there_is_a_network_problem_in_every_clients_words() {
        for line in [
            "ssh: connect to host 127.0.0.1 port 1: Connection refused",
            "banner exchange: Connection to UNKNOWN port -1: Connection refused\r",
            "ssh: Could not resolve hostname nowhere: No such host is known. \r",
        ] {
            let mut m = Monitor::default();
            m.line(line, false);
            assert_eq!(m.fault, Some(Failure::Network), "{line}");
        }
    }
}
