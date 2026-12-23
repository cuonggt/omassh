//! A user can explicitly choose a saved login on the connection review.
//! The child helper has no access to the keychain. It relays OpenSSH's own
//! prompt over a private, single-use socket instead of scraping terminal text.
use portable_pty::CommandBuilder;
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::{
    io::{self, Read, Write},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};
use zeroize::Zeroizing;

const SOCKET: &str = "OMASSH_PASSWORD_SOCKET";

pub struct Password {
    pub helper: PathBuf,
    pub login: String,
    pub value: Zeroizing<String>,
}
pub struct Channel {
    path: PathBuf,
    helper: PathBuf,
    _owner: Arc<()>,
}

impl Channel {
    pub fn open(password: Password) -> io::Result<Self> {
        if password.value.is_empty() || password.value.contains(['\0', '\r', '\n']) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let root = crate::sockets();
        #[cfg(unix)]
        let dir = {
            use std::os::unix::fs::PermissionsExt;
            tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir_in(root)?
        };
        #[cfg(windows)]
        let dir = {
            std::fs::create_dir_all(&root)?;
            tempfile::tempdir_in(root)?
        };
        let helper = password.helper.clone();
        let path = dir.path().join("prompt");
        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        let owner = Arc::new(());
        let live = Arc::downgrade(&owner);
        std::thread::Builder::new()
            .name("ssh-password".into())
            .spawn(move || {
                let _dir = dir;
                let until = Instant::now() + Duration::from_secs(45);
                while live.strong_count() > 0 && Instant::now() < until {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = answer(&mut stream, &password);
                            break;
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(25))
                        }
                        Err(_) => break,
                    }
                }
            })?;
        Ok(Self {
            path,
            helper,
            _owner: owner,
        })
    }

    pub fn configure_process(&self, cmd: &mut std::process::Command) {
        cmd.env("SSH_ASKPASS", &self.helper)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env(SOCKET, &self.path);
    }

    pub fn configure(&self, cmd: &mut CommandBuilder) {
        cmd.env("SSH_ASKPASS", &self.helper);
        cmd.env("SSH_ASKPASS_REQUIRE", "force");
        cmd.env(SOCKET, &self.path);
    }
}

fn answer(stream: &mut UnixStream, password: &Password) -> io::Result<()> {
    let mut prompt = String::new();
    // On macOS accept inherits the listener's nonblocking mode.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    (&mut *stream).take(4096).read_to_string(&mut prompt)?;
    if prompt.trim_end() == format!("{}'s password:", password.login) {
        stream.write_all(password.value.as_bytes())?;
    }
    Ok(())
}

fn relay(path: PathBuf) -> io::Result<()> {
    if std::env::var_os("SSH_ASKPASS_PROMPT").is_some() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let prompt = std::env::args_os()
        .nth(1)
        .ok_or(io::ErrorKind::InvalidInput)?;
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(prompt.to_string_lossy().as_bytes())?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(4096));
    stream.take(4096).read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() >= 4096 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut out = io::stdout().lock();
    out.write_all(&bytes)?;
    out.write_all(b"\n")?;
    out.flush()
}

pub fn run_if_requested() {
    if let Some(path) = std::env::var_os(SOCKET) {
        std::process::exit(if relay(path.into()).is_ok() { 0 } else { 1 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_requested_password_prompt_can_receive_a_reply() {
        for (prompt, expected) in [
            ("Confirm (yes/no)?", ""),
            ("other@host's password: ", ""),
            ("Enter passphrase for key: ", ""),
            ("tester@host's password: ", "disposable"),
        ] {
            let channel = Channel::open(Password {
                helper: std::env::current_exe().unwrap(),
                login: "tester@host".into(),
                value: Zeroizing::new("disposable".into()),
            })
            .unwrap();
            let mut client = UnixStream::connect(&channel.path).unwrap();
            client.write_all(prompt.as_bytes()).unwrap();
            client.shutdown(std::net::Shutdown::Write).unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            assert_eq!(response, expected);
        }
    }
}
