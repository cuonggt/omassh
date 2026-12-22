//! One explicit review produces one immutable batch. Each child gets a fresh
//! SSH login, no terminal, and the script through stdin. Keep draining output
//! after the display cap so verbose commands can finish.
use crate::background::{self, Launch};
use async_channel::{Receiver, Sender};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    task::JoinSet,
};
use zeroize::Zeroizing;

pub const PARALLEL: usize = 4;
const OUTPUT_LIMIT: usize = 256 * 1024;
const BATCH_LIMIT: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Queued,
    Running,
    Exit(i32),
    Failed(String),
    Cancelled,
}
impl State {
    pub fn active(&self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
    pub fn label(&self) -> String {
        match self {
            Self::Queued => "Queued".into(),
            Self::Running => "Running".into(),
            Self::Exit(0) => "Done".into(),
            Self::Exit(code) => format!("Exit {code}"),
            Self::Failed(_) => "Failed".into(),
            Self::Cancelled => "Cancelled".into(),
        }
    }
}

#[derive(Debug)]
pub enum Event {
    Started(usize),
    Output(usize, Vec<u8>, bool),
    Ended(usize, State, Duration),
}

pub struct Handle {
    pub events: Receiver<Event>,
    pub cancel: Sender<()>,
    pub closed: Receiver<()>,
}

pub fn start(launches: Vec<Launch>, script: &str) -> Result<Handle, &'static str> {
    let (cancel, stop) = async_channel::bounded(1);
    let (tx, events) = async_channel::bounded(64);
    let (done, closed) = async_channel::bounded(1);
    let script = Arc::new(Zeroizing::new(script.replace("\r\n", "\n")));
    std::thread::Builder::new()
        .name("omassh-snippets".into())
        .spawn(move || {
            if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                runtime.block_on(batch(launches, script, stop, tx));
                runtime.shutdown_timeout(Duration::from_millis(100));
            }
            let _ = done.try_send(());
        })
        .map_err(|_| "Could not start the snippet runner.")?;
    Ok(Handle {
        events,
        cancel,
        closed,
    })
}

async fn batch(
    launches: Vec<Launch>,
    script: Arc<Zeroizing<String>>,
    stop: Receiver<()>,
    tx: Sender<Event>,
) {
    let cap = OUTPUT_LIMIT.min(BATCH_LIMIT / launches.len().max(1));
    let mut queued: VecDeque<_> = launches.into_iter().enumerate().collect();
    let mut tasks = JoinSet::new();
    loop {
        while !stop.is_closed() && tasks.len() < PARALLEL && !queued.is_empty() {
            let (index, launch) = queued.pop_front().unwrap();
            let (script, stop, tx) = (script.clone(), stop.clone(), tx.clone());
            tasks.spawn(async move {
                let start = Instant::now();
                if stop.is_closed() {
                    let _ = tx
                        .send(Event::Ended(index, State::Cancelled, Duration::ZERO))
                        .await;
                    return;
                }
                if tx.send(Event::Started(index)).await.is_err() {
                    return;
                }
                let result = execute(index, launch, &script, cap, &stop, &tx)
                    .await
                    .unwrap_or_else(State::Failed);
                let _ = tx.send(Event::Ended(index, result, start.elapsed())).await;
            });
        }
        if tasks.join_next().await.is_none() {
            break;
        }
    }
    for (i, _) in queued {
        let _ = tx
            .send(Event::Ended(i, State::Cancelled, Duration::ZERO))
            .await;
    }
}

async fn execute(
    index: usize,
    launch: Launch,
    script: &str,
    cap: usize,
    stop: &Receiver<()>,
    tx: &Sender<Event>,
) -> Result<State, String> {
    let channel = tokio::select! {
        biased;
        _ = stop.recv() => return Ok(State::Cancelled),
        result = background::password_channel(&launch) => result?,
    };
    let mut cmd = background::command(&launch);
    cmd.args(&launch.args);
    if let Some(c) = &channel {
        c.configure_process(&mut cmd);
    }
    if stop.is_closed() {
        return Ok(State::Cancelled);
    }
    let mut child = Command::from(cmd)
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "Could not start OpenSSH.")?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let input = async move {
        stdin.write_all(script.as_bytes()).await?;
        if !script.ends_with('\n') {
            stdin.write_all(b"\n").await?;
        }
        stdin.shutdown().await
    };
    let output = drain(index, stdout, stderr, cap, tx);
    tokio::pin!(input, output);
    let mut sent = None;
    let mut read = None;
    let status = loop {
        tokio::select! {
            status = child.wait() => break Some(status.map_err(|_|"OpenSSH did not report an exit status.")?),
            _ = stop.recv() => {
                let _=child.kill().await;
                break None;
            }
            result = &mut input, if sent.is_none() => sent=Some(result),
            result = &mut output, if read.is_none() => read=Some(result),
        }
    };
    // Descendants of a proxy can hold a pipe after the direct child exits.
    if read.is_none() {
        read = tokio::time::timeout(Duration::from_secs(1), output)
            .await
            .ok();
    }
    let Some(status) = status else {
        return Ok(State::Cancelled);
    };
    if !matches!(read, Some(Ok(()))) {
        return Err("Output stream ended unexpectedly.".into());
    }
    if status.success() && !matches!(sent, Some(Ok(()))) {
        return Err("OpenSSH closed before it received the whole script.".into());
    }
    status
        .code()
        .map(State::Exit)
        .ok_or_else(|| "OpenSSH was interrupted.".into())
}

async fn drain(
    index: usize,
    mut out: impl AsyncRead + Unpin,
    mut err: impl AsyncRead + Unpin,
    mut left: usize,
    tx: &Sender<Event>,
) -> std::io::Result<()> {
    let (mut a, mut b) = ([0; 8192], [0; 8192]);
    let (mut stdout, mut stderr, mut truncated) = (true, true, false);
    while stdout || stderr {
        let data = tokio::select! {
            result=out.read(&mut a), if stdout=>{
                let n=result?;
                stdout=n!=0;
                &a[..n]
            }
            result=err.read(&mut b), if stderr=>{
                let n=result?;
                stderr=n!=0;
                &b[..n]
            }
        };
        if data.is_empty() || truncated {
            continue;
        }
        let n = left.min(data.len());
        truncated = n < data.len();
        left -= n;
        if tx
            .send(Event::Output(index, data[..n].to_vec(), truncated))
            .await
            .is_err()
        {
            break;
        }
    }
    Ok(())
}

pub fn display(bytes: &[u8]) -> String {
    let mut text = String::new();
    let raw = String::from_utf8_lossy(bytes);
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\x1b' if chars.peek() == Some(&'[') => {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            '\t' | '\n' => text.push(ch),
            '\r' if chars.peek() != Some(&'\n') => text.push('\n'),
            c if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') => {}
            c => text.push(c),
        }
    }
    text
}
