//! The diagnostics panel reports the actual desktop launch environment.
use crate::{
    Cmd, Icon, Shell,
    openssh::{self, Agent, Problem, Source},
    theme::*,
};
use gpui::{prelude::*, *};
use std::path::Path;

impl Shell {
    pub(crate) fn check_ssh(&mut self, cx: &mut Context<Self>) {
        if self.ssh_task.is_some() {
            return;
        }
        // Keep filesystem access and process creation off the render thread.
        // Closing the panel is safe while a check is in flight.
        let check = cx.background_spawn(openssh::inspect());
        self.ssh_task = Some(cx.spawn(async move |this, cx| {
            let report = check.await;
            let _ = this.update(cx, |s, cx| {
                s.ssh = Some(report);
                s.ssh_task = None;
                cx.notify();
            });
        }));
    }

    pub(crate) fn client_label(&self) -> String {
        match &self.ssh {
            Some(r) => match &r.client {
                Ok(client) => client.version.clone(),
                Err(_) => "Check installation".into(),
            },
            None => "Checking…".into(),
        }
    }

    pub(crate) fn agent_color(&self) -> u32 {
        let c = self.prefs.colors();
        match self.ssh.as_ref().map(|r| r.agent) {
            None => c.dim,
            Some(Agent::Available) => c.green,
            Some(Agent::Empty) => c.blue,
            Some(_) => c.amber,
        }
    }

    pub(crate) fn ssh_status(&self) -> &'static str {
        let Some(r) = &self.ssh else {
            return "Checking SSH…";
        };
        if r.client.is_err() {
            return "Check OpenSSH";
        }
        match r.agent {
            Agent::Available => "Agent ready",
            Agent::Empty => "Agent empty",
            Agent::Timeout => "Agent timed out",
            _ => "Check agent",
        }
    }

    pub(crate) fn agent_hint(&self) -> &'static str {
        let named = self.ssh.as_ref().is_some_and(|r| r.socket_set);
        match self.ssh.as_ref().map(|r| r.agent) {
            None => "Checking the SSH agent for this app…",
            Some(Agent::Available) => {
                "The agent reports loaded identities. This check does not test a host login."
            }
            Some(Agent::Empty) => "Load a key in this agent, then check again.",
            Some(Agent::NoSocket) => {
                "Start your agent and make SSH_AUTH_SOCK available to desktop apps, then relaunch Omassh."
            }
            Some(Agent::MissingHelper) => {
                "Install ssh-add with your OpenSSH client and check again."
            }
            // The service that Windows comes with, which starts out disabled.
            Some(Agent::Unreachable) if !named => {
                "Turn on the OpenSSH Authentication Agent service in Windows, then check again."
            }
            Some(Agent::Unreachable) => {
                "Start your agent or check the desktop session’s agent settings, then relaunch Omassh."
            }
            Some(Agent::Timeout) => {
                "The agent did not respond in time. Check that your agent is running and try again."
            }
            Some(Agent::Failed) => {
                "The agent check failed. Check your agent and the selected ssh-add installation."
            }
        }
    }

    pub(crate) fn diagnostics(&self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let checking = self.ssh_task.is_some();
        let header = row()
            .h(px(51.))
            .px(px(18.))
            .gap(px(10.))
            .border_b_1()
            .border_color(rgb(c.line))
            .child(icon(Icon::Term).text_color(rgb(c.blue)))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("OpenSSH diagnostics"),
            )
            .child(spacer())
            .child(self.tool(
                "ssh-close",
                "Close diagnostics",
                Icon::Close,
                Cmd::Dismiss,
                cx,
            ));
        let mut body = col()
            .id("ssh-results")
            .overflow_y_scroll()
            .max_h(px(334.))
            .p(px(18.))
            .gap(px(14.));
        let line = |name: &'static str, value: String| {
            row()
                .gap(px(8.))
                .flex_none()
                .child(
                    div()
                        .w(px(128.))
                        .flex_none()
                        .text_color(rgb(c.muted))
                        .text_size(px(12.))
                        .child(name),
                )
                .child(
                    div()
                        .id(name)
                        .min_w_0()
                        .overflow_x_scroll()
                        .whitespace_nowrap()
                        .child(value),
                )
        };
        let status = |ic: Icon, name: &'static str, text: &str, color: u32| {
            row()
                .gap(px(8.))
                .flex_none()
                .child(icon(ic).size(px(15.)).text_color(rgb(c.muted)))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                .child(spacer())
                .child(dot(color))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(color))
                        .child(text.to_owned()),
                )
        };
        let note = |text: &'static str| {
            div()
                .text_size(px(12.))
                .text_color(rgb(c.muted))
                .line_height(px(17.))
                .child(text)
        };
        let section = || col().gap(px(8.)).flex_none();
        let rule = || div().flex_none().h(px(1.)).bg(rgb(c.line));
        if let Some(r) = &self.ssh {
            let client = match &r.client {
                Ok(client) => section()
                    .child(status(Icon::Term, "SSH client", &client.version, c.green))
                    .child(line("Executable", display_path(&client.executable)))
                    .child(line(
                        "Found via",
                        match client.source {
                            Source::Path => "Launch PATH",
                            Source::Fallback => "Standard location outside PATH",
                        }
                        .into(),
                    )),
                Err(problem) => {
                    let (label, hint) = match problem {
                        Problem::Missing => (
                            "Not found",
                            "Install OpenSSH or add its directory to the app’s PATH and relaunch.",
                        ),
                        Problem::Invalid => (
                            "Unrecognized client",
                            "Check that ssh -V reports an OpenSSH version.",
                        ),
                        Problem::Failed => (
                            "Could not run",
                            "Check your OpenSSH installation and execute permissions.",
                        ),
                        Problem::Timeout => (
                            "Timed out",
                            "Check that ssh -V completes without waiting for input.",
                        ),
                    };
                    section()
                        .child(status(Icon::Term, "SSH client", label, c.amber))
                        .child(note(hint))
                }
            };
            let agent = match r.agent {
                Agent::Available => "Reachable · Identities loaded",
                Agent::Empty => "Reachable · No identities",
                Agent::NoSocket => "No socket configured",
                Agent::Unreachable => "Unreachable",
                Agent::MissingHelper => "Missing ssh-add",
                Agent::Timeout => "Timed out",
                Agent::Failed => "Check failed",
            };
            let socket = if r.socket_set {
                "Set at launch"
            } else if r.client.as_ref().is_ok_and(|c| c.microsoft()) {
                "Unset · Using the Windows service"
            } else {
                "Unset"
            };
            let check = match (r.agent, r.helper.as_deref()) {
                (Agent::NoSocket, _) => "Skipped · No socket".into(),
                (_, Some(helper)) => format!("{} -l", display_path(helper)),
                (_, None) => "ssh-add not found".into(),
            };
            let dirs: Vec<_> = r.path.iter().flat_map(std::env::split_paths).collect();
            let state = match &r.path {
                None => "Not set".to_owned(),
                Some(p) if p.is_empty() => "Empty".to_owned(),
                Some(_) if dirs.len() == 1 => "1 entry".to_owned(),
                Some(_) => format!("{} entries", dirs.len()),
            };
            let mut paths = row()
                .id("ssh-paths")
                .overflow_x_scroll()
                .gap(px(6.))
                .pb(px(2.));
            for dir in dirs {
                let chosen = r
                    .client
                    .as_ref()
                    .is_ok_and(|v| v.executable.parent() == Some(&dir));
                let text = if dir.is_absolute() {
                    display_path(&dir)
                } else {
                    "Skipped relative entry".into()
                };
                paths = paths.child(
                    div()
                        .flex_none()
                        .rounded(px(5.))
                        .px(px(8.))
                        .py(px(4.))
                        .bg(rgb(if chosen { c.selected } else { c.base }))
                        .text_color(rgb(if chosen { c.blue } else { c.muted }))
                        .text_size(px(12.))
                        .whitespace_nowrap()
                        .child(text),
                );
            }
            body = body
                .child(client)
                .child(rule())
                .child(
                    section()
                        .child(status(Icon::Key, "SSH agent", agent, self.agent_color()))
                        .child(line("SSH_AUTH_SOCK", socket.into()))
                        .child(line("Agent check", check))
                        .child(note(self.agent_hint())),
                )
                .child(rule())
                .child(
                    section()
                        .child(
                            row()
                                .gap(px(8.))
                                .child(icon(Icon::Folder).size(px(15.)).text_color(rgb(c.muted)))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child("Launch PATH"))
                                .child(spacer())
                                .child(
                                    div().text_size(px(12.)).text_color(rgb(c.dim)).child(state),
                                ),
                        )
                        .child(paths),
                );
        } else {
            body = body.child(note("Checking OpenSSH and the local agent…"));
        }
        let footer = row()
            .h(px(52.))
            .px(px(16.))
            .gap(px(8.))
            .border_t_1()
            .border_color(rgb(c.line))
            .child(note("Local checks only. No host connection."))
            .child(spacer())
            .child(
                self.button("refresh-ssh", "Check again", Cmd::RefreshSsh, cx)
                    .px(px(10.))
                    .h(px(30.))
                    .gap(px(7.))
                    .text_color(rgb(c.blue))
                    .child(if checking {
                        "Checking…"
                    } else {
                        "Check again"
                    })
                    .child(key(
                        if cfg!(target_os = "macos") {
                            "⌘ R"
                        } else {
                            "Ctrl R"
                        },
                        c,
                    )),
            )
            .child(
                self.button("ssh-done", "Done", Cmd::Dismiss, cx)
                    .px(px(14.))
                    .h(px(30.))
                    .bg(rgb(c.selected))
                    .child("Done"),
            );
        col().w(px(566.)).child(header).child(body).child(footer)
    }
}

// The panel may be screenshared. Avoid usernames and control characters.
fn display_path(path: &Path) -> String {
    let path = dirs::home_dir()
        .and_then(|home| path.strip_prefix(home).ok())
        .map(|tail| Path::new("~").join(tail))
        .unwrap_or_else(|| path.to_path_buf());
    path.to_string_lossy()
        .chars()
        .filter(|ch| !ch.is_control())
        .collect()
}
