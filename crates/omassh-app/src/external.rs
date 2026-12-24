//! Handoff is a fresh interactive login. Never pass a Keychain reference,
//! askpass channel or password to the terminal application.
#[cfg(not(any(windows, target_os = "macos")))]
use crate::openssh;
use crate::{Cmd, Overlay, Shell};
use async_process::Command;
#[cfg(target_os = "macos")]
use async_process::Stdio;
use gpui::{AppContext, Context};
#[cfg(not(any(windows, target_os = "macos")))]
use std::path::PathBuf;
use std::{ffi::OsString, path::Path};

#[cfg(target_os = "macos")]
const TERMINAL: &str = r#"on run argv
    set commandLine to "exec /usr/bin/env SSH_ASKPASS_REQUIRE=never"
    repeat with itemValue in argv
        set commandLine to commandLine & " " & quoted form of (contents of itemValue)
    end repeat
    tell application id "com.apple.Terminal"
        do script commandLine
        activate
    end tell
end run"#;

#[cfg(target_os = "macos")]
async fn launch(client: &Path, args: &[OsString]) -> Result<(), &'static str> {
    // The script is constant. Only Terminal's shell sees the quoted argv.
    let status = Command::new("/usr/bin/osascript")
        .args(["-e", TERMINAL])
        .arg(client)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
    if status.is_ok_and(|s| s.success()) {
        Ok(())
    } else {
        Err("Could not open Terminal. Check Automation in System Settings → Privacy & Security.")
    }
}

/// Every one takes the command to run in its own way. The first is the choice
/// a desktop was told about, the second what Debian and Ubuntu call theirs.
#[cfg(not(any(windows, target_os = "macos")))]
const TERMINALS: [(&str, &[&str]); 13] = [
    ("xdg-terminal-exec", &[]),
    ("x-terminal-emulator", &["-e"]),
    ("gnome-terminal", &["--"]),
    ("ptyxis", &["--new-window", "--"]),
    ("kgx", &["--"]),
    ("konsole", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("ghostty", &["-e"]),
    ("kitty", &["--"]),
    ("alacritty", &["-e"]),
    ("foot", &[]),
    ("wezterm", &["start", "--"]),
    ("xterm", &["-e"]),
];

/// The program to start and what goes before the command. `chosen` is what the
/// user has in `$TERMINAL`, by name or by path.
#[cfg(not(any(windows, target_os = "macos")))]
fn terminal(
    chosen: Option<OsString>,
    find: impl Fn(&str) -> Option<PathBuf>,
) -> Option<(PathBuf, &'static [&'static str])> {
    let own = chosen.and_then(|name| {
        let path = Path::new(&name);
        let program = if path.is_absolute() {
            path.is_file().then(|| path.to_owned())
        } else {
            find(path.to_str()?)
        }?;
        let known = path.file_name().and_then(|file| file.to_str());
        let known = TERMINALS.iter().find(|(name, _)| Some(*name) == known);
        Some((program, known.map_or(&["-e"][..], |(_, before)| before)))
    });
    own.or_else(|| {
        TERMINALS
            .iter()
            .find_map(|(name, before)| Some((find(name)?, *before)))
    })
}

#[cfg(not(target_os = "macos"))]
async fn launch(client: &Path, args: &[OsString]) -> Result<(), &'static str> {
    #[cfg(windows)]
    let mut cmd = {
        use async_process::windows::CommandExt;
        let mut command = Command::new(client);
        command.creation_flags(0x0000_0010); // CREATE_NEW_CONSOLE
        command
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let (program, before) = terminal(std::env::var_os("TERMINAL"), |name| {
            openssh::find_tool(name, None)
        })
        .ok_or("Install a terminal such as GNOME Terminal, Konsole or xterm.")?;
        let mut command = Command::new(program);
        command.args(before).arg(client);
        command
    };
    // async-process reaps detached children without waiting for their login.
    cmd.args(args)
        .env("SSH_ASKPASS_REQUIRE", "never")
        .spawn()
        .map(drop)
        .map_err(|_| "Could not start an external terminal.")
}

impl Shell {
    pub fn external(&mut self, cx: &mut Context<Self>) {
        let Some(Overlay::Review(host, _)) = self.overlay else {
            return;
        };
        if self.resume.is_none() && self.resume_warning.is_some() {
            return;
        }
        let (Ok(mut plan), Ok(client)) = (self.launch_plan(host), self.client()) else {
            return;
        };
        let client = client.to_owned();
        self.handing_off = true;
        self.saving = true;
        self.connect_error = None;
        let task = cx.background_spawn(async move {
            crate::connect::keep_alive(&client, &mut plan.args).await;
            launch(&client, &plan.args).await
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                s.handing_off = false;
                s.saving = false;
                match result {
                    Ok(()) => {
                        s.record_launch(host, &plan.connection, true);
                        s.dispatch(Cmd::Dismiss, cx);
                    }
                    Err(error) => s.connect_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(all(test, not(any(windows, target_os = "macos"))))]
#[test]
fn the_external_terminal_is_the_one_the_user_chose_then_the_desktops() {
    let installed = |names: &'static [&str]| {
        move |name: &str| {
            names
                .contains(&name)
                .then(|| Path::new("/usr/bin").join(name))
        }
    };
    let found = |chosen: Option<&str>, names| {
        let (program, before) = terminal(chosen.map(Into::into), installed(names))?;
        Some((program.to_str()?.to_owned(), before))
    };
    let all: &'static [&str] = &["foot", "xdg-terminal-exec", "wezterm", "st"];
    assert_eq!(
        found(None, all),
        Some(("/usr/bin/xdg-terminal-exec".into(), &[][..]))
    );
    assert_eq!(
        found(Some("wezterm"), all),
        Some(("/usr/bin/wezterm".into(), &["start", "--"][..]))
    );
    // One nobody listed most likely follows xterm.
    assert_eq!(
        found(Some("st"), all),
        Some(("/usr/bin/st".into(), &["-e"][..]))
    );
    assert_eq!(
        found(Some("gone"), &["foot"]),
        Some(("/usr/bin/foot".into(), &[][..]))
    );
    assert_eq!(found(None, &[]), None);
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn terminal_quotes_arguments_without_running_the_login() {
    // Exercise the actual AppleScript quoting loop without addressing Terminal.
    let quote = TERMINAL
        .split_once("    tell application")
        .unwrap()
        .0
        .to_owned()
        + "    return commandLine\nend run";
    let sample = "/tmp/it's $(echo wrong); ! $HOME";
    let result = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &quote, "/usr/bin/printf", "%s", sample])
        .output()
        .unwrap();
    assert!(result.status.success());
    let out = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(String::from_utf8(result.stdout).unwrap())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout, sample.as_bytes());
}
