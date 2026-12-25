//! A detached copy of the desktop executable owns exactly one PTY. Its socket
//! can attach to that PTY or end it, never start another command. No terminal
//! output or authentication answers are persisted.
mod client;
mod server;
mod tunnel;
pub use client::State;
pub(crate) use client::{Link, Reader};
pub use tunnel::{Failure, TunnelState};

use crate::{Theme, askpass::Password, sockets};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::os::unix::{
    fs::{DirBuilderExt, MetadataExt},
    io::AsRawFd,
    net::{UnixListener, UnixStream},
};
use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    net::Shutdown,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};
use uuid::Uuid;
use zeroize::Zeroizing;

const ARG: &str = "--omassh-session-holder-v1";
/// The greeting is nine bytes that never change, then one byte of protocol.
/// A window sends the OLDEST protocol it can still speak, not the newest: a
/// holder started by an earlier Omassh refuses a byte it does not know, and a
/// running one can never be taught. The holder answers with what it really
/// speaks, so a newer window can suit itself to an older session instead of
/// leaving the user with a shell it can neither show nor stop.
const MAGIC: &[u8] = b"OmasshPTY";
const PROTOCOL: u8 = 1;
const OLDEST: u8 = 1;
const GREETING: usize = MAGIC.len() + 1;
const TIMEOUT: Duration = Duration::from_secs(3);
const MAX_SCREEN: usize = 32 * 1024 * 1024;
const MAX_INPUT: usize = 1024 * 1024 + 64;
const ATTACH: u8 = 1;
const STOP: u8 = 2;
const INPUT: u8 = 3;
const SIZE: u8 = 4;
const SCREEN: u8 = 5;
const OUTPUT: u8 = 6;
const EXIT: u8 = 7;
const BUSY: u8 = 8;
const THEME: u8 = 9;

/// Stored only in the private workspace file. The socket name incorporates
/// the profile path so copying a layout cannot adopt another profile's PTY.
#[derive(Clone, Serialize, Deserialize, Eq, PartialEq, Hash)]
pub struct Endpoint(Uuid);

#[derive(Serialize, Deserialize)]
struct Start {
    endpoint: Endpoint,
    profile: PathBuf,
    theme: Option<Theme>,
    login: Option<String>,
}

#[derive(Clone, Copy)]
pub(crate) struct Size(pub u16, pub u16, pub u16, pub u16);
impl Size {
    fn bytes(self) -> Vec<u8> {
        [self.0, self.1, self.2, self.3]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect()
    }
    fn parse(data: &[u8]) -> Result<Self> {
        ensure!(data.len() == 8, "Invalid grid dimensions");
        let get = |i| u16::from_le_bytes([data[i], data[i + 1]]);
        let size = Self(get(0), get(2), get(4), get(6));
        ensure!(
            (2..=4096).contains(&size.0)
                && (1..=2048).contains(&size.1)
                && u32::from(size.0) * u32::from(size.1) <= 1_000_000,
            "Grid too large"
        );
        Ok(size)
    }
}

impl Endpoint {
    pub fn create() -> Self {
        Self(Uuid::new_v4())
    }
    fn dir(&self, profile: &Path) -> PathBuf {
        let mut hash = Sha256::new();
        hash.update(profile.as_os_str().as_encoded_bytes());
        hash.update(self.0.as_bytes());
        let name = format!("omassh-{:x}", hash.finalize());
        sockets().join(&name[..39])
    }

    /// Use an anonymous pipe for the capability and any one-use password.
    /// Neither appears in process listings, files beside the socket or env.
    pub fn launch(
        &self,
        profile: &Path,
        executable: &Path,
        program: &Path,
        args: &[OsString],
        password: Option<Password>,
        theme: Theme,
    ) -> Result<()> {
        self.spawn(profile, executable, program, args, password, Some(theme))
    }

    pub fn launch_tunnel(
        &self,
        profile: &Path,
        executable: &Path,
        program: &Path,
        args: &[OsString],
        password: Option<Password>,
    ) -> Result<()> {
        self.spawn(profile, executable, program, args, password, None)
    }

    fn spawn(
        &self,
        profile: &Path,
        executable: &Path,
        program: &Path,
        args: &[OsString],
        password: Option<Password>,
        theme: Option<Theme>,
    ) -> Result<()> {
        ensure!(program.is_absolute(), "Expected absolute path");
        ensure!(
            password.as_ref().is_none_or(|p| p.value.len() <= 4096),
            "Password too long for session channel"
        );
        let init = Start {
            endpoint: self.clone(),
            profile: profile.into(),
            theme,
            login: password.as_ref().map(|p| p.login.clone()),
        };
        let header = serde_json::to_vec(&init)?;
        let mut command = Command::new(executable);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let dir = self.dir(profile);
        create_private(&dir)?;
        let result = (|| -> Result<()> {
            let mut child = command
                .arg(ARG)
                .arg(program)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            let mut pipe = child.stdin.take().context("Missing session pipe")?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            send(&mut pipe, 0, &header)?;
            if let Some(p) = password {
                send(&mut pipe, 0, p.value.as_bytes())?;
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_dir(dir);
        }
        result
    }

    /// Also reports the protocol the holder answered with. Whoever needs more
    /// than stopping has to look at it, because a session another Omassh
    /// started may not understand the rest of this conversation.
    fn connect(&self, profile: &Path, action: u8) -> Result<(UnixStream, u8)> {
        let dir = self.dir(profile);
        private(&dir)?;
        let mut stream = UnixStream::connect(dir.join("pty"))?;
        secure(&stream)?;
        stream.write_all(MAGIC)?;
        stream.write_all(&[OLDEST])?;
        stream.write_all(self.0.as_bytes())?;
        stream.write_all(&[action])?;
        let mut greeting = [0; GREETING];
        stream.read_exact(&mut greeting)?;
        ensure!(&greeting[..MAGIC.len()] == MAGIC, "Incompatible session");
        Ok((stream, greeting[MAGIC.len()]))
    }

    fn status(&self, profile: &Path) -> Option<Option<u32>> {
        let dir = self.dir(profile);
        private(&dir).ok()?;
        let bytes = fs::read(dir.join("exit")).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Only a confirmed termination or a provably absent holder may be
    /// forgotten; a timeout could still be live. Stopping asks nothing of the
    /// protocol beyond the greeting, so a session this Omassh is too new or
    /// too old to show can still be ended rather than left running for good.
    pub fn end(&self, profile: &Path) -> Result<()> {
        let dir = self.dir(profile);
        if self.status(profile).is_some() {
            return Ok(());
        }
        let mut stream = match self.connect(profile, STOP) {
            Ok((s, _)) => s,
            Err(e) if missing(&e) => {
                // A close can race with startup. Removing an empty directory
                // atomically prevents a delayed bind (which precedes PTY spawn).
                // Never infer a dead session just because a socket appeared
                // between a failed connect and a subsequent filesystem check.
                if self.status(profile).is_some()
                    || !dir.try_exists()?
                    || fs::remove_dir(&dir).is_ok()
                {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(40));
                match self.connect(profile, STOP) {
                    Ok((s, _)) => s,
                    Err(e)
                        if e.downcast_ref::<io::Error>().is_some_and(|error| {
                            error.kind() == io::ErrorKind::ConnectionRefused
                        }) || self.status(profile).is_some() =>
                    {
                        return Ok(());
                    }
                    Err(e) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        };
        let (kind, _) = receive(&mut stream, 32)?;
        ensure!(kind == EXIT, "Session did not confirm exit");
        Ok(())
    }

    /// A reconnect never signals an existing process or unlinks a live socket.
    pub fn forget_exited(&self, profile: &Path) {
        // A restart takes the holder and, elsewhere, all of /tmp with it. On
        // Windows the socket stays behind, with nobody to answer on it.
        let abandoned = cfg!(windows)
            && UnixStream::connect(self.dir(profile).join("pty"))
                .is_err_and(|e| e.kind() == io::ErrorKind::ConnectionRefused);
        if self.status(profile).is_some() || abandoned {
            self.forget(profile)
        }
    }

    pub fn forget(&self, profile: &Path) {
        let dir = self.dir(profile);
        if private(&dir).is_ok() {
            for name in ["pty", "exit", "result"] {
                let _ = fs::remove_file(dir.join(name));
            }
            let _ = fs::remove_dir(dir);
        }
    }
}
fn missing(error: &anyhow::Error) -> bool {
    error.downcast_ref::<io::Error>().is_some_and(|e| {
        matches!(
            e.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
        )
    })
}

#[cfg(unix)]
fn create_private(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(path)
}

// Nothing under the user's own application data is open to anyone else.
#[cfg(windows)]
fn create_private(path: &Path) -> io::Result<()> {
    fs::create_dir_all(sockets())?;
    fs::create_dir(path)
}

fn private(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(meta.is_dir(), "Invalid session directory");
    #[cfg(unix)]
    ensure!(
        meta.mode() & 0o077 == 0 && meta.uid() == unsafe { libc::geteuid() },
        "Private directory required"
    );
    Ok(())
}

fn secure(stream: &UnixStream) -> Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    #[cfg(target_os = "macos")]
    {
        let (mut uid, mut gid) = (0, 0);
        // SAFETY: the stream owns the open descriptor and both out-parameters
        // are initialized with the platform's uid_t and gid_t.
        let ok = unsafe {
            libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) == 0 && uid == libc::geteuid()
        };
        ensure!(ok, "Wrong session owner");
    }
    #[cfg(target_os = "linux")]
    {
        let mut peer = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut len = std::mem::size_of_val(&peer) as libc::socklen_t;
        // SAFETY: the buffer and length describe exactly one ucred.
        let ok = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut peer as *mut libc::ucred).cast(),
                &mut len,
            ) == 0
                && peer.uid == libc::geteuid()
        };
        ensure!(ok, "Wrong session owner");
    }
    Ok(())
}

fn send(writer: &mut impl Write, kind: u8, data: &[u8]) -> io::Result<()> {
    let mut header = [kind; 5];
    header[1..].copy_from_slice(&(data.len() as u32).to_le_bytes());
    writer.write_all(&header)?;
    writer.write_all(data)
}

/// The last thing a holder says to whoever asked it to stop. Windows throws
/// away what the other side has not read yet when a process goes without
/// closing its connection, and that side would then report a failure.
fn farewell(mut stream: UnixStream, code: &[u8]) {
    let _ = send(&mut stream, EXIT, code);
    let _ = stream.shutdown(Shutdown::Both);
}

fn receive(reader: &mut impl Read, max: usize) -> Result<(u8, Vec<u8>)> {
    let mut header = [0; 5];
    reader.read_exact(&mut header)?;
    let len = u32::from_le_bytes(header[1..].try_into().unwrap()) as usize;
    ensure!(len <= max, "Session packet too large");
    let mut data = vec![0; len];
    reader.read_exact(&mut data)?;
    Ok((header[0], data))
}

/// Invoked before GPUI or platform menus are initialized. A holder owns no
/// windows and follows the lifetime of ssh, not the original window server.
pub fn run_if_requested() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return;
    }
    let result = (|| -> Result<()> {
        #[cfg(unix)]
        // SAFETY: setsid only changes this freshly spawned process's session.
        ensure!(unsafe { libc::setsid() } != -1, "Unable to detach session");
        let program = PathBuf::from(args.next().context("Missing OpenSSH client")?);
        ensure!(program.is_absolute(), "Expected absolute path");
        let mut pipe = io::stdin().lock();
        let init: Start = serde_json::from_slice(&receive(&mut pipe, 64 * 1024)?.1)?;
        let password = if let Some(login) = init.login {
            let bytes = receive(&mut pipe, 4096)?.1;
            Some(Password {
                helper: std::env::current_exe()?,
                login,
                value: Zeroizing::new(String::from_utf8(bytes)?),
            })
        } else {
            None
        };
        drop(pipe);
        let dir = init.endpoint.dir(&init.profile);
        private(&dir)?;
        let args = args.collect::<Vec<_>>();
        let result = if let Some(theme) = init.theme {
            server::run(&dir, init.endpoint, &program, &args, password, theme)
        } else {
            tunnel::run(&dir, init.endpoint, &program, &args, password)
        };
        if result.is_err() {
            let _ = fs::write(dir.join("exit"), b"null");
        }
        let _ = fs::remove_file(dir.join("pty"));
        result
    })();
    std::process::exit(if result.is_ok() { 0 } else { 1 });
}
