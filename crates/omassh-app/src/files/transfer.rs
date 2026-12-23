//! Transfers capture both directories at enqueue time. Only the front job can
//! ask to merge or replace, and publication is atomic for each regular file.
use super::fs::{self, Info, Kind, Result, Side, local_error, remote_error};
use russh_sftp::{
    client::SftpSession,
    protocol::{FileAttributes, OpenFlags},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::fs as local;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

#[derive(Clone, Debug)]
pub struct CopySpec {
    pub from: Side,
    pub source_dir: String,
    pub destination_dir: String,
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub path: String,
    pub bytes: u64,
    pub files: usize,
    pub skipped: usize,
    pub current: u64,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Confirm(Info),
    Done,
    Cancelled,
    Failed(String),
}

#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn set(&self) {
        self.0.store(true, Ordering::Release)
    }
    pub fn requested(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    fn check(&self) -> Result<()> {
        if self.requested() {
            Err("Cancelled".into())
        } else {
            Ok(())
        }
    }
}

struct Copy<'a> {
    session: &'a SftpSession,
    from: Side,
    cancel: &'a Cancel,
    progress: Progress,
    report: &'a (dyn Fn(Progress) + Sync),
    last: Option<Instant>,
}

struct Node {
    src: String,
    dst: String,
    relative: String,
    kind: Kind,
}
const CHANGED: &str = "Destination changed. Review the folder before retrying.";

pub async fn run(
    session: &SftpSession,
    spec: &CopySpec,
    approved: Option<Info>,
    cancel: &Cancel,
    report: impl Fn(Progress) + Sync,
) -> (Outcome, Progress) {
    let mut copy = Copy {
        session,
        from: spec.from,
        cancel,
        progress: Progress::default(),
        report: &report,
        last: None,
    };
    let result = match copy.walk(spec, approved).await {
        Ok(result) => result,
        Err(_) if cancel.requested() => Outcome::Cancelled,
        Err(e) => Outcome::Failed(e),
    };
    (result, copy.progress)
}

impl Copy<'_> {
    fn send(&mut self) {
        if self
            .last
            .is_none_or(|at| at.elapsed() >= Duration::from_millis(65))
        {
            (self.report)(self.progress.clone());
            self.last = Some(Instant::now());
        }
    }

    async fn walk(&mut self, spec: &CopySpec, approved: Option<Info>) -> Result<Outcome> {
        let to = self.from.other();
        let s = self.session;
        let mut pending = vec![Node {
            src: self.from.join(&spec.source_dir, &spec.name)?,
            dst: to.join(&spec.destination_dir, &spec.name)?,
            relative: spec.name.clone(),
            kind: spec.kind,
        }];
        let mut root = true;
        while let Some(node) = pending.pop() {
            self.cancel.check()?;
            self.progress.path = node.relative.clone();
            self.progress.current = 0;
            self.progress.size = 0;
            // A row may have been replaced with a link while queued. Never
            // walk into it, or write through a link at a merge destination.
            for (side, path) in [(self.from, &node.src), (to, &node.dst)] {
                if fs::info(s, side, &side.parent(path))
                    .await?
                    .is_none_or(|m| m.kind != Kind::Folder)
                {
                    return Err("A parent folder moved or became a link.".into());
                }
            }
            let src = fs::info(s, self.from, &node.src)
                .await?
                .ok_or("Source no longer exists.")?;
            if node.kind != src.kind || !matches!(src.kind, Kind::Folder | Kind::File) {
                return Err(
                    "Source changed or is a link or special file. Refresh and try again.".into(),
                );
            }
            let dst = fs::info(s, to, &node.dst).await?;
            if let Some(existing) = dst {
                if existing.kind != src.kind {
                    return Err("A different type of item already uses this name.".into());
                }
                if root && approved != dst {
                    return Ok(Outcome::Confirm(existing));
                }
                if !root && approved.is_none() {
                    return Err(CHANGED.into());
                }
            }
            root = false;
            self.cancel.check()?;
            match src.kind {
                Kind::Folder => {
                    if node.relative.split('/').count() > 128 {
                        return Err("Folder nesting limit reached.".into());
                    }
                    let listing = fs::list(s, self.from, &node.src).await?;
                    self.cancel.check()?;
                    if dst.is_none() {
                        match to {
                            Side::Local => {
                                local::create_dir(&node.dst).await.map_err(local_error)?
                            }
                            Side::Remote => {
                                s.create_dir(node.dst.clone()).await.map_err(remote_error)?
                            }
                        }
                    }
                    self.progress.skipped += listing.skipped;
                    for entry in listing.entries.into_iter().rev() {
                        if !matches!(entry.info.kind, Kind::Folder | Kind::File) {
                            self.progress.skipped += 1;
                            continue;
                        }
                        pending.push(Node {
                            src: self.from.join(&node.src, &entry.name)?,
                            dst: to.join(&node.dst, &entry.name)?,
                            relative: format!("{}/{}", node.relative, entry.name),
                            kind: entry.info.kind,
                        });
                    }
                }
                Kind::File => {
                    self.progress.size = src.size;
                    self.send();
                    match self.from {
                        Side::Remote => self.download(&node, src, dst).await?,
                        Side::Local => self.upload(&node, src, dst).await?,
                    }
                    self.progress.files += 1;
                    self.progress.bytes += self.progress.current;
                    self.progress.current = 0;
                    self.progress.size = 0;
                    self.send();
                }
                _ => unreachable!(),
            }
        }
        Ok(Outcome::Done)
    }

    async fn pump(
        &mut self,
        mut reader: impl AsyncRead + Unpin,
        writer: &mut (impl AsyncWrite + Unpin),
    ) -> Result<()> {
        let mut buf = vec![0; 128 * 1024];
        loop {
            self.cancel.check()?;
            let count = reader
                .read(&mut buf)
                .await
                .map_err(|_| "Could not read the source file.")?;
            if count == 0 {
                break;
            }
            if self.progress.current.saturating_add(count as u64) > self.progress.size {
                return Err("Source grew during the copy. Retry when stable.".into());
            }
            self.cancel.check()?;
            writer
                .write_all(&buf[..count])
                .await
                .map_err(|_| "Could not write the temporary file. Check free space.")?;
            self.progress.current += count as u64;
            self.send();
        }
        writer
            .flush()
            .await
            .map_err(|_| "Could not finish writing the file.")?;
        if self.progress.current != self.progress.size {
            return Err("Source size changed during the copy. Retry when stable.".into());
        }
        self.cancel.check()
    }

    async fn check_target(&self, node: &Node, dst: Option<Info>) -> Result<()> {
        let side = self.from.other();
        if fs::info(self.session, side, &node.dst).await? != dst {
            return Err(CHANGED.into());
        }
        self.cancel.check()
    }

    async fn download(&mut self, node: &Node, src: Info, dst: Option<Info>) -> Result<()> {
        let reader = self
            .session
            .open(node.src.clone())
            .await
            .map_err(remote_error)?;
        let tmp = tempfile::Builder::new()
            .prefix(".omassh-")
            .suffix(".part")
            .tempfile_in(Side::Local.parent(&node.dst))
            .map_err(local_error)?;
        let (file, path) = tmp.into_parts();
        let mut file = local::File::from_std(file);
        self.pump(reader, &mut file).await?;
        #[cfg(not(unix))]
        let _ = src;
        #[cfg(unix)]
        if let Some(mode) = dst.unwrap_or(src).mode {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(mode & 0o777))
                .await
                .map_err(local_error)?;
        }
        file.sync_all().await.map_err(local_error)?;
        drop(file);
        self.check_target(node, dst).await?;
        if dst.is_some() {
            crate::preferences::replace(path, node.dst.as_ref())
        } else {
            path.persist_noclobber(&node.dst).map_err(|e| e.error)
        }
        .map_err(local_error)
    }

    async fn upload(&mut self, node: &Node, src: Info, dst: Option<Info>) -> Result<()> {
        let reader = local::File::open(&node.src).await.map_err(local_error)?;
        let tmp = Side::Remote.join(
            &Side::Remote.parent(&node.dst),
            &format!(".omassh-{}.part", Uuid::new_v4()),
        )?;
        let s = self.session;
        // Private while it is only half there. A new file from Windows has no
        // mode to end up with, so there the server decides from the start.
        // Otherwise it would stay readable by the signed-in user alone.
        let mode = dst.unwrap_or(src).mode;
        let mut file = s
            .open_with_flags_and_attributes(
                tmp.clone(),
                OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                FileAttributes {
                    permissions: mode.map(|_| 0o600),
                    ..Default::default()
                },
            )
            .await
            .map_err(remote_error)?;
        let result = async {
            let copied = self.pump(reader, &mut file).await;
            let closed = file.close().await;
            copied?;
            closed.map_err(|_| "Could not finish the remote file.")?;
            if let Some(mode) = mode {
                s.set_metadata(
                    tmp.clone(),
                    FileAttributes {
                        permissions: Some(mode & 0o777),
                        ..Default::default()
                    },
                )
                .await
                .map_err(remote_error)?;
            }
            self.check_target(node, dst).await?;
            if dst.is_some() {
                if !s
                    .posix_rename(tmp.clone(), node.dst.clone())
                    .await
                    .map_err(remote_error)?
                {
                    return Err(
                        "Server lacks atomic replacement. The original file was kept.".into(),
                    );
                }
            } else {
                s.rename(tmp.clone(), node.dst.clone())
                    .await
                    .map_err(remote_error)?;
            }
            Ok(())
        }
        .await;
        if result.is_err() {
            let _ = s.remove_file(tmp).await;
        }
        result
    }
}
