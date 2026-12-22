//! A single reviewed OpenSSH child carries one SFTP subsystem. Its runtime
//! belongs to the browser, independent of the shell and of window focus.
use super::{
    fs::{self, Info, Listing, Side},
    transfer::{self, Cancel, CopySpec, Outcome, Progress},
};
use async_channel::{Receiver, Sender};
use omassh_core::vault;
use omassh_terminal::askpass::{Channel, Password};
use russh_sftp::client::{Config, SftpSession};
use std::{
    ffi::OsString,
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::{io::AsyncReadExt, task::JoinSet, time::timeout};

#[derive(Clone, PartialEq, Eq)]
pub struct Launch {
    pub client: PathBuf,
    pub args: Vec<OsString>,
    pub saved: Option<vault::Reference>,
    pub login: String,
}

pub enum Request {
    List(Side, String),
    Copy(usize, CopySpec, Option<Info>, Cancel),
}
#[derive(Debug)]
pub enum Event {
    Ready(String),
    Listed(Side, String, fs::Result<Listing>),
    Progress(usize, Progress),
    Finished(usize, Outcome, Progress),
    Offline(String),
}

pub struct Worker {
    pub requests: Sender<Request>,
    pub events: Receiver<Event>,
    pub closed: Receiver<()>,
}

pub fn start(launch: Launch) -> fs::Result<Worker> {
    let (requests, rx) = async_channel::unbounded();
    let (tx, events) = async_channel::unbounded();
    let (end, closed) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("omassh-sftp".into())
        .spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| "Cannot start the file worker.".to_owned())
                .and_then(|rt| rt.block_on(serve(launch, rx, &tx)));
            if let Err(reason) = result {
                let _ = tx.try_send(Event::Offline(reason));
            }
            let _ = end.try_send(());
        })
        .map_err(|_| "Cannot start the file worker.")?;
    Ok(Worker {
        requests,
        events,
        closed,
    })
}

fn command(launch: &Launch) -> Command {
    let mut cmd = Command::new(&launch.client);
    cmd.env("LC_ALL", "C")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

async fn password_channel(launch: &Launch) -> fs::Result<Option<Channel>> {
    let Some(reference) = &launch.saved else {
        return Ok(None);
    };
    // Resolve config only after an explicit confirmation. A proxy must
    // never see an askpass channel intended for the final destination.
    let mut cmd = command(launch);
    cmd.arg("-G")
        .args(&launch.args)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let mut probe = tokio::process::Command::from(cmd);
    let check = async {
        let mut child = probe.kill_on_drop(true).spawn()?;
        let mut data = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .take(65537)
            .read_to_end(&mut data)
            .await?;
        Ok::<_, std::io::Error>((child.wait().await?, data))
    };
    let message = "Cannot verify the OpenSSH route.";
    let (status, data) = timeout(Duration::from_secs(5), check)
        .await
        .map_err(|_| message)?
        .map_err(|_| message)?;
    if !status.success() || data.len() > 65536 {
        return Err(message.into());
    }
    crate::connect::direct_login(std::str::from_utf8(&data).map_err(|_| message)?)?;
    let password = Password {
        helper: std::env::current_exe().map_err(|_| "Cannot locate the password helper.")?,
        login: launch.login.clone(),
        value: vault::read(reference)?,
    };
    Channel::open(password)
        .map(Some)
        .map_err(|_| "Cannot start the one-use password helper.".into())
}

const LOST: &str = "SFTP disconnected. Review the connection to retry.";
const START: &str = "SFTP failed. Check the host key in a terminal and unlock your SSH key.";
async fn serve(launch: Launch, rx: Receiver<Request>, tx: &Sender<Event>) -> fs::Result<()> {
    let channel = password_channel(&launch).await?;
    if rx.is_closed() {
        return Ok(());
    }
    let mut cmd = command(&launch);
    cmd.args(&launch.args);
    if let Some(c) = &channel {
        c.configure_process(&mut cmd);
    }
    let mut child = tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "Cannot launch OpenSSH.")?;
    let mut stderr = child.stderr.take().unwrap();
    let errors = tokio::spawn(async move {
        let mut data = Vec::new();
        let _ = (&mut stderr).take(16 * 1024).read_to_end(&mut data).await;
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        let diagnostic = String::from_utf8_lossy(&data);
        if diagnostic.contains("subsystem request failed") {
            "SFTP is disabled on this host."
        } else if diagnostic.contains("Host key verification failed") {
            "Verify the host key in a terminal before opening Files."
        } else if diagnostic.contains("Permission denied") {
            "Authentication failed. Check your username and unlock the key or update the credential."
        } else {
            START
        }
    });
    let stream = tokio::io::join(child.stdout.take().unwrap(), child.stdin.take().unwrap());
    let init = SftpSession::new_with_config(
        stream,
        Config {
            request_timeout_secs: 25,
            ..Default::default()
        },
    );
    let connection = tokio::select! {
        connection = timeout(Duration::from_secs(30), init) => connection,
        _ = rx.recv() => return Ok(()),
    };
    drop(channel);
    let session = match connection {
        Ok(Ok(session)) => Arc::new(session),
        _ => {
            let _ = child.kill().await;
            return Err(timeout(Duration::from_secs(1), errors)
                .await
                .ok()
                .and_then(|r| r.ok())
                .unwrap_or(START)
                .into());
        }
    };
    let home = session.canonicalize(".").await.map_err(fs::remote_error)?;
    if !home.starts_with('/') || home.chars().any(char::is_control) {
        return Err("Invalid SFTP home directory.".into());
    }
    if tx.try_send(Event::Ready(home)).is_err() {
        return Ok(());
    }
    let mut tasks = JoinSet::new();
    let lost = loop {
        tokio::select! {
            _ = child.wait() => break true,
            task = tasks.join_next(), if !tasks.is_empty() => {
                if matches!(task, Some(Err(_))) { break true }
            }
            request = rx.recv() => {
                let Ok(request) = request else { break false };
                tasks.spawn(handle(session.clone(), tx.clone(), request));
            }
        }
    };
    // Let an interrupted copy remove its sibling temporary file before
    // dropping the protocol stream. No copy can outlive this worker.
    let _ = timeout(Duration::from_secs(2), async {
        while tasks.join_next().await.is_some() {}
    })
    .await;
    tasks.abort_all();
    let _ = session.close().await;
    if lost {
        return Err(LOST.into());
    }
    if timeout(Duration::from_millis(400), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
    Ok(())
}

async fn handle(s: Arc<SftpSession>, tx: Sender<Event>, request: Request) {
    let response = match request {
        Request::List(side, path) => {
            let result = fs::list(&s, side, &path).await;
            Event::Listed(side, path, result)
        }
        Request::Copy(id, spec, approved, cancel) => {
            let (result, progress) = transfer::run(&s, &spec, approved, &cancel, |p| {
                let _ = tx.try_send(Event::Progress(id, p));
            })
            .await;
            Event::Finished(id, result, progress)
        }
    };
    let _ = tx.try_send(response);
}
