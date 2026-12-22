//! Handoff is a fresh interactive login. Never pass a Keychain reference,
//! askpass channel or password to the terminal application.
#[cfg(not(any(windows, target_os = "macos")))]
use crate::openssh;
use crate::{Cmd, Overlay, Shell};
use async_process::Command;
#[cfg(target_os = "macos")]
use async_process::Stdio;
use gpui::{AppContext, Context};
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
        let (terminal, separator) = [
            ("x-terminal-emulator", "-e"),
            ("gnome-terminal", "--"),
            ("konsole", "-e"),
            ("kitty", "--"),
            ("alacritty", "-e"),
            ("xterm", "-e"),
        ]
        .into_iter()
        .find_map(|(name, flag)| openssh::find_tool(name, None).map(|p| (p, flag)))
        .ok_or("Install a terminal such as GNOME Terminal, Konsole or xterm.")?;
        let mut command = Command::new(terminal);
        command.arg(separator).arg(client);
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
        let (Ok(plan), Ok(client)) = (self.launch_plan(host), self.client()) else {
            return;
        };
        let client = client.to_owned();
        self.handing_off = true;
        self.saving = true;
        self.connect_error = None;
        let task = cx.background_spawn(async move { launch(&client, &plan.args).await });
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
