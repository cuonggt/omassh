//! A local path always uses native separators. A remote path is always POSIX,
//! including when Omassh runs on Windows. Never treat a listing as a path.
use russh_sftp::{
    client::{SftpSession, error::Error},
    protocol::{FileAttributes, StatusCode},
};
use std::{io, path::Path};
use tokio::fs;

pub(super) type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Local,
    Remote,
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Self::Local => Self::Remote,
            Self::Remote => Self::Local,
        }
    }
    pub fn action(self) -> &'static str {
        match self {
            Self::Local => "Upload",
            Self::Remote => "Download",
        }
    }
    pub fn parent(self, dir: &str) -> String {
        match self {
            Self::Local => Path::new(dir)
                .parent()
                .and_then(Path::to_str)
                .unwrap_or(dir)
                .to_owned(),
            Self::Remote => dir
                .trim_end_matches('/')
                .rsplit_once('/')
                .map(|(p, _)| p)
                .filter(|p| !p.is_empty())
                .unwrap_or("/")
                .to_owned(),
        }
    }
    pub fn join(self, dir: &str, name: &str) -> Result<String> {
        if !safe_name(name) {
            return Err("Unsupported file name.".into());
        }
        match self {
            Self::Local if Path::new(dir).is_absolute() => Path::new(dir)
                .join(name)
                .into_os_string()
                .into_string()
                .map_err(|_| "Invalid local path.".into()),
            Self::Remote if dir.starts_with('/') => {
                Ok(format!("{}/{name}", dir.trim_end_matches('/')))
            }
            _ => Err("Choose an absolute directory.".into()),
        }
    }
}

pub fn safe_name(name: &str) -> bool {
    #[cfg(windows)]
    {
        let stem = name
            .split('.')
            .next()
            .unwrap()
            .trim_end()
            .to_ascii_uppercase();
        if name.contains([':', '<', '>', '"', '|', '?', '*'])
            || name.ends_with(['.', ' '])
            || matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            || (stem.starts_with("LPT") || stem.starts_with("COM")) && stem.chars().count() == 4
        {
            return false;
        }
    }
    !(name.is_empty()
        || matches!(name, "." | "..")
        || name.contains(['/', '\\'])
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    Link,
    Special,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub kind: Kind,
    pub size: u64,
    pub mode: Option<u32>,
    pub modified: Option<u64>,
}

impl From<FileAttributes> for Info {
    fn from(m: FileAttributes) -> Self {
        let t = m.file_type();
        let kind = if t.is_dir() {
            Kind::Folder
        } else if t.is_file() {
            Kind::File
        } else if t.is_symlink() {
            Kind::Link
        } else {
            Kind::Special
        };
        Self {
            kind,
            size: m.len(),
            mode: m.permissions,
            modified: m.mtime.map(u64::from),
        }
    }
}

impl From<std::fs::Metadata> for Info {
    fn from(m: std::fs::Metadata) -> Self {
        let kind = if m.is_dir() {
            Kind::Folder
        } else if m.is_file() {
            Kind::File
        } else if m.is_symlink() {
            Kind::Link
        } else {
            Kind::Special
        };
        #[cfg(unix)]
        let mode = Some(std::os::unix::fs::PermissionsExt::mode(&m.permissions()));
        #[cfg(not(unix))]
        let mode = None;
        #[cfg(windows)]
        let kind = if std::os::windows::fs::MetadataExt::file_attributes(&m) & 0x400 != 0 {
            Kind::Link
        } else {
            kind
        };
        let modified = m
            .modified()
            .ok()
            .and_then(|v| v.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as u64);
        Self {
            kind,
            size: m.len(),
            mode,
            modified,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub info: Info,
}

#[derive(Default, Debug)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub skipped: usize,
}
impl Listing {
    fn push(&mut self, name: String, info: Info) {
        if safe_name(&name) {
            self.entries.push(Entry { name, info });
        } else {
            self.skipped += 1
        }
    }
}

pub fn remote_error(error: Error) -> String {
    match error {
        Error::Status(s) => match s.status_code {
            StatusCode::PermissionDenied => "Permission denied on the remote host.",
            StatusCode::NoSuchFile => "Remote path no longer exists. Refresh the folder.",
            _ => "The server refused the file operation. Check permissions and available space.",
        },
        Error::Timeout => "SFTP timed out. Check the connection and retry.",
        _ => "SFTP connection interrupted. Reconnect and retry.",
    }
    .into()
}

pub fn local_error(e: io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound => "Local path no longer exists. Refresh the folder.".into(),
        io::ErrorKind::AlreadyExists => {
            "The destination already exists. Refresh before retrying.".into()
        }
        io::ErrorKind::PermissionDenied => "Permission denied on this computer.".into(),
        _ => format!("Local file operation failed ({})", e.kind()),
    }
}

pub async fn info(s: &SftpSession, side: Side, path: &str) -> Result<Option<Info>> {
    match side {
        Side::Local => match fs::symlink_metadata(path).await {
            Ok(m) => Ok(Some(m.into())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(local_error(e)),
        },
        Side::Remote => match s.symlink_metadata(path).await {
            Ok(m) => Ok(Some(m.into())),
            Err(Error::Status(e)) if e.status_code == StatusCode::NoSuchFile => Ok(None),
            Err(e) => Err(remote_error(e)),
        },
    }
}

pub async fn list(s: &SftpSession, side: Side, path: &str) -> Result<Listing> {
    let mut result = Listing::default();
    if info(s, side, path)
        .await?
        .is_none_or(|m| m.kind != Kind::Folder)
    {
        return Err("Choose an existing folder. Links are not followed.".into());
    }
    match side {
        Side::Local => {
            let mut entries = fs::read_dir(path).await.map_err(local_error)?;
            while let Some(e) = entries.next_entry().await.map_err(local_error)? {
                if let (Ok(name), Ok(m)) = (e.file_name().into_string(), e.metadata().await) {
                    result.push(name, m.into());
                } else {
                    result.skipped += 1;
                }
            }
        }
        Side::Remote => {
            for e in s.read_dir(path).await.map_err(remote_error)? {
                result.push(e.file_name(), e.metadata().into());
            }
        }
    }
    result
        .entries
        .sort_by_cached_key(|e| (e.info.kind != Kind::Folder, e.name.to_lowercase()));
    Ok(result)
}
