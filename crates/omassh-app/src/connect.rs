//! Only a confirmed review may start a network connection. Build a new
//! argument vector from the catalog, never from a demo session or command.
use crate::{
    Cmd, Overlay, Shell,
    catalog::{Catalog, Connection, Id, Kind, Method, Snippet},
    form::{valid_address, valid_jump},
    openssh::Client,
    snippets::script_text,
    theme::*,
    workspace::Axis,
};
use futures_lite::future;
use gpui::{prelude::*, *};
use omassh_terminal::TerminalView;
use std::{collections::HashSet, ffi::OsString, path::Path};

use omassh_core::{
    tunnel::Tunnel,
    vault::{self, Reference, Secret},
};
use omassh_terminal::askpass::Password;

/// What a connection is for. Only a terminal has somebody there to answer.
#[derive(Clone, Copy)]
pub(super) enum Use<'a> {
    Terminal,
    Tunnel(&'a Tunnel),
    Files,
    Script,
}

/// The client that a plan is for, and the config that tests keep it to.
#[derive(Clone, Copy, Default)]
pub(super) struct Ssh<'a> {
    pub client: Option<&'a Client>,
    pub config: Option<&'a Path>,
}

pub(super) struct Plan {
    pub saved: Option<Reference>,
    pub connection: Connection,
    pub auth: String,
    /// The snippet to type at the first prompt. Only a terminal has one.
    pub at_login: Option<Id>,
    needs_password: bool,
    /// In the order that ssh meets them.
    pub hops: Vec<Hop>,
    pub args: Vec<OsString>,
}

/// A jump host. `-J` takes where it is and has no place for its key.
pub(super) struct Hop {
    pub dest: String,
    pub key: String,
    /// What an ssh of its own needs to log in there.
    pub login: Vec<String>,
}

impl Hop {
    pub fn new(dest: String, key: String) -> Result<Self, &'static str> {
        let mut login = if key.is_empty() {
            vec![]
        } else {
            identity(&key)?.to_vec()
        };
        login.extend(jump_args(&dest).ok_or("Check the jump destination.")?);
        Ok(Self { dest, key, login })
    }
}

fn identity(key: &str) -> Result<[String; 4], &'static str> {
    if key.contains(char::is_control) || key.contains("PRIVATE KEY-----") || key.starts_with('-') {
        return Err("Choose a private key file by its path.");
    }
    Ok(["-o", "IdentitiesOnly=yes", "-i", key].map(Into::into))
}

// ssh -G may bracket any host with an explicit port, including IPv4 and aliases.
pub(super) fn jump_args(jump: &str) -> Option<Vec<String>> {
    let mut args = vec![];
    let address = if let Some((user, address)) = jump.split_once('@') {
        if user.is_empty() || !valid_login(user) {
            return None;
        }
        args.extend(["-l".into(), user.into()]);
        address
    } else {
        jump
    };
    let host = if valid_address(address) {
        address
    } else {
        let (host, port) = address.rsplit_once(':')?;
        if port.parse::<u16>().ok()? == 0 {
            return None;
        }
        args.extend(["-p".into(), port.into()]);
        host
    };
    let host = host
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .unwrap_or(host);
    if !valid_address(host) {
        return None;
    }
    args.extend(["--".into(), host.into()]);
    Some(args)
}

/// What gets ssh past `hops`.
///
/// `-J` tells a hop its user and port and drops the rest. Where one has a key
/// of its own, this writes the command that `-J` stands for, with the key in
/// it. The ssh in there gets past the hops before it in the same way.
fn reach(hops: &[Hop], ssh: Ssh, asks: bool) -> Vec<String> {
    let Some((last, before)) = hops.split_last() else {
        return vec![];
    };
    if hops.iter().all(|hop| hop.key.is_empty()) {
        return vec!["-J".into(), destinations(hops)];
    }
    let mut inner = vec![];
    if let Some(config) = ssh.config {
        inner.extend(["-F".into(), config.to_string_lossy().into_owned()]);
    }
    // Nobody could answer it, and ssh would wait in whatever terminal the app
    // was started from.
    if !asks {
        inner.extend(["-o".into(), "BatchMode=yes".into()]);
    }
    inner.extend(reach(before, ssh, asks));
    inner.extend_from_slice(&last.login);
    let quote = if ssh.client.is_some_and(Client::microsoft) {
        windows_quote
    } else {
        shell_quote
    };
    // ssh fills in where it is going, also inside the commands for the hops
    // before. Those are about another host, so there the percent is doubled.
    let literal = |arg: &str| quote(&arg.replace('%', "%%"));
    let program = ssh
        .client
        .map_or("ssh".into(), |c| c.executable.to_string_lossy());
    let mut command = vec![literal(&program), "-W".into(), quote("[%h]:%p")];
    command.extend(inner.iter().map(|arg| literal(arg)));
    vec!["-o".into(), format!("ProxyCommand={}", command.join(" "))]
}

fn destinations(hops: &[Hop]) -> String {
    let names: Vec<_> = hops.iter().map(|hop| hop.dest.as_str()).collect();
    names.join(",")
}

/// For the login shell, which ssh hands a `ProxyCommand` to. Zsh for one
/// refuses to run anything when a bracket in it matches no file.
fn shell_quote(arg: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "@%_+=:,./-".contains(c);
    if !arg.is_empty() && arg.chars().all(plain) {
        return arg.into();
    }
    format!("'{}'", arg.replace('\'', r#"'"'"'"#))
}

/// For the ssh that comes with Windows. It makes a command line of the string
/// itself, and quotes meant for a shell would end up in the arguments.
fn windows_quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.into();
    }
    let mut quoted = String::from('"');
    let mut slashes = 0;
    for c in arg.chars() {
        // Backslashes only mean something in front of a quote.
        match c {
            '\\' => slashes += 1,
            '"' => {
                quoted.push_str(&"\\".repeat(slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        quoted.push(c);
    }
    quoted.push_str(&"\\".repeat(slashes));
    quoted.push('"');
    quoted
}

pub(super) fn valid_login(user: &str) -> bool {
    !user.starts_with('-')
        && user
            .chars()
            .all(|c| c.is_alphanumeric() || "_.-+".contains(c))
}

fn route(data: &Catalog, mut name: String) -> Result<Vec<Hop>, &'static str> {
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
            hops.push(Hop::new(dest, fields.key.text)?);
            name = fields.jump.text;
        } else {
            if !valid_jump(&name) || name.split_once('@').is_some_and(|(u, _)| !valid_login(u)) {
                return Err("Check the jump destination.");
            }
            hops.push(Hop::new(name, String::new())?);
            break;
        }
    }
    hops.reverse();
    Ok(hops)
}

/// Enough to review. What gets launched comes from `Shell::client_plan`.
pub(super) fn plan(data: &Catalog, id: Id) -> Result<Plan, &'static str> {
    build(data, id, Use::Terminal, Ssh::default())
}

pub(super) fn build(data: &Catalog, id: Id, purpose: Use, ssh: Ssh) -> Result<Plan, &'static str> {
    let h = data.hosts.get(&id).ok_or("Choose an existing host.")?;
    let fields = data.resolve(&h.profile);
    let user = fields.user.text;
    if !valid_address(&h.addr) || !valid_login(&user) || h.port == Some(0) {
        return Err("Check the address, port and SSH username in the host editor.");
    }
    let hops = route(data, fields.jump.text)?;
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
    if let Use::Tunnel(rule) = purpose {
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
    let route = reach(&hops, ssh, matches!(purpose, Use::Terminal));
    args.extend(route.into_iter().map(OsString::from));
    let key = fields.key.text;
    let auth = if !key.is_empty() {
        args.extend(identity(&key)?.map(OsString::from));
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
    if let Some(config) = ssh.config {
        args.splice(0..0, ["-F".into(), config.into()]);
    }
    let mut connection = data.connect(id);
    connection.user = user;
    connection.jump = destinations(&hops);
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
        hops,
        at_login: fields.snippet.filter(|_| matches!(purpose, Use::Terminal)),
        needs_password: fields.method == Some(Method::Password) && key.is_empty(),
    };
    match purpose {
        Use::Terminal => (),
        Use::Tunnel(_) => result.unattended()?,
        Use::Files => result.sftp()?,
        Use::Script => result.script()?,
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

    fn sftp(&mut self) -> Result<(), &'static str> {
        self.background()?;
        self.args.insert(0, "-s".into());
        self.args.push("sftp".into());
        Ok(())
    }

    fn script(&mut self) -> Result<(), &'static str> {
        self.background()?;
        // Script bytes go through stdin, never process arguments.
        self.args.splice(0..0, ["-o".into(), "StdinNull=no".into()]);
        self.args.extend(["sh".into(), "-s".into()]);
        Ok(())
    }

    /// The saved keys of jump hosts, for a review to show.
    pub fn jump_key(&self) -> Option<String> {
        let keyed: Vec<_> = self.hops.iter().filter(|h| !h.key.is_empty()).collect();
        match keyed[..] {
            [] => None,
            [hop] if self.hops.len() == 1 => Some(hop.key.clone()),
            _ => {
                let each = keyed.iter().map(|h| format!("{} for {}", h.key, h.dest));
                Some(each.collect::<Vec<_>>().join(", "))
            }
        }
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

/// A terminal whose network went away looks just like one that waits. This has
/// ssh ask a quiet server whether it is still there, and end if it is not.
///
/// It is slower to give up than a tunnel, because a shell cannot be restarted
/// where it was. An interval in the config is left alone. Asking ssh for it
/// runs the commands of a `Match exec`, so only do this once the user has
/// confirmed the connection.
pub(super) async fn keep_alive(client: &Path, args: &mut Vec<OsString>) {
    let unset = future::or(
        async {
            let config = crate::probe::settings(client, args).await?;
            Some(config.lines().any(|line| line == "serveraliveinterval 0"))
        },
        async {
            async_io::Timer::after(std::time::Duration::from_secs(3)).await;
            None
        },
    );
    if unset.await == Some(true) {
        args.splice(0..0, ["-o".into(), "ServerAliveInterval=30".into()]);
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

/// What a session's state is called in the window. A shell on this computer
/// never connected, so every word naming a connection would be a lie on it.
fn label(state: omassh_terminal::holder::State, local: bool) -> &'static str {
    use omassh_terminal::holder::State::*;
    match (state, local) {
        (Live, true) => "Shell",
        (Live, false) => "SSH",
        (Attaching, _) => "Attaching…",
        (Ended(Some(0)), _) => "Ended",
        (Ended(Some(255)), false) => "SSH disconnected",
        (Ended(_), true) => "Shell exited",
        (Ended(_), false) => "Session ended",
        (Lost, _) => "Session lost",
        (Unavailable, _) => "Unavailable",
        (Outdated, _) => "Other version",
    }
}

impl Shell {
    pub fn terminal(&self) -> Option<&Entity<TerminalView>> {
        self.terminals.get(&self.ws.active()?)
    }

    pub fn session_label(&self, id: Id, cx: &App) -> Option<&'static str> {
        if self.ending.contains(&id) {
            return Some("Ending…");
        }
        Some(label(self.session_state(id, cx)?, self.ws.is_local(id)))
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

    pub fn client(&self) -> Result<&Path, &'static str> {
        self.openssh().map(|c| c.executable.as_path())
    }

    fn openssh(&self) -> Result<&Client, &'static str> {
        self.ssh
            .as_ref()
            .ok_or("Checking OpenSSH…")?
            .client
            .as_ref()
            .map_err(|_| "Open SSH diagnostics and check the client installation.")
    }

    /// Signs in from the open review, at ssh's own prompt or with the saved
    /// password.
    pub fn log_in(&mut self, saved: bool, cx: &mut Context<Self>) {
        let Some((host, axis, replace)) = self.review_target(self.overlay) else {
            return;
        };
        let ready = self.launch_plan(host).and_then(|plan| {
            // Without a workspace to keep the session in there is none to open.
            if let (None, Some(message)) = (&self.resume, self.resume_warning) {
                return Err(message);
            }
            Ok((plan, self.client()?.to_owned()))
        });
        self.connect_error = ready.as_ref().err().copied();
        cx.notify();
        let Ok((mut plan, client)) = ready else {
            return;
        };
        if self.skip_snippet {
            plan.at_login = None;
        }
        let reference = plan.saved.clone().filter(|_| saved);
        if saved && reference.is_none() {
            return;
        }
        self.saving = true;
        self.connecting = !saved;
        let prepare = cx.background_spawn(async move {
            let secret = reference.map(|r| vault::read(&r)).transpose()?;
            keep_alive(&client, &mut plan.args).await;
            Ok((plan, secret))
        });
        cx.spawn(async move |this, cx| {
            let result = prepare.await;
            let _ = this.update(cx, |s, cx| {
                s.saving = false;
                s.connecting = false;
                let result =
                    result.and_then(|(plan, key)| s.connect(host, axis, replace, plan, key, cx));
                match result {
                    Ok(()) => s.dispatch(Cmd::Dismiss, cx),
                    Err(message) => {
                        s.connect_error = Some(message);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn launch_plan(&self, host: Id) -> Result<Plan, &'static str> {
        self.client_plan(host, Use::Terminal)
    }

    pub fn client_plan(&self, host: Id, purpose: Use) -> Result<Plan, &'static str> {
        let ssh = Ssh {
            client: self.openssh().ok(),
            #[cfg(not(test))]
            config: None,
            // All network tests use an isolated config with a pinned loopback key.
            #[cfg(test)]
            config: Some(self.test_config.as_ref().ok_or("Missing test config.")?),
        };
        build(&self.ws.catalog, host, purpose, ssh)
    }

    fn connect(
        &mut self,
        host: Id,
        axis: Option<Axis>,
        replace: Option<Id>,
        mut plan: Plan,
        secret: Option<Secret>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if let Some(id) = replace
            && !self.can_reconnect(id, cx)
        {
            return Err("Session changed. Review it again.");
        }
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
                helper: crate::program()?,
                login: format!("{}@{address}", plan.connection.user),
                value,
            })
        } else {
            None
        };
        let snippet = plan
            .at_login
            .and_then(|id| self.ws.catalog.snippets.get(&id))
            .cloned();
        if !self.demo() {
            let executable = crate::program()?;
            let program = self.client()?.to_owned();
            let theme = self.prefs.terminal_theme();
            let id = self.register(
                Some(host),
                plan.connection,
                axis,
                replace,
                |endpoint, profile| {
                    endpoint
                        .launch(profile, &executable, &program, &plan.args, password, theme)
                        .is_ok()
                },
            )?;
            self.record_launch(host, &self.ws.sessions[&id].connection.clone(), false);
            self.attach_session(id, true, cx);
            self.run_at_login(id, snippet, cx);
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
        self.run_at_login(id, snippet, cx);
        Ok(())
    }

    fn run_at_login(&mut self, id: Id, snippet: Option<Snippet>, cx: &mut Context<Self>) {
        if let (Some(view), Some(s)) = (self.terminals.get(&id), snippet) {
            view.update(cx, |t, cx| t.run_at_login(s.name, &s.script, cx));
        }
    }

    /// The script runs as soon as the login is through, so it is part of what
    /// gets reviewed.
    fn login_snippet(&self, id: Id, cx: &mut Context<Self>) -> Option<Div> {
        let c = self.prefs.colors();
        let snippet = self.ws.catalog.snippets.get(&id)?;
        let skip = self.skip_snippet;
        let action = if skip { "Run it" } else { "Skip once" };
        Some(
            col()
                .gap(px(6.))
                .child(
                    row()
                        .gap(px(10.))
                        .child(
                            div()
                                .w(px(108.))
                                .flex_none()
                                .text_color(rgb(c.muted))
                                .child("Run at login"),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .when(skip, |d| d.line_through().text_color(rgb(c.dim)))
                                .child(snippet.name.clone()),
                        )
                        .child(spacer())
                        .child(
                            self.button("skip-snippet", action, Cmd::SkipSnippet, cx)
                                .h(px(26.))
                                .px(px(7.))
                                .gap(px(6.))
                                .flex_none()
                                .text_color(rgb(c.blue))
                                .child(action)
                                .child(key("S", c)),
                        ),
                )
                .when(!skip, |d| {
                    d.child(
                        sideways(div().id("login-script"))
                            .max_h(px(84.))
                            .overflow_y_scroll()
                            .px(px(9.))
                            .py(px(7.))
                            .rounded(px(6.))
                            .bg(rgb(c.base))
                            .font_family(omassh_terminal::mono())
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .child(script_text(&snippet.script)),
                    )
                }),
        )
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
                .child(sideways(div().min_w_0().id(name)).child(value))
        };
        let mut body = col().px(px(20.)).py(px(14.)).gap(px(10.));
        let valid = details.is_ok() && client.is_ok();
        let snippet = details.as_ref().ok().and_then(|plan| plan.at_login);
        if let Ok(plan) = details {
            let jump_key = plan.jump_key();
            let others = plan.hops.iter().any(|hop| hop.key.is_empty());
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
                body = body.child(field("Jump via", h.jump));
            }
            let note = if jump_key.is_none() {
                "OpenSSH config and your agent supply jump host identities."
            } else {
                "OpenSSH config and your agent supply the other jump host identities."
            };
            if let Some(key) = jump_key {
                body = body.child(field("Jump key", key));
            }
            if others {
                body = body.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(c.muted))
                        .child(note),
                );
            }
        }
        // Near the top, so a long review cannot push it out of sight.
        body = body.children(snippet.and_then(|id| self.login_snippet(id, cx)));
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
            "A new login replaces this pane’s old output. Check the current host settings above. Commands you typed before won’t run again."
        } else if snippet.is_some() && !self.skip_snippet {
            "Verify new host fingerprints. The snippet runs at the first prompt. External opens a separate terminal, where it does not run."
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
    use super::{Ssh, Use, build, label, plan, shell_quote, windows_quote};
    use crate::{
        catalog::{Catalog, Profile, Snippet},
        mock,
        openssh::{Client, Source},
    };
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
        let p = build(&db, 0, Use::Tunnel(&rule), Ssh::default()).unwrap();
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

    // A running tunnel is marked as changed when these differ from what it was
    // started with, and an update must not do that to every one of them.
    #[test]
    fn an_update_leaves_the_arguments_of_running_tunnels_as_they_were() {
        use omassh_core::tunnel::{Forward, Tunnel};
        let mut db = mock::sample();
        let rule = Tunnel {
            host: 0,
            kind: Forward::Local,
            listen: "127.0.0.1".into(),
            listen_port: 8080,
            dest: "app".into(),
            dest_port: 80,
        };
        db.hosts.get_mut(&0).unwrap().profile.jump = "ops@edge.example:2222".into();
        let plan = build(&db, 0, Use::Tunnel(&rule), Ssh::default());
        let args = plan.unwrap().args;
        let expected = "-o BatchMode=yes -o ControlPath=none -o ControlMaster=no \
            -o ForwardAgent=no -o PermitLocalCommand=no -o RemoteCommand=none \
            -o ConnectTimeout=15 -T -N -v -L 127.0.0.1:8080:app:80 \
            -o ClearAllForwardings=no -o ExitOnForwardFailure=yes \
            -o ForkAfterAuthentication=no -o ServerAliveInterval=15 \
            -o ServerAliveCountMax=3 -o GatewayPorts=no -o ForwardX11=no \
            -o StrictHostKeyChecking=yes -o UpdateHostKeys=no -o AddKeysToAgent=no \
            -l deploy -J ops@edge.example:2222 -o IdentitiesOnly=yes \
            -i ~/.ssh/prod_ed25519 -- 10.0.1.11";
        assert_eq!(args, expected.split_whitespace().collect::<Vec<_>>());
    }

    fn proxy(plan: &super::Plan) -> Option<&str> {
        let mut args = plan.args.iter().filter_map(|arg| arg.to_str());
        args.find(|arg| arg.starts_with("ProxyCommand="))
    }

    #[test]
    fn a_jump_host_logs_in_with_its_own_username_port_and_saved_key() {
        let mut db = mock::sample();
        let edge = db.hosts.get_mut(&3).unwrap();
        edge.port = Some(2222);
        edge.profile.key = "~/keys/edge".into();
        let keyed = plan(&db, 0).unwrap();
        assert_eq!(
            proxy(&keyed),
            Some(
                "ProxyCommand=ssh -W '[%h]:%p' -o IdentitiesOnly=yes \
                 -i '~/keys/edge' -l ops -p 2222 -- 10.1.3.17"
            )
        );
        assert_eq!(keyed.jump_key().as_deref(), Some("~/keys/edge"));
        assert_eq!(option(&keyed.args, "-J"), None);
        assert_eq!(option(&keyed.args, "-l"), Some("deploy"));
        assert_eq!(option(&keyed.args, "-i"), Some("~/.ssh/prod_ed25519"));
        assert_eq!(option(&keyed.args, "--"), Some("10.0.1.11"));

        // OpenSSH starts the same command by itself where there is no key.
        db.hosts.get_mut(&3).unwrap().profile = Profile {
            user: "ops".into(),
            ..Default::default()
        };
        let plain = plan(&db, 0).unwrap();
        assert_eq!(option(&plain.args, "-J"), Some("ops@10.1.3.17:2222"));
        assert!(proxy(&plain).is_none() && plain.jump_key().is_none());
        assert_eq!(plain.connection.jump, keyed.connection.jump);
    }

    #[test]
    fn each_hop_is_asked_for_the_next_one_and_only_a_terminal_lets_it_ask_back() {
        let mut db = mock::sample();
        let edge = db.hosts.get_mut(&3).unwrap();
        edge.profile.key = "/k/inner".into();
        edge.profile.jump = "studio".into();
        let studio = db.hosts.get_mut(&8).unwrap();
        studio.profile = Profile {
            user: "ann".into(),
            key: "/k/it's 100%".into(),
            ..Default::default()
        };
        let chain = |purpose| build(&db, 0, purpose, Ssh::default()).unwrap();
        // The innermost ssh is the third to read its part. By then each layer
        // of quotes is gone, and each doubled percent is a single one.
        let expected = r#"ProxyCommand=ssh -W '[%h]:%p' -o 'ProxyCommand=ssh -W '"'"'[%%h]:%%p'"'"' -o IdentitiesOnly=yes -i '"'"'/k/it'"'"'"'"'"'"'"'"'s 100%%%%'"'"' -l ann -- 192.0.2.56' -o IdentitiesOnly=yes -i /k/inner -l ops -- 10.1.3.17"#;
        let terminal = chain(Use::Terminal);
        assert_eq!(proxy(&terminal), Some(expected));
        assert_eq!(terminal.connection.jump, "ann@192.0.2.56,ops@10.1.3.17");
        assert_eq!(
            terminal.jump_key().unwrap(),
            "/k/it's 100% for ann@192.0.2.56, /k/inner for ops@10.1.3.17"
        );
        for unattended in [Use::Files, Use::Script] {
            let plan = chain(unattended);
            let command = proxy(&plan).unwrap();
            assert_eq!(command.matches("-o BatchMode=yes").count(), 2);
            assert_eq!(command.replace("-o BatchMode=yes ", ""), expected);
        }
    }

    #[test]
    fn each_client_gets_the_quotes_that_it_takes_off_again() {
        let reach = |version: &str, executable: &str| {
            let client = Client {
                executable: executable.into(),
                version: version.into(),
                source: Source::Path,
            };
            let ssh = Ssh {
                client: Some(&client),
                config: None,
            };
            let plan = build(&mock::sample(), 0, Use::Terminal, ssh).unwrap();
            proxy(&plan)
                .unwrap()
                .split(" -o ")
                .next()
                .unwrap()
                .to_owned()
        };
        // A Windows machine can have both, so the system does not tell.
        assert_eq!(
            reach(
                "OpenSSH_for_Windows_9.5p2",
                r"C:\Windows\System32\OpenSSH\ssh.exe"
            ),
            r"ProxyCommand=C:\Windows\System32\OpenSSH\ssh.exe -W [%h]:%p"
        );
        assert_eq!(
            reach("OpenSSH_10.6p2", r"C:\Program Files\Git\usr\bin\ssh.exe"),
            r"ProxyCommand='C:\Program Files\Git\usr\bin\ssh.exe' -W '[%h]:%p'"
        );
        for (arg, quoted) in [
            (r"C:\Program Files\ssh.exe", r#""C:\Program Files\ssh.exe""#),
            (r"C:\some dir\", r#""C:\some dir\\""#),
            (r#"say "hi""#, r#""say \"hi\"""#),
            (r#"a \"b"#, r#""a \\\"b""#),
            ("", r#""""#),
        ] {
            assert_eq!(windows_quote(arg), quoted);
        }
        for (arg, quoted) in [
            ("/usr/bin/ssh", "/usr/bin/ssh"),
            ("$(date)", "'$(date)'"),
            ("it's", r#"'it'"'"'s'"#),
            ("", "''"),
        ] {
            assert_eq!(shell_quote(arg), quoted);
        }
    }

    #[test]
    #[ignore = "requires OpenSSH and private loopback sockets"]
    fn loopback_hops_each_sign_in_with_their_own_saved_key() {
        use crate::{catalog::Host, openssh, probe};
        use omassh_loopback::{Login, Server, scratch};
        use std::{
            fs,
            io::Write,
            process::{Command, Stdio},
        };
        // Only right with every quote in place.
        const KEY: &str = "it's my key";
        let dir = scratch();
        let start = |name: &str| {
            let home = dir.path().join(name);
            fs::create_dir(&home).unwrap();
            let server = Server::start(&home, Login::Key);
            fs::rename(home.join("test-key"), home.join(KEY)).unwrap();
            (home, server)
        };
        let servers = ["outer", "inner", "target"].map(start);
        let [outer, inner, target] = &servers;
        outer.1.lead_to(&inner.1);
        inner.1.lead_to(&target.1);
        let known = |home: &std::path::Path| fs::read_to_string(home.join("known_hosts")).unwrap();
        let known = servers.each_ref().map(|(home, _)| known(home)).concat();
        fs::write(outer.0.join("known_hosts"), known).unwrap();

        let mut db = Catalog::default();
        for (name, user, (home, server), jump) in [
            ("outer", "tester", outer, ""),
            ("inner", "worker", inner, "outer"),
            ("target", "slow", target, "inner"),
        ] {
            let id = db.allocate();
            let host = Host {
                name: name.into(),
                addr: "127.0.0.1".into(),
                port: Some(server.port),
                profile: Profile {
                    user: user.into(),
                    key: home.join(KEY).to_str().unwrap().into(),
                    jump: jump.into(),
                    ..Default::default()
                },
                ..Default::default()
            };
            db.put_host(id, host);
        }
        let client = openssh::isolated_report().client.unwrap();
        let config = outer.0.join("ssh_config");
        let ssh = Ssh {
            client: Some(&client),
            config: Some(&config),
        };
        let login = |db: &Catalog, id| {
            let mut child = Command::new(&client.executable)
                .args(build(db, id, Use::Script, ssh).unwrap().args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            // The client may be gone already if it could not log in.
            let mut stdin = child.stdin.take().unwrap();
            let _ = stdin.write_all(b"echo \"$USER at $HOME\"\n");
            drop(stdin);
            let done = child.wait_with_output().unwrap();
            let text = |bytes| String::from_utf8_lossy(bytes).trim_end().to_owned();
            (done.status.code(), text(&done.stdout), text(&done.stderr))
        };
        let (code, output, error) = login(&db, 2);
        assert!(
            code == Some(0) && output.starts_with("slow at ") && output.ends_with("target"),
            "{code:?} {output} {error}"
        );
        let check = |id| {
            let plan = build(&db, id, Use::Terminal, ssh).unwrap();
            futures_lite::future::block_on(probe::check(&client.executable, &plan.args, &plan.hops))
        };
        assert_eq!(check(1), probe::Status::ViaJump);
        assert_eq!(check(2), probe::Status::Unknown("Route unavailable"));

        // Nobody else's key will do, and nothing else is tried.
        let wrong = db.hosts[&2].profile.key.clone();
        db.hosts.get_mut(&0).unwrap().profile.key = wrong;
        let (code, output, _) = login(&db, 2);
        assert_eq!((code, output.as_str()), (Some(255), ""));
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
    fn a_terminal_asks_a_quiet_server_unless_the_config_says_how_often() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        for (text, asks) in [
            ("", true),
            ("Host other\n  ServerAliveInterval 90\n", true),
            ("Host 192.0.2.*\n  ServerAliveInterval 90\n", false),
            // ssh explains this one better, in the terminal.
            ("Nonsense yes\n", false),
        ] {
            std::fs::write(&config, text).unwrap();
            let original = ["-F".into(), config.clone().into(), "192.0.2.1".into()];
            let mut args: Vec<OsString> = original.to_vec();
            let client = std::path::Path::new(omassh_loopback::CLIENT);
            futures_lite::future::block_on(super::keep_alive(client, &mut args));
            let added = args.split_off(0);
            let (added, rest) = added.split_at(added.len() - original.len());
            assert_eq!(rest, original);
            let expected: &[&str] = &["-o", "ServerAliveInterval=30"];
            assert_eq!(added, if asks { expected } else { &[] }, "{text}");
        }
    }

    #[test]
    fn a_login_snippet_is_for_a_terminal_and_never_in_the_arguments() {
        let mut db = crate::mock::sample();
        let plain = plan(&db, 0).unwrap();
        assert_eq!(plain.at_login, None);
        let id = db.allocate();
        db.snippets.insert(
            id,
            Snippet {
                name: "Work".into(),
                script: "cd /srv/api".into(),
            },
        );
        let group = db.hosts[&0].profile.group.unwrap();
        db.groups.get_mut(&group).unwrap().profile.at_login = Some(id);
        let terminal = plan(&db, 0).unwrap();
        assert_eq!(terminal.at_login, Some(id));
        assert_eq!(terminal.args, plain.args);
        for purpose in [Use::Files, Use::Script] {
            let other = build(&db, 0, purpose, Ssh::default()).unwrap();
            assert_eq!(other.at_login, None);
        }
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

    #[test]
    fn nothing_a_local_shell_is_called_mentions_a_connection() {
        use omassh_terminal::holder::State::*;
        let states = [
            Attaching,
            Live,
            Ended(Some(0)),
            Ended(Some(1)),
            Ended(Some(255)),
            Lost,
            Unavailable,
            Outdated,
        ];
        for state in states {
            let shown = label(state, true);
            assert!(
                !shown.contains("SSH") && !shown.contains("connect"),
                "a local shell in {state:?} is called {shown:?}"
            );
        }
        // The same states keep naming the connection for a session that has one.
        assert_eq!(label(Live, false), "SSH");
        assert_eq!(label(Ended(Some(255)), false), "SSH disconnected");
    }
}
