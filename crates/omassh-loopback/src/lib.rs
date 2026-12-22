//! An SSH server for the tests that log in for real. It runs inside the test,
//! listens on loopback and trusts a login made up for that one run. The client
//! on the other end is the system's own `ssh`.
#![cfg(unix)]
use portable_pty::{Child, CommandBuilder, PtySize, native_pty_system};
use russh::{
    Channel, ChannelId, ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Error, MethodKind,
    MethodSet, Pty,
    keys::{Algorithm, PrivateKey, PublicKey, key::safe_rng, ssh_key::LineEnding},
    server::{self, Auth, ChannelOpenHandle, Msg, Session, VerifiedPublicKey},
};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, copy, copy_bidirectional},
    net::{TcpListener, TcpStream},
    process::Command,
    runtime::{Builder, Runtime},
    sync::mpsc,
    task::JoinHandle,
};

type Result<T = ()> = std::result::Result<T, Error>;

/// Anyone else is refused, which is how a test gets a failed login.
const USERS: [&str; 4] = ["tester", "worker", "slow", "failed"];

/// OpenSSH installs this outside `PATH`, and each system picks its own place.
const SFTP: [&str; 4] = [
    "/usr/libexec/sftp-server",
    "/usr/lib/openssh/sftp-server",
    "/usr/lib/ssh/sftp-server",
    "/usr/libexec/openssh/sftp-server",
];

/// How the test signs in. The other way is never offered.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Login {
    Key,
    Password,
}

impl Login {
    fn methods(self) -> MethodSet {
        MethodSet::from(
            &[match self {
                Self::Key => MethodKind::PublicKey,
                Self::Password => MethodKind::Password,
            }][..],
        )
    }
}

/// A port for the test's own `ssh` to listen on. Systems never hand these out
/// by themselves, so no other connection can take it before `ssh` does.
pub fn free_port() -> u16 {
    loop {
        let port = 20_000 + (uuid::Uuid::new_v4().as_u128() % 10_000) as u16;
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

pub struct Server {
    pub port: u16,
    /// Only a [`Login::Password`] server accepts it.
    pub password: String,
    /// Where an SFTP session starts, empty at first.
    pub files: PathBuf,
    runtime: Option<Runtime>,
}

impl Server {
    /// Leaves a `test-key`, `known_hosts` and `ssh_config` in `dir`. Pass the
    /// config to `ssh -F` to keep the runner's own settings and agent out.
    pub fn start(dir: &Path, login: Login) -> Self {
        let dir = dir.canonicalize().unwrap();
        let files = dir.join("files");
        fs::create_dir(&files).unwrap();
        let key = || PrivateKey::random(&mut safe_rng(), Algorithm::Ed25519).unwrap();
        let (identity, client) = (key(), key());
        let password = uuid::Uuid::new_v4().simple().to_string();
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let listener = runtime
            .block_on(TcpListener::bind(("127.0.0.1", 0)))
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let write = |name: &str, text: &str| {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(dir.join(name))
                .and_then(|mut file| file.write_all(text.as_bytes()))
                .unwrap();
        };
        write("test-key", &client.to_openssh(LineEnding::LF).unwrap());
        let public = identity.public_key().to_openssh().unwrap();
        write("known_hosts", &format!("[127.0.0.1]:{port} {public}\n"));
        write("ssh_config", &client_config(&dir, port));
        let config = server::Config {
            methods: login.methods(),
            keys: vec![identity],
            // Several tests wait for a refusal, and nobody is guessing here.
            auth_rejection_time: Duration::ZERO,
            ..Default::default()
        };
        let host = Host {
            port,
            login,
            key: client.public_key().clone(),
            password: password.clone(),
            home: dir,
            files: files.clone(),
        };
        runtime.spawn(accept(listener, Arc::new(config), Arc::new(host)));
        Self {
            port,
            password,
            files,
            runtime: Some(runtime),
        }
    }

    /// Drops every connection at once, as a host that goes down does.
    pub fn stop(mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(Duration::from_secs(3));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

// Only the fixture hosts name the key. A jump runs a second ssh that is not
// told about it. Everywhere else the caller has to pass it, as the app does.
fn client_config(dir: &Path, port: u16) -> String {
    let dir = dir.display();
    format!(
        r#"Host *
  UserKnownHostsFile "{dir}/known_hosts"
  GlobalKnownHostsFile /dev/null
  StrictHostKeyChecking yes
  UpdateHostKeys no
  BatchMode yes
  IdentityAgent none
Host fixture-*
  HostName 127.0.0.1
  IdentityFile "{dir}/test-key"
  IdentitiesOnly yes
Host fixture-destination
  Port {port}
  ProxyJump tester@fixture-jump:{port}
"#
    )
}

struct Host {
    port: u16,
    login: Login,
    key: PublicKey,
    password: String,
    home: PathBuf,
    files: PathBuf,
}

async fn accept(listener: TcpListener, config: Arc<server::Config>, host: Arc<Host>) {
    while let Ok((stream, _)) = listener.accept().await {
        let config = config.clone();
        let peer = Peer {
            host: host.clone(),
            user: String::new(),
            opened: HashMap::new(),
            listening: HashMap::new(),
        };
        tokio::spawn(async move {
            if let Ok(session) = server::run_stream(config, stream, peer).await {
                let _ = session.await;
            }
        });
    }
}

struct Terminal {
    term: String,
    size: PtySize,
}

fn size(cols: u32, rows: u32) -> PtySize {
    PtySize {
        cols: cols as u16,
        rows: rows as u16,
        ..Default::default()
    }
}

/// One connection. Dropping it closes the ports it asked this side to open.
struct Peer {
    host: Arc<Host>,
    user: String,
    opened: HashMap<ChannelId, (Channel<Msg>, Option<Terminal>)>,
    listening: HashMap<u32, Listening>,
}

struct Listening(JoinHandle<()>);
impl Drop for Listening {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Peer {
    fn admit(&mut self, user: &str, login: Login, matches: bool) -> Auth {
        if self.host.login == login && matches && USERS.contains(&user) {
            self.user = user.into();
            Auth::Accept
        } else {
            // Keep offering the method, as sshd does after a wrong answer.
            Auth::Reject {
                proceed_with_methods: Some(self.host.login.methods()),
                partial_success: false,
            }
        }
    }
}

impl server::Handler for Peer {
    type Error = Error;

    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth> {
        let matches = key.public_key.key_data() == self.host.key.key_data();
        Ok(self.admit(user, Login::Key, matches))
    }

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth> {
        let matches = password == self.host.password;
        Ok(self.admit(user, Login::Password, matches))
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result {
        self.opened.insert(channel.id(), (channel, None));
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        id: ChannelId,
        term: &str,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result {
        let Some((_, terminal)) = self.opened.get_mut(&id) else {
            return session.channel_failure(id);
        };
        *terminal = Some(Terminal {
            term: term.into(),
            size: size(cols, rows),
        });
        session.channel_success(id)
    }

    async fn shell_request(&mut self, id: ChannelId, session: &mut Session) -> Result {
        let Some((channel, Some(terminal))) = self.opened.remove(&id) else {
            return session.channel_failure(id);
        };
        tokio::spawn(shell(channel, terminal, self.host.clone()));
        session.channel_success(id)
    }

    // A snippet run is a bare `sh -s`. A stray terminal or argument is a bug
    // in the app, so refuse it rather than run it anyway.
    async fn exec_request(
        &mut self,
        id: ChannelId,
        command: &[u8],
        session: &mut Session,
    ) -> Result {
        let Some((channel, None)) = self.opened.remove(&id).filter(|_| command == b"sh -s") else {
            return session.channel_failure(id);
        };
        tokio::spawn(script(channel, self.user.clone(), self.host.clone()));
        session.channel_success(id)
    }

    async fn subsystem_request(
        &mut self,
        id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result {
        let Some((channel, None)) = self.opened.remove(&id).filter(|_| name == "sftp") else {
            return session.channel_failure(id);
        };
        tokio::spawn(sftp(channel, self.host.clone()));
        session.channel_success(id)
    }

    // Forwarding reaches this server and nothing else on the machine.
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        address: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result {
        if address == "127.0.0.1"
            && port == u32::from(self.host.port)
            && let Ok(stream) = TcpStream::connect((address, self.host.port)).await
        {
            reply.accept().await;
            tokio::spawn(relay(channel, stream));
        }
        Ok(())
    }

    // Asking for this server's own port is how a test gets a refusal.
    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        session: &mut Session,
    ) -> Result<bool> {
        if address != "127.0.0.1" {
            return Ok(false);
        }
        let Ok(listener) = TcpListener::bind((address, *port as u16)).await else {
            return Ok(false);
        };
        *port = listener.local_addr()?.port().into();
        let port = *port;
        let (handle, address) = (session.handle(), address.to_owned());
        let task = tokio::spawn(async move {
            while let Ok((stream, from)) = listener.accept().await {
                let (handle, address) = (handle.clone(), address.clone());
                tokio::spawn(async move {
                    let origin = (from.ip().to_string(), u32::from(from.port()));
                    if let Ok(channel) = handle
                        .channel_open_forwarded_tcpip(address, port, origin.0, origin.1)
                        .await
                    {
                        relay(channel, stream).await;
                    }
                });
            }
        });
        self.listening.insert(port, Listening(task));
        Ok(true)
    }

    async fn cancel_tcpip_forward(&mut self, _: &str, port: u32, _: &mut Session) -> Result<bool> {
        Ok(self.listening.remove(&port).is_some())
    }
}

async fn relay(channel: Channel<Msg>, mut stream: TcpStream) {
    let _ = copy_bidirectional(&mut channel.into_stream(), &mut stream).await;
}

/// Hangs up on the shell if the connection ends first.
struct Running(Box<dyn Child + Send + Sync>);
impl Drop for Running {
    fn drop(&mut self) {
        // Never signal a process that was already collected. Its number can
        // belong to something else by now.
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

async fn shell(mut channel: Channel<Msg>, terminal: Terminal, host: Arc<Host>) {
    let pty = native_pty_system().openpty(terminal.size).unwrap();
    let mut command = CommandBuilder::new("/bin/sh");
    command.arg("-i");
    command.cwd(&host.home);
    command.env_clear();
    command.env("TERM", terminal.term);
    command.env("HOME", &host.home);
    command.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    command.env("PS1", "omassh $ ");
    command.env("LANG", "en_US.UTF-8");
    let mut shell = Running(pty.slave.spawn_command(command).unwrap());
    drop(pty.slave);
    let mut input = pty.master.take_writer().unwrap();
    let mut output = pty.master.try_clone_reader().unwrap();
    // Reading a terminal blocks, so it gets a thread. The end of its output
    // is an error on Linux and an empty read on macOS.
    let (tx, mut rx) = mpsc::channel(16);
    std::thread::spawn(move || {
        let mut bytes = [0; 4096];
        while let Ok(n @ 1..) = output.read(&mut bytes) {
            if tx.blocking_send(bytes[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    loop {
        tokio::select! {
            bytes = rx.recv() => {
                let Some(bytes) = bytes else { break };
                if channel.data_bytes(bytes).await.is_err() {
                    return;
                }
            }
            message = channel.wait() => match message {
                Some(ChannelMsg::Data { data }) => {
                    if input.write_all(&data).is_err() {
                        return;
                    }
                }
                Some(ChannelMsg::WindowChange { col_width, row_height, .. }) => {
                    let _ = pty.master.resize(size(col_width, row_height));
                }
                Some(_) => (),
                None => return,
            },
        }
    }
    let code = shell.0.wait().map_or(1, |status| status.exit_code());
    finish(&channel.split().1, code).await;
}

async fn script(channel: Channel<Msg>, user: String, host: Arc<Host>) {
    let (mut from, to) = channel.split();
    let mut body = Vec::new();
    loop {
        match from.wait().await {
            Some(ChannelMsg::Data { data }) => body.extend_from_slice(&data),
            Some(ChannelMsg::Eof) => break,
            Some(_) => (),
            None => return,
        }
    }
    // The app allows 1 MiB and ends every script with a newline of its own.
    if body.len() > (1 << 20) + 1 || !body.ends_with(b"\n") {
        return finish(&to, 3).await;
    }
    let mut command = Command::new("/bin/sh");
    command
        .arg("-s")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &host.home)
        .env("USER", user);
    tokio::select! {
        code = run(command, &body[..], &to) => finish(&to, code).await,
        // The app cancelled. Leaving here drops the script, which kills it.
        () = gone(&mut from) => (),
    }
}

async fn gone(from: &mut ChannelReadHalf) {
    while from.wait().await.is_some() {}
}

// The system's own server, started in an empty directory of this run.
async fn sftp(channel: Channel<Msg>, host: Arc<Host>) {
    let (mut from, to) = channel.split();
    let program = SFTP
        .iter()
        .find(|path| Path::new(path).exists())
        .expect("OpenSSH's sftp-server is not installed");
    let mut command = Command::new(program);
    command.current_dir(&host.files);
    let code = run(command, from.make_reader(), &to).await;
    finish(&to, code).await;
}

async fn run(
    mut command: Command,
    mut input: impl AsyncRead + Unpin,
    to: &ChannelWriteHalf<Msg>,
) -> u32 {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let (output, errors) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let feed = async {
        let _ = copy(&mut input, &mut stdin).await;
        drop(stdin);
    };
    let _ = tokio::join!(feed, to.data(output), to.extended_data(1, errors));
    let status = child.wait().await.ok().and_then(|status| status.code());
    status.map_or(1, |code| code as u32)
}

async fn finish(to: &ChannelWriteHalf<Msg>, code: u32) {
    let _ = to.exit_status(code).await;
    let _ = to.eof().await;
    let _ = to.close().await;
}
