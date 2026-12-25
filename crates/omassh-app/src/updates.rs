//! Whether a newer Omassh has been released. This is the only request the app
//! makes of its own accord, and it carries nothing about the person running it
//! or the hosts they reach: it reads one public page and stops there.
use futures_lite::AsyncReadExt;
use gpui::prelude::*;
use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const RELEASES: &str = "https://api.github.com/repos/cuonggt/omassh/releases/latest";
/// Asked at most this often, however many times Omassh is opened.
const APART: Duration = Duration::from_secs(24 * 60 * 60);

pub fn running() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Compared as numbers, so 0.9.0 comes before 0.24.0 rather than after it.
fn numbers(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.trim().trim_start_matches('v').split('.');
    let mut next = || parts.next()?.parse().ok();
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

pub fn newer(found: &str, running: &str) -> bool {
    match (numbers(found), numbers(running)) {
        (Some(found), Some(running)) => found > running,
        _ => false,
    }
}

/// Whether a release carries the download this system would need, by the names
/// the release workflow gives them.
fn for_this_system(name: &str) -> bool {
    if cfg!(target_os = "macos") {
        name.ends_with(".dmg")
    } else if cfg!(windows) {
        name.ends_with(".exe")
    } else {
        name.contains("linux") || name.ends_with(".deb") || name.ends_with(".rpm")
    }
}

/// The version a release offers this system, if it offers one at all. A
/// release exists before all of its downloads do, because the macOS one is
/// added by hand once Apple has approved it, so a version whose download is
/// not there yet must never be announced as ready.
pub fn offered(reply: &str) -> Option<String> {
    let release: serde_json::Value = serde_json::from_str(reply).ok()?;
    if release.get("draft")?.as_bool()? || release.get("prerelease")?.as_bool()? {
        return None;
    }
    let version = release.get("tag_name")?.as_str()?.trim_start_matches('v');
    numbers(version)?;
    release
        .get("assets")?
        .as_array()?
        .iter()
        .filter_map(|asset| asset.get("name")?.as_str())
        .any(for_this_system)
        .then(|| version.to_owned())
}

/// Uses the HTTPS client each supported system already ships, as Omassh uses
/// the system's own ssh: no second implementation to keep secure, and nothing
/// added to the download. Where it is missing, there is simply no notice.
pub async fn ask() -> Option<String> {
    ask_at(RELEASES).await
}

async fn ask_at(url: &str) -> Option<String> {
    let mut child = async_process::Command::new("curl")
        .args(["--silent", "--fail", "--location"])
        .args(["--max-time", "20", "--max-filesize", "262144"])
        // Named for the program, not for whoever is running it.
        .args(["--user-agent", "omassh"])
        .arg("--")
        .arg(url)
        .stdin(async_process::Stdio::null())
        .stdout(async_process::Stdio::piped())
        .stderr(async_process::Stdio::null())
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()?
        .take(262_145)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    if !child.status().await.ok()?.success() {
        return None;
    }
    offered(std::str::from_utf8(&bytes).ok()?)
}

/// When Omassh last asked, kept beside the settings rather than inside them so
/// that restoring defaults does not turn into asking all over again.
pub struct Record(PathBuf);

impl Record {
    pub fn beside(settings: &Path) -> Option<Self> {
        Some(Self(settings.parent()?.join("updates.json")))
    }

    fn asked(&self) -> Option<Duration> {
        let text = std::fs::read_to_string(&self.0).ok()?;
        let saved: serde_json::Value = serde_json::from_str(&text).ok()?;
        Some(Duration::from_secs(saved.get("asked")?.as_u64()?))
    }

    pub fn due(&self) -> bool {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok();
        match (now, self.asked()) {
            // A clock that has gone backwards must not silence the notice for
            // ever, so anything but a recent past counts as due.
            (Some(now), Some(asked)) => now < asked || now - asked >= APART,
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    pub fn remember(&self) {
        let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return;
        };
        let _ = std::fs::write(&self.0, format!("{{\"asked\":{}}}\n", now.as_secs()));
    }
}

impl crate::Shell {
    /// Looks once per run, and never at all when the setting is off or there
    /// is no settings folder to remember the answer in.
    pub(crate) fn look_for_an_update(&mut self, cx: &mut gpui::Context<Self>) {
        if self.looked_for_update || !self.prefs.check_for_updates || cfg!(test) {
            return;
        }
        let Some(record) = self.path.as_deref().and_then(Record::beside) else {
            return;
        };
        self.looked_for_update = true;
        if !record.due() {
            return;
        }
        // Keep process creation off the render thread, as the SSH check does.
        let asking = cx.background_spawn(async move {
            let found = ask().await;
            record.remember();
            found
        });
        self.update_task = Some(cx.spawn(async move |this, cx| {
            let found = asking.await;
            let _ = this.update(cx, |shell, cx| {
                shell.update_task = None;
                shell.newer_version = found.filter(|v| newer(v, running()));
                cx.notify();
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_read_as_numbers_so_nine_comes_before_twenty_four() {
        assert!(newer("0.24.0", "0.9.9"));
        assert!(newer("0.24.1", "0.24.0"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(!newer("0.24.1", "0.24.1"));
        assert!(!newer("0.24.0", "0.24.1"));
        // Nothing it cannot read is ever called newer.
        assert!(!newer("latest", "0.24.1"));
        assert!(!newer("0.25", "0.24.1"));
        assert!(!newer("0.25.0.1", "0.24.1"));
        assert!(!newer("", "0.24.1"));
    }

    fn release(tag: &str, assets: &[&str]) -> String {
        let names: Vec<String> = assets
            .iter()
            .map(|n| format!("{{\"name\":\"{n}\"}}"))
            .collect();
        format!(
            "{{\"tag_name\":\"{tag}\",\"draft\":false,\"prerelease\":false,\"assets\":[{}]}}",
            names.join(",")
        )
    }

    /// A release is published before every download is attached to it: the
    /// macOS one waits on Apple. Announcing it then would send people to a
    /// page with nothing on it for their system.
    #[test]
    fn a_release_without_the_download_for_this_system_is_not_offered() {
        let complete = release(
            "0.25.0",
            &[
                "Omassh-0.25.0-macos.dmg",
                "Omassh-0.25.0-windows-setup.exe",
                "omassh-0.25.0-linux-x86_64.tar.gz",
                "omassh_0.25.0_amd64.deb",
            ],
        );
        assert_eq!(offered(&complete).as_deref(), Some("0.25.0"));

        let others = if cfg!(target_os = "macos") {
            ["Omassh-0.25.0-windows-setup.exe", "omassh_0.25.0_amd64.deb"]
        } else if cfg!(windows) {
            ["Omassh-0.25.0-macos.dmg", "omassh_0.25.0_amd64.deb"]
        } else {
            ["Omassh-0.25.0-macos.dmg", "Omassh-0.25.0-windows-setup.exe"]
        };
        assert_eq!(offered(&release("0.25.0", &others)), None);
        assert_eq!(offered(&release("0.25.0", &[])), None);
    }

    #[test]
    fn nothing_unreadable_or_unfinished_is_ever_offered() {
        assert_eq!(offered("not json at all"), None);
        assert_eq!(offered("{}"), None);
        let dmg = [
            "Omassh-0.25.0-macos.dmg",
            "Omassh-0.25.0-windows-setup.exe",
            "omassh-0.25.0-linux-x86_64.tar.gz",
        ];
        assert_eq!(
            offered(&release("0.25.0", &dmg).replace("\"draft\":false", "\"draft\":true")),
            None
        );
        assert_eq!(
            offered(
                &release("0.25.0", &dmg).replace("\"prerelease\":false", "\"prerelease\":true")
            ),
            None
        );
        assert_eq!(offered(&release("nightly", &dmg)), None);
    }

    /// Running the system's curl is the part that can only fail on a machine,
    /// not in a type: a flag it does not take, a program that is not there, a
    /// pipe read the wrong way. Answered here by a socket of our own, so the
    /// test needs no host outside this machine.
    #[test]
    #[ignore = "requires a local socket and curl"]
    fn the_lookup_runs_the_systems_own_curl_and_reads_back_what_it_sends() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = release(
            "0.99.0",
            &[
                "Omassh-0.99.0-macos.dmg",
                "Omassh-0.99.0-windows-setup.exe",
                "omassh-0.99.0-linux-x86_64.tar.gz",
                "omassh_0.99.0_amd64.deb",
            ],
        );
        let serving = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // Read the request first: a reply to a socket still being written
            // to is discarded on some systems.
            let _ = stream.read(&mut [0; 2048]);
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        });
        let found = futures_lite::future::block_on(ask_at(&format!(
            "http://127.0.0.1:{port}/releases/latest"
        )));
        serving.join().unwrap();
        assert_eq!(found.as_deref(), Some("0.99.0"));
    }

    /// Nothing is announced when there is no answer at all, which is what a
    /// machine without curl, or without a way out, looks like.
    #[test]
    #[ignore = "requires a local socket"]
    fn a_lookup_that_goes_nowhere_announces_nothing() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let found = futures_lite::future::block_on(ask_at(&format!("http://127.0.0.1:{port}/")));
        assert_eq!(found, None);
    }

    #[test]
    fn omassh_asks_once_a_day_however_often_it_is_opened() {
        let dir = tempfile::tempdir().unwrap();
        let record = Record::beside(&dir.path().join("settings.json")).unwrap();
        assert!(record.due(), "a profile that has never asked is due");
        record.remember();
        assert!(
            !record.due(),
            "asking again at once would make it a visitor"
        );

        // A day ago, and a clock that has since gone backwards.
        let long_ago = SystemTime::now().duration_since(UNIX_EPOCH).unwrap() - APART;
        std::fs::write(&record.0, format!("{{\"asked\":{}}}", long_ago.as_secs())).unwrap();
        assert!(record.due());
        std::fs::write(&record.0, "{\"asked\":99999999999}").unwrap();
        assert!(
            record.due(),
            "a clock in the future must not silence it for ever"
        );
    }
}
