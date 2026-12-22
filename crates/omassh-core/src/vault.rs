//! Every password saved here gets a fresh keychain item. A catalog that once
//! imported the terminal client's hosts can still name an item of that client.
//! Read those, and never overwrite or remove them.
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug, Hash)]
pub enum Reference {
    Legacy(String),
    Desktop(String),
}

impl Reference {
    pub(crate) fn fresh() -> Self {
        Self::Desktop(Uuid::new_v4().to_string())
    }
    pub(crate) fn valid(&self) -> bool {
        match self {
            Self::Legacy(id) => {
                !id.is_empty()
                    && id.len() <= 128
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            }
            Self::Desktop(id) => Uuid::try_parse(id).is_ok(),
        }
    }
    fn item(&self) -> (&'static str, &str) {
        match self {
            Self::Legacy(id) => ("omassh", id),
            Self::Desktop(id) => ("omassh-desktop", id),
        }
    }
}

pub type Secret = Zeroizing<String>;
pub type Result<T> = std::result::Result<T, &'static str>;
pub trait Vault {
    fn set(&self, account: &str, password: &str) -> Result<()>;
    fn remove(&self, account: &str) -> Result<()>;
}

pub struct System;
const SAVE: &str = "Unlock the system keychain and try saving again.";
const READ: &str = "Unlock the keychain or edit this credential to save a password.";
const REMOVE: &str = "Saved. Unlock the keychain to remove the old password.";

#[cfg(any(target_os = "macos", windows))]
impl Vault for System {
    fn set(&self, account: &str, password: &str) -> Result<()> {
        keyring::Entry::new("omassh-desktop", account)
            .and_then(|entry| entry.set_password(password))
            .map_err(|_| SAVE)
    }
    fn remove(&self, account: &str) -> Result<()> {
        match keyring::Entry::new("omassh-desktop", account)
            .and_then(|entry| entry.delete_credential())
        {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            _ => Err(REMOVE),
        }
    }
}
#[cfg(any(target_os = "macos", windows))]
pub fn read(reference: &Reference) -> Result<Secret> {
    let (service, id) = reference.item();
    keyring::Entry::new(service, id)
        .and_then(|entry| entry.get_password())
        .map(Zeroizing::new)
        .map_err(|_| READ)
}

// Match the terminal client's Secret Service attributes, including where
// libsecret isn't installed. A missing provider must never fall back to disk.
#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    const INSTALL: &str = "Install secret-tool and unlock the desktop keyring.";
    fn command(action: &str, service: &str, id: &str) -> Command {
        let mut cmd = Command::new("/usr/bin/secret-tool");
        cmd.arg(action);
        if action == "store" {
            cmd.arg("--label=Omassh Desktop");
        }
        cmd.args(["service", service, "account", id])
            .stdin(Stdio::null())
            .stderr(Stdio::piped());
        cmd
    }
    impl Vault for System {
        fn set(&self, account: &str, password: &str) -> Result<()> {
            let mut child = command("store", "omassh-desktop", account)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .map_err(|_| INSTALL)?;
            let sent = child.stdin.take().unwrap().write_all(password.as_bytes());
            let out = child.wait_with_output().map_err(|_| SAVE)?;
            if sent.is_ok() && out.status.success() {
                Ok(())
            } else {
                Err(SAVE)
            }
        }
        fn remove(&self, account: &str) -> Result<()> {
            let out = command("clear", "omassh-desktop", account)
                .output()
                .map_err(|_| REMOVE)?;
            if out.status.success() || (out.status.code() == Some(1) && out.stderr.is_empty()) {
                Ok(())
            } else {
                Err(REMOVE)
            }
        }
    }
    pub fn read(reference: &Reference) -> Result<Secret> {
        let (service, id) = reference.item();
        let out = command("lookup", service, id)
            .output()
            .map_err(|_| INSTALL)?;
        if !out.status.success() {
            return Err(READ);
        }
        String::from_utf8(out.stdout)
            .map(Zeroizing::new)
            .map_err(|_| READ)
    }
}
#[cfg(target_os = "linux")]
pub use linux::read;
