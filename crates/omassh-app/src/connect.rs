//! Only a confirmed review may start a network connection. Build a new
//! argument vector from the catalog, never from a demo session or command.
use crate::{
    Cmd, Overlay, Shell,
    catalog::{Catalog, Connection, Id, Kind, Method},
    form::{valid_address, valid_jump},
    theme::*,
    workspace::Axis,
};
use gpui::{prelude::*, *};
use omassh_terminal::{Rgb as Color, TerminalView, Theme};
use std::{collections::HashSet, ffi::OsString};

use omassh_core::vault::{self, Reference, Secret};
use omassh_terminal::askpass::Password;

pub(super) struct Plan {
    pub saved: Option<Reference>,
    pub connection: Connection,
    pub auth: String,
    needs_password: bool,
    pub args: Vec<OsString>,
}

pub(super) fn valid_login(user: &str) -> bool {
    !user.starts_with('-')
        && user
            .chars()
            .all(|c| c.is_alphanumeric() || "_.-+".contains(c))
}

fn route(data: &Catalog, mut name: String) -> Result<String, &'static str> {
    let mut hops = Vec::new();
    let mut seen = HashSet::new();
    while !name.is_empty() {
        if let Some(id) = data.named(Kind::Host, &name) {
            if !seen.insert(id) {
                return Err("Remove the loop in this jump route.");
            }
            let host = &data.hosts[&id];
            let fields = data.resolve(&host.profile);
            if !valid_address(&host.addr) || !valid_login(&fields.user.text) {
                return Err("Check the jump host’s address and username.");
            }
            let mut dest = host.addr.clone();
            if dest.contains(':') && !dest.starts_with('[') {
                dest = format!("[{dest}]");
            }
            if let Some(port) = host.port {
                dest.push_str(&format!(":{port}"));
            }
            if !fields.user.text.is_empty() {
                dest = format!("{}@{dest}", fields.user.text);
            }
            hops.push(dest);
            name = fields.jump.text;
        } else {
            if !valid_jump(&name) || name.split_once('@').is_some_and(|(u, _)| !valid_login(u)) {
                return Err("Check the jump destination.");
            }
            hops.push(name);
            break;
        }
    }
    hops.reverse();
    Ok(hops.join(","))
}

pub(super) fn plan(data: &Catalog, id: Id) -> Result<Plan, &'static str> {
    build(data, id, None)
}

fn build(
    data: &Catalog,
    id: Id,
    tunnel: Option<&omassh_core::tunnel::Tunnel>,
) -> Result<Plan, &'static str> {
    let h = data.hosts.get(&id).ok_or("Choose an existing host.")?;
    let fields = data.resolve(&h.profile);
    let user = fields.user.text;
    if !valid_address(&h.addr) || !valid_login(&user) || h.port == Some(0) {
        return Err("Check the address, port and SSH username in the host editor.");
    }
    let jump = route(data, fields.jump.text)?;
    // A new interactive session must not reuse an existing control master
    // or start configured forwards or a remote command behind the preview.
    let mut args: Vec<OsString> = [
        "-o",
        "ControlPath=none",
        "-o",
        "ControlMaster=no",
        "-o",
        "ForwardAgent=no",
        "-o",
        "PermitLocalCommand=no",
        "-o",
        "RemoteCommand=none",
        "-o",
        "ConnectTimeout=15",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    if let Some(rule) = tunnel {
        let spec = rule.spec().ok_or("Check the tunnel addresses and ports.")?;
        args.extend(
            ["-T", "-N", "-v", rule.kind.flag(), &spec]
                .into_iter()
                .map(OsString::from),
        );
        for option in [
            "ClearAllForwardings=no",
            "ExitOnForwardFailure=yes",
            "ForkAfterAuthentication=no",
            "ServerAliveInterval=15",
            "ServerAliveCountMax=3",
            "GatewayPorts=no",
            "ForwardX11=no",
            "StrictHostKeyChecking=yes",
            "UpdateHostKeys=no",
            "AddKeysToAgent=no",
        ] {
            args.extend(["-o".into(), option.into()]);
        }
    } else {
        args.insert(0, "-tt".into());
        args.extend(["-o".into(), "ClearAllForwardings=yes".into()]);
    }
    if !user.is_empty() {
        args.extend(["-l".into(), user.clone().into()]);
    }
    if let Some(port) = h.port {
        args.extend(["-p".into(), port.to_string().into()]);
    }
    if !jump.is_empty() {
        args.extend(["-J".into(), jump.clone().into()]);
    }
    let key = fields.key.text;
    let auth = if !key.is_empty() {
        if key.contains(char::is_control)
            || key.contains("PRIVATE KEY-----")
            || key.starts_with('-')
        {
            return Err("Choose a private key file by its path.");
        }
        args.extend(
            ["-o", "IdentitiesOnly=yes", "-i", &key]
                .into_iter()
                .map(OsString::from),
        );
        format!("Key  ·  {key}")
    } else {
        match fields.method {
            Some(Method::Password) => {
                args.extend(
                    [
                        "-o",
                        "PreferredAuthentications=keyboard-interactive,password",
                    ]
                    .into_iter()
                    .map(OsString::from),
                );
                "Password  ·  Prompt in terminal".into()
            }
            Some(Method::Agent) => {
                args.extend(
                    [
                        "-o",
                        "IdentityFile=none",
                        "-o",
                        "IdentitiesOnly=no",
                        "-o",
                        "PreferredAuthentications=publickey",
                    ]
                    .into_iter()
                    .map(OsString::from),
                );
                "SSH agent".into()
            }
            _ => "OpenSSH defaults".into(),
        }
    };
    let address = h.addr.trim_start_matches('[').trim_end_matches(']');
    args.extend(["--".into(), address.into()]);
    let mut connection = data.connect(id);
    connection.user = user;
    connection.jump = jump;
    let saved = if key.is_empty()
        && connection.jump.is_empty()
        && fields.method == Some(Method::Password)
    {
        fields.secret
    } else {
        None
    };
    let mut result = Plan {
        saved,
        args,
        connection,
        auth,
        needs_password: fields.method == Some(Method::Password) && key.is_empty(),
    };
    if tunnel.is_some() {
        result.unattended()?;
    }
    Ok(result)
}

impl Plan {
    fn unattended(&mut self) -> Result<(), &'static str> {
        if self.needs_password && self.saved.is_none() {
            return Err(
                "This host needs a key, agent or direct saved password for background access.",
            );
        }
        let args = &mut self.args;
        if self.saved.is_some() {
            args.splice(
                0..0,
                [
                    "-o",
                    "BatchMode=no",
                    "-o",
                    "PreferredAuthentications=password",
                    "-o",
                    "NumberOfPasswordPrompts=1",
                ]
                .into_iter()
                .map(OsString::from),
            );
        } else {
            args.splice(
                0..0,
                ["-o", "BatchMode=yes"].into_iter().map(OsString::from),
            );
        }
        Ok(())
    }

    pub fn into_sftp(mut self) -> Result<Self, &'static str> {
        self.background()?;
        self.args.insert(0, "-s".into());
        self.args.push("sftp".into());
        Ok(self)
    }

    pub fn into_script(mut self) -> Result<Self, &'static str> {
        self.background()?;
        // Script bytes go through stdin, never process arguments.
        self.args.splice(0..0, ["-o".into(), "StdinNull=no".into()]);
        self.args.extend(["sh".into(), "-s".into()]);
        Ok(self)
    }

    fn background(&mut self) -> Result<(), &'static str> {
        self.unattended()?;
        let tty = self
            .args
            .iter_mut()
            .find(|a| *a == "-tt")
            .ok_or("Invalid SSH plan.")?;
        *tty = "-T".into();
        self.args.splice(
            0..0,
            [
                "-o",
                "StrictHostKeyChecking=yes",
                "-o",
                "UpdateHostKeys=no",
                "-o",
                "ForkAfterAuthentication=no",
                "-o",
                "ForwardX11=no",
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ServerAliveCountMax=3",
            ]
            .into_iter()
            .map(OsString::from),
        );
        Ok(())
    }
}

pub fn direct_login(config: &str) -> Result<(), &'static str> {
    for line in config.lines() {
        if let Some(("proxyjump" | "proxycommand", value)) = line.split_once(' ')
            && value != "none"
        {
            return Err("Use a key or agent with an SSH proxy.");
        }
    }
    Ok(())
}

impl Settings {
    pub fn terminal_theme(&self) -> Theme {
        let c = self.colors();
        let h = Color::hex;
        let palette = if self.light {
            [
                0x202a40, 0xb42642, 0x147458, 0x98570c, 0x235aae, 0x6540a0, 0x126882, 0x707a90,
                0x596677, 0xc13254, 0x08755f, 0x935703, 0x235ab9, 0x7540bb, 0x006e88, 0x374566,
            ]
        } else {
            [
                0x32344a, 0xf7768e, 0x73d6ac, 0xe0af68, 0x8cb4ff, 0xbb9af7, 0x69cbd4, 0xc1c9df,
                0x65738a, 0xff8097, 0x94e8bd, 0xf1bc74, 0x99bfff, 0xc5adff, 0x89ddff, 0xe7ebf8,
            ]
        };
        Theme {
            fg: h(c.text),
            bg: h(c.base),
            cursor: h(c.blue),
            selection_bg: h(c.selected),
            palette16: palette.map(h),
        }
    }
}

impl Shell {
    pub fn terminal(&self) -> Option<&Entity<TerminalView>> {
        self.terminals.get(&self.ws.active()?)
    }

    pub fn session_label(&self, id: Id, cx: &App) -> Option<&'static str> {
        use omassh_terminal::holder::State::*;
        if self.ending.contains(&id) {
            return Some("Ending…");
        }
        Some(match self.session_state(id, cx)? {
            Live => "SSH",
            Attaching => "Attaching…",
            Ended(Some(0)) => "Ended",
            Ended(Some(255)) => "SSH disconnected",
            Ended(_) => "Session ended",
            Lost => "Session lost",
            Unavailable => "Unavailable",
        })
    }

    pub fn session_state(&self, id: Id, cx: &App) -> Option<omassh_terminal::holder::State> {
        self.terminals
            .get(&id)
            .map(|t| t.read(cx).state)
            .or_else(|| {
                self.resume
                    .as_ref()?
                    .handles
                    .contains_key(&id)
                    .then_some(omassh_terminal::holder::State::Unavailable)
            })
    }

    pub fn client(&self) -> Result<&std::path::Path, &'static str> {
        self.ssh
            .as_ref()
            .ok_or("Checking OpenSSH…")?
            .client
            .as_ref()
            .map(|c| c.executable.as_path())
            .map_err(|_| "Open SSH diagnostics and check the client installation.")
    }

    pub fn saved_login(&mut self, cx: &mut Context<Self>) {
        let Some((host, axis, replace)) = self.review_target(self.overlay) else {
            return;
        };
        let Some(reference) = plan(&self.ws.catalog, host).ok().and_then(|p| p.saved) else {
            return;
        };
        if self.resume.is_none()
            && let Some(message) = self.resume_warning
        {
            self.connect_error = Some(message);
            cx.notify();
            return;
        }
        if self.client().is_err() {
            return;
        }
        self.saving = true;
        let read = cx.background_spawn(async move { vault::read(&reference) });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |s, cx| {
                s.saving = false;
                match result.and_then(|value| s.connect(host, axis, replace, Some(value), cx)) {
                    Ok(()) => s.dispatch(Cmd::Dismiss, cx),
                    Err(message) => {
                        s.connect_error = Some(message);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn launch_plan(&self, host: Id) -> Result<Plan, &'static str> {
        self.client_plan(host, None)
    }

    pub fn client_plan(
        &self,
        host: Id,
        tunnel: Option<&omassh_core::tunnel::Tunnel>,
    ) -> Result<Plan, &'static str> {
        let plan = build(&self.ws.catalog, host, tunnel)?;
        // All network tests use an isolated config with a pinned loopback key.
        #[cfg(test)]
        let plan = {
            let mut plan = plan;
            let config = self.test_config.as_ref().ok_or("Missing test config.")?;
            plan.args
                .splice(0..0, [OsString::from("-F"), config.as_os_str().to_owned()]);
            plan
        };
        Ok(plan)
    }

    pub fn connect(
        &mut self,
        host: Id,
        axis: Option<Axis>,
        replace: Option<Id>,
        secret: Option<Secret>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if let Some(id) = replace
            && !self.can_reconnect(id, cx)
        {
            return Err("Session changed. Review it again.");
        }
        let mut plan = self.launch_plan(host)?;
        let password = if let Some(value) = secret {
            if plan.saved.is_none() {
                return Err("Use the OpenSSH prompt for this host.");
            }
            // OpenSSH takes the first value. Restrict the saved login to one
            // password attempt on an already verified host. A trust question,
            // key passphrase or arbitrary keyboard-interactive challenge must
            // never receive a saved answer.
            plan.args.splice(
                0..0,
                [
                    "-o",
                    "PreferredAuthentications=password",
                    "-o",
                    "NumberOfPasswordPrompts=1",
                    "-o",
                    "StrictHostKeyChecking=yes",
                    "-o",
                    "BatchMode=no",
                ]
                .into_iter()
                .map(OsString::from),
            );
            let address = self.ws.catalog.hosts[&host].addr.trim_matches(['[', ']']);
            Some(Password {
                helper: std::env::current_exe()
                    .map_err(|_| "Cannot locate the password helper.")?,
                login: format!("{}@{address}", plan.connection.user),
                value,
            })
        } else {
            None
        };
        if !self.demo() {
            let executable = std::env::current_exe().map_err(|_| "Cannot locate Omassh.")?;
            let program = self.client()?.to_owned();
            let theme = self.prefs.terminal_theme();
            let id = self.register(host, plan.connection, axis, replace, |endpoint, profile| {
                endpoint
                    .launch(profile, &executable, &program, &plan.args, password, theme)
                    .is_ok()
            })?;
            self.record_launch(host, &self.ws.sessions[&id].connection.clone(), false);
            self.attach_session(id, true, cx);
            return Ok(());
        }
        let terminal = TerminalView::open(
            self.client()?,
            &plan.args,
            password,
            self.prefs.terminal_theme(),
            self.prefs.font,
            cx,
        )
        .map_err(
            |_| "Could not start the terminal. Check the OpenSSH installation and try again.",
        )?;
        cx.subscribe(&terminal, |_, _, _: &omassh_terminal::Exit, cx| cx.notify())
            .detach();
        let id = self.ws.open_ssh(host, plan.connection, axis);
        self.bind_session(id, terminal, cx);
        Ok(())
    }

    pub fn review(&self, host: Id, axis: Option<Axis>, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let reconnect = matches!(self.overlay, Some(Overlay::Recover(_)));
        let details = plan(&self.ws.catalog, host);
        let saved = details.as_ref().is_ok_and(|p| p.saved.is_some());
        let client = self.client();
        let problem = self
            .connect_error
            .or(self.resume_warning.filter(|_| self.resume.is_none()))
            .or_else(|| details.as_ref().err().copied())
            .or_else(|| client.err());
        let field = |name: &'static str, value: String| {
            row()
                .gap(px(10.))
                .min_w_0()
                .child(
                    div()
                        .w(px(108.))
                        .flex_none()
                        .text_color(rgb(c.muted))
                        .child(name),
                )
                .child(
                    div()
                        .min_w_0()
                        .id(name)
                        .overflow_x_scroll()
                        .whitespace_nowrap()
                        .child(value),
                )
        };
        let mut body = col().px(px(20.)).py(px(14.)).gap(px(10.));
        let valid = details.is_ok() && client.is_ok();
        if let Ok(plan) = details {
            let h = plan.connection;
            let dest = if h.user.is_empty() {
                h.addr
            } else {
                format!("{}@{}", h.user, h.addr)
            };
            body = body
                .child(field("Destination", dest))
                .child(field("Sign in with", plan.auth));
            if !h.jump.is_empty() {
                body = body.child(field("Jump via", h.jump)).child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(c.muted))
                        .child("OpenSSH config and your agent supply jump host identities."),
                );
            }
        }
        if let Ok(path) = client {
            body = body.child(field("Client", path.to_string_lossy().into_owned()));
        }
        let mut launches = self.history.iter().filter(|item| item.host == host);
        if let Some(last) = launches.next() {
            let count = launches.count() + 1;
            let summary = if count == 1 {
                last.local_time.clone()
            } else {
                format!("{}   ·   {count} in history", last.local_time)
            };
            body = body.child(field("Last launch", summary));
        }
        if valid {
            body = body.child(self.probe_row(cx));
        }
        if saved {
            body = body.child(
                self.button("saved-login", "Use saved password", Cmd::SavedLogin, cx)
                    .h(px(34.))
                    .px(px(9.))
                    .gap(px(8.))
                    .bg(rgb(c.chrome))
                    .text_color(rgb(c.blue))
                    .child(icon(Icon::Key))
                    .child("Use saved password")
                    .child(spacer())
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.muted))
                            .child("Known hosts only"),
                    )
                    .child(key(
                        if cfg!(target_os = "macos") {
                            "⌘ ↵"
                        } else {
                            "Ctrl ↵"
                        },
                        c,
                    )),
            );
        }
        let explanation = if reconnect {
            "A new login replaces this pane’s old output. Check the current host settings above. Previous commands won’t run again."
        } else {
            "Verify new host fingerprints. Connect keeps the shell in Omassh across restarts. External opens a separate terminal and prompts there."
        };
        body = body.child(
            div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(rgb(if problem.is_some() { c.amber } else { c.muted }))
                .child(problem.unwrap_or(explanation)),
        );
        let action = if problem.is_some() && client.is_err() {
            self.button(
                "open-ssh-check",
                "Open diagnostics",
                Cmd::Show(Overlay::Diagnostics),
                cx,
            )
            .child("Diagnostics")
        } else {
            self.button("connect-now", "Connect now", Cmd::ConfirmConnect, cx)
                .gap(px(8.))
                .child(if reconnect { "Reconnect" } else { "Connect" })
                .child(key("↵", c))
        };
        col()
            .w(px(530.))
            .child(
                row()
                    .px(px(18.))
                    .h(px(50.))
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(rgb(c.line))
                    .child(icon(Icon::Term).text_color(rgb(c.blue)))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if reconnect {
                                "Reconnect in this pane"
                            } else {
                                "Connect with OpenSSH"
                            }),
                    )
                    .child(spacer())
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(c.dim))
                            .child(match axis {
                                None if reconnect => "Same pane",
                                None => "New tab",
                                Some(Axis::Down) => "Split down",
                                Some(Axis::Right) => "Split right",
                            }),
                    ),
            )
            .child(
                div()
                    .id("review-body")
                    .max_h(px(318.))
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(
                row()
                    .h(px(52.))
                    .gap(px(8.))
                    .px(px(16.))
                    .border_t_1()
                    .border_color(rgb(c.line))
                    .child(
                        self.button(
                            "review-edit",
                            "Edit destination",
                            Cmd::Edit(Kind::Host, Some(host)),
                            cx,
                        )
                        .p(px(6.))
                        .gap(px(6.))
                        .text_color(rgb(c.muted))
                        .child(icon(Icon::Edit))
                        .child("Edit host"),
                    )
                    .when(!reconnect && !self.demo(), |d| {
                        d.child(self.tool(
                            "files-for-host",
                            "Browse files on this host",
                            Icon::Folder,
                            Cmd::File(crate::files::Action::Review(host)),
                            cx,
                        ))
                        .child(self.tool(
                            "tunnel-for-host",
                            "New tunnel for this host",
                            Icon::Route,
                            Cmd::Edit(Kind::Tunnel, None),
                            cx,
                        ))
                    })
                    .when(valid && !reconnect, |d| {
                        d.child(
                            self.button("external", "Open in external terminal", Cmd::External, cx)
                                .h(px(30.))
                                .px(px(7.))
                                .gap(px(6.))
                                .text_color(rgb(c.muted))
                                .child(icon(Icon::Detach))
                                .child("External")
                                .child(key(
                                    if cfg!(target_os = "macos") {
                                        "⌘ E"
                                    } else {
                                        "Ctrl E"
                                    },
                                    c,
                                )),
                        )
                    })
                    .child(spacer())
                    .child(
                        self.button("review-cancel", "Cancel", Cmd::Dismiss, cx)
                            .px(px(10.))
                            .h(px(30.))
                            .child("Cancel"),
                    )
                    .child(
                        action
                            .h(px(30.))
                            .px(px(12.))
                            .bg(rgb(c.selected))
                            .text_color(rgb(c.blue)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::plan;
    use crate::{catalog::Profile, mock};
    use std::ffi::OsString;
    fn option<'a>(args: &'a [OsString], flag: &str) -> Option<&'a str> {
        args.windows(2)
            .find(|p| p[0] == flag)
            .and_then(|p| p[1].to_str())
    }

    #[test]
    fn a_tunnel_inherits_the_same_route_but_only_binds_the_reviewed_forward() {
        use omassh_core::tunnel::{Forward, Tunnel};
        let db = mock::sample();
        let rule = Tunnel {
            host: 0,
            kind: Forward::Local,
            listen: "127.0.0.1".into(),
            listen_port: 8080,
            dest: "app".into(),
            dest_port: 80,
        };
        let p = super::build(&db, 0, Some(&rule)).unwrap();
        let interactive = plan(&db, 0).unwrap();
        for flag in ["-l", "-i", "-J", "-p", "--"] {
            assert_eq!(option(&p.args, flag), option(&interactive.args, flag))
        }
        assert_eq!(option(&p.args, "-L"), Some("127.0.0.1:8080:app:80"));
        for arg in [
            "-N",
            "-T",
            "BatchMode=yes",
            "ExitOnForwardFailure=yes",
            "StrictHostKeyChecking=yes",
            "ServerAliveInterval=15",
            "ControlPath=none",
            "ForkAfterAuthentication=no",
        ] {
            assert!(p.args.iter().any(|a| a == arg));
        }
        assert!(
            !p.args
                .iter()
                .any(|a| a == "-tt" || a == "ClearAllForwardings=yes")
        );
        assert!(
            interactive
                .args
                .iter()
                .any(|a| a == "ClearAllForwardings=yes")
        );
    }

    #[test]
    fn a_jump_uses_the_saved_address_and_its_own_username_and_port() {
        let mut db = mock::sample();
        db.hosts.get_mut(&3).unwrap().port = Some(2222);
        let args = plan(&db, 0).unwrap().args;
        assert_eq!(option(&args, "-J"), Some("ops@10.1.3.17:2222"));
        assert_eq!(option(&args, "-l"), Some("deploy"));
        assert_eq!(option(&args, "-i"), Some("~/.ssh/prod_ed25519"));
        assert_eq!(option(&args, "--"), Some("10.0.1.11"));
    }

    #[test]
    fn a_key_path_is_one_argument_and_no_demo_username_leaks_into_ssh() {
        let mut db = mock::sample();
        let h = db.hosts.get_mut(&0).unwrap();
        h.addr = "[::1]".into();
        h.port = Some(2202);
        h.profile = Profile {
            key: "/test files/work key".into(),
            ..Default::default()
        };
        let args = plan(&db, 0).unwrap().args;
        assert_eq!(option(&args, "-i"), Some("/test files/work key"));
        assert_eq!(option(&args, "-p"), Some("2202"));
        assert_eq!(option(&args, "--"), Some("::1"));
        assert_eq!(option(&args, "-l"), None);
        assert!(!args.iter().any(|a| a == "StrictHostKeyChecking=no"));
    }

    #[test]
    fn untrusted_fields_cannot_become_ssh_options_or_proxy_expressions() {
        let mut db = mock::sample();
        for jump in [
            "-other",
            "who;cmd@host",
            "who$(cmd)@host",
            "ops@host,other",
            "web-01",
        ] {
            db.hosts.get_mut(&0).unwrap().profile.jump = jump.into();
            assert!(plan(&db, 0).is_err(), "{jump}");
        }
        let h = db.hosts.get_mut(&0).unwrap();
        h.profile = Profile::default();
        h.addr = "-oProxyCommand=bad".into();
        assert!(plan(&db, 0).is_err());
    }
}
