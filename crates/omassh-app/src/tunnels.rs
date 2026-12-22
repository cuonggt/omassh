//! Store the capability before launching. Only a reviewed start may launch
//! OpenSSH. Startup reads the holder's actual state and never starts a rule.
use super::*;
use crate::connect::Plan;
use TunnelState::*;
use futures_lite::{future, io::AsyncReadExt};
use omassh_core::vault;
use omassh_terminal::{
    askpass::Password,
    holder::{Endpoint, Failure, TunnelState},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    path::Path,
    time::{Duration, SystemTime},
};

#[derive(Clone, Serialize, Deserialize)]
pub struct Held {
    pub endpoint: Endpoint,
    pub host: Id,
    pub route: String,
    signature: [u8; 32],
    config: Option<SystemTime>,
    failure: Option<Failure>,
}

#[derive(Default)]
pub struct Runtime {
    states: HashMap<Id, TunnelState>,
    config: Option<SystemTime>,
    watch: Option<Task<()>>,
    pub changing: bool,
}

fn config_time() -> Option<SystemTime> {
    if cfg!(test) {
        return None;
    }
    std::fs::metadata(dirs::home_dir()?.join(".ssh/config"))
        .ok()?
        .modified()
        .ok()
}

fn signature(client: &Path, plan: &Plan) -> [u8; 32] {
    // Persist a digest instead of the argument list, key path or vault ID.
    let mut hash = Sha256::new();
    for arg in std::iter::once(client.as_os_str()).chain(plan.args.iter().map(|a| a.as_os_str())) {
        hash.update(arg.as_encoded_bytes());
        hash.update([0]);
    }
    hash.update(serde_json::to_vec(&plan.saved).expect("serializable reference"));
    hash.finalize().into()
}

const CONFIG: &str =
    "OpenSSH could not resolve the tunnel. Check the client configuration and addresses.";
const WRITE: &str = "Cannot save tunnel state. Check the profile folder and retry.";

// OpenSSH adds configured forwards to command-line forwards. Refuse an
// unexpected listener rather than starting anything outside this review.
fn check_config(config: &str, password: bool) -> Result<(), &'static str> {
    if password {
        crate::connect::direct_login(config)?;
    }
    let mut forwards = 0;
    for line in config.lines() {
        let Some((key, value)) = line.split_once(' ') else {
            continue;
        };
        match key {
            "localforward" | "remoteforward" | "dynamicforward" => forwards += 1,
            "tunnel" if !matches!(value, "false" | "no" | "none") => {
                return Err("Disable Tunnel in this host’s OpenSSH configuration.");
            }
            _ => (),
        }
    }
    match forwards {
        1 => Ok(()),
        0 => Err(CONFIG),
        _ => Err(
            "OpenSSH adds other forwards for this host. Choose an alias without extra forwarding rules.",
        ),
    }
}

async fn preflight(client: &Path, args: &[OsString], password: bool) -> Result<(), &'static str> {
    future::or(
        async {
            let mut child = openssh::probe_command(client, "-G")
                .args(args)
                .stderr(async_process::Stdio::null())
                .spawn()
                .map_err(|_| CONFIG)?;
            let mut output = Vec::new();
            child
                .stdout
                .take()
                .ok_or(CONFIG)?
                .take(65537)
                .read_to_end(&mut output)
                .await
                .map_err(|_| CONFIG)?;
            if output.len() > 65536 || !child.status().await.is_ok_and(|status| status.success()) {
                return Err(CONFIG);
            }
            check_config(std::str::from_utf8(&output).map_err(|_| CONFIG)?, password)
        },
        async {
            async_io::Timer::after(Duration::from_secs(4)).await;
            Err("OpenSSH configuration check timed out.")
        },
    )
    .await
}

struct Launch {
    client: PathBuf,
    executable: PathBuf,
    plan: Plan,
    password: Option<Password>,
    config: Option<SystemTime>,
}

impl Shell {
    pub fn held_tunnel(&self, id: Id) -> Option<&Held> {
        self.resume.as_ref()?.tunnels.get(&id)
    }

    pub fn tunnel_state(&self, id: Id) -> TunnelState {
        if self.resume.is_none() && self.resume_warning.is_some() {
            return Unavailable;
        }
        let Some(held) = self.held_tunnel(id) else {
            return Stopped;
        };
        if let Some(failure) = held.failure {
            return Failed(failure);
        }
        self.tunnels.states.get(&id).copied().unwrap_or(Starting)
    }

    pub fn tunnel_changed(&self, id: Id) -> bool {
        let Some(held) = self.held_tunnel(id) else {
            return false;
        };
        let t = &self.ws.catalog.tunnels[&id];
        let Ok(client) = self.client() else {
            return false;
        };
        held.host != t.host
            || held.config != self.tunnels.config
            || self
                .client_plan(t.host, Some(t))
                .map_or(true, |plan| signature(client, &plan) != held.signature)
    }

    pub fn watch_tunnels(&mut self, cx: &mut Context<Self>) {
        self.tunnels.watch = None;
        let Some(file) = &self.resume else { return };
        let profile = file.profile.clone();
        let active: Vec<_> = file
            .tunnels
            .iter()
            .filter(|(_, h)| h.failure.is_none())
            .map(|(&id, h)| (id, h.endpoint.clone()))
            .collect();
        if active.is_empty() {
            return;
        }
        self.tunnels.watch = Some(cx.spawn(async move |this, cx| {
            let mut active = active;
            let mut round = 0;
            while !active.is_empty() {
                let profile = profile.clone();
                let (report, config) = cx
                    .background_spawn(async move {
                        let report = active
                            .into_iter()
                            .map(|(id, endpoint)| {
                                let status = endpoint.tunnel_state(&profile);
                                (id, endpoint, status)
                            })
                            .collect::<Vec<_>>();
                        (report, config_time())
                    })
                    .await;
                let Ok(remaining) = this.update(cx, |s, cx| {
                    let mut remaining = vec![];
                    let Some(file) = s.resume.as_mut() else {
                        return remaining;
                    };
                    let mut dirty = false;
                    let mut stopped = Vec::new();
                    let mut notify = config != s.tunnels.config;
                    s.tunnels.config = config;
                    for (id, endpoint, status) in report {
                        let Some(held) = file.tunnels.get_mut(&id) else {
                            continue;
                        };
                        if held.endpoint != endpoint {
                            continue;
                        }
                        let status = if status == Unavailable
                            && round < 4
                            && !matches!(s.tunnels.states.get(&id), Some(Running))
                        {
                            Starting
                        } else {
                            status
                        };
                        notify |= s.tunnels.states.insert(id, status) != Some(status);
                        match status {
                            Failed(failure) => {
                                held.failure = Some(failure);
                                dirty = true;
                            }
                            Stopped => {
                                // A stop may have completed while the UI was closing.
                                stopped.push((id, file.tunnels.remove(&id).unwrap()));
                                dirty = true;
                            }
                            _ => remaining.push((id, endpoint)),
                        }
                    }
                    if dirty {
                        // Keep the last result available until the workspace
                        // no longer refers to it, even after a failed write.
                        let saved = s.checkpoint();
                        let file = s.resume.as_mut().unwrap();
                        for (id, held) in stopped {
                            if saved {
                                held.endpoint.forget_exited(&file.profile);
                            } else {
                                remaining.push((id, held.endpoint.clone()));
                                file.tunnels.insert(id, held);
                            }
                        }
                    }
                    if notify {
                        cx.notify()
                    }
                    remaining
                }) else {
                    return;
                };
                active = remaining;
                round += 1;
                let ms = if round < 6 { 250 } else { 1800 };
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await;
            }
        }));
    }

    pub fn change_tunnel(&mut self, id: Id, start: bool, cx: &mut Context<Self>) {
        if start && self.overlay != Some(Overlay::TunnelReview(id)) {
            return;
        }
        if !start && self.overlay != Some(Overlay::Tunnels) {
            return;
        }
        if !self.ws.catalog.tunnels.contains_key(&id) {
            return;
        }
        let Some(file) = &self.resume else {
            self.connect_error = Some(
                self.resume_warning
                    .unwrap_or("A writable desktop profile is required."),
            );
            cx.notify();
            return;
        };
        let profile = file.profile.clone();
        let previous = file.tunnels.get(&id).map(|h| h.endpoint.clone());
        let request = if start {
            if matches!(self.tunnel_state(id), Starting | Unavailable) {
                return;
            }
            let t = &self.ws.catalog.tunnels[&id];
            let plan = self.client_plan(t.host, Some(t));
            match (self.client(), plan, std::env::current_exe()) {
                (Ok(client), Ok(plan), Ok(executable)) => {
                    let addr = self.ws.catalog.hosts[&t.host].addr.trim_matches(['[', ']']);
                    let login = format!("{}@{addr}", plan.connection.user);
                    Some((client.to_owned(), plan, executable, login))
                }
                (Err(reason), _, _) | (_, Err(reason), _) => {
                    self.connect_error = Some(reason);
                    cx.notify();
                    return;
                }
                _ => {
                    self.connect_error = Some("Cannot locate Omassh.");
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        self.saving = true;
        self.tunnels.changing = true;
        self.tunnels.watch = None;
        self.connect_error = None;
        let task = cx.background_spawn(async move {
            // Resolve the replacement and any credential before touching the old route.
            let launch = if let Some((client, plan, executable, login)) = request {
                preflight(&client, &plan.args, plan.saved.is_some()).await?;
                let password = if let Some(reference) = &plan.saved {
                    Some(Password {
                        helper: executable.clone(),
                        login,
                        value: vault::read(reference)?,
                    })
                } else {
                    None
                };
                Some(Launch {
                    client,
                    executable,
                    plan,
                    password,
                    config: config_time(),
                })
            } else {
                None
            };
            if let Some(old) = &previous {
                old.end(&profile).map_err(
                    |_| "Cannot confirm the tunnel stopped. Refresh before trying again.",
                )?;
            }
            Ok(launch)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                s.saving = false;
                s.tunnels.changing = false;
                match result.and_then(|launch| s.replace_tunnel(id, launch)) {
                    Ok(()) => {
                        s.dispatch(Cmd::Show(Overlay::Tunnels), cx);
                        s.choice = s
                            .tunnel_ids()
                            .iter()
                            .position(|key| *key == id)
                            .unwrap_or(0);
                        s.picker.scroll_to_item(s.choice);
                    }
                    Err(reason) => {
                        s.connect_error = Some(reason);
                        s.watch_tunnels(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn replace_tunnel(&mut self, id: Id, request: Option<Launch>) -> Result<(), &'static str> {
        let file = self.resume.as_mut().ok_or(WRITE)?;
        let old = file.tunnels.remove(&id);
        let endpoint = Endpoint::create();
        if let Some(launch) = &request {
            let t = &self.ws.catalog.tunnels[&id];
            let c = &launch.plan.connection;
            file.tunnels.insert(
                id,
                Held {
                    endpoint: endpoint.clone(),
                    host: t.host,
                    config: launch.config,
                    failure: None,
                    route: {
                        let login = if c.user.is_empty() {
                            c.addr.clone()
                        } else {
                            format!("{}@{}", c.user, c.addr)
                        };
                        let jump = if c.jump.is_empty() {
                            String::new()
                        } else {
                            format!(" via {}", c.jump)
                        };
                        format!("{login}{jump}  ·  {}  ·  {}", t.kind.label(), t.route())
                    },
                    signature: signature(&launch.client, &launch.plan),
                },
            );
        }
        if file.save(&self.ws).is_err() {
            file.tunnels.remove(&id);
            if let Some(old) = old {
                file.tunnels.insert(id, old);
            }
            return Err(WRITE);
        }
        if let Some(old) = old {
            old.endpoint.forget(&file.profile);
        }
        self.tunnels.states.remove(&id);
        if let Some(launch) = request {
            self.tunnels.config = launch.config;
            if endpoint
                .launch_tunnel(
                    &file.profile,
                    &launch.executable,
                    &launch.client,
                    &launch.plan.args,
                    launch.password,
                )
                .is_err()
            {
                file.tunnels.get_mut(&id).unwrap().failure = Some(Failure::Launch);
                file.save(&self.ws).map_err(|_| WRITE)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Endpoint, Failure, Held, TunnelState, check_config, signature};
    use crate::{Shell, Workspace, mock, openssh, resume::WorkspaceFile};
    use omassh_core::tunnel::{Forward, Tunnel};

    #[gpui::test]
    fn reopening_preserves_failed_routes_and_detects_changes_without_launching(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let (shell, cx) = cx.add_window_view(Shell::new);
        cx.update(|_, cx| {
            shell.update(cx, |s, _| {
                s.ws = Workspace {
                    catalog: mock::sample(),
                    ..Default::default()
                };
                s.test_config = Some(dir.path().join("config"));
                s.ssh = Some(openssh::Report {
                    path: None,
                    socket_set: false,
                    helper: None,
                    agent: openssh::Agent::NoSocket,
                    client: Ok(openssh::Client {
                        executable: dir.path().join("ssh"),
                        version: "fixture".into(),
                        source: openssh::Source::Path,
                    }),
                });
                let id = s.ws.catalog.allocate();
                let rule = Tunnel {
                    host: 0,
                    kind: Forward::Local,
                    listen: "127.0.0.1".into(),
                    listen_port: 8080,
                    dest: "db.internal".into(),
                    dest_port: 80,
                };
                let plan = s.client_plan(0, Some(&rule)).unwrap();
                s.ws.catalog.tunnels.insert(id, rule);
                let mut file = WorkspaceFile::open(dir.path(), &mut s.ws).unwrap();
                let endpoint = Endpoint::create();
                file.tunnels.insert(
                    id,
                    Held {
                        endpoint: endpoint.clone(),
                        host: 0,
                        config: None,
                        route: "old route".into(),
                        failure: Some(Failure::Port),
                        signature: signature(s.client().unwrap(), &plan),
                    },
                );
                file.save(&s.ws).unwrap();
                drop(file);
                let bytes = std::fs::read_to_string(dir.path().join("workspace.json")).unwrap();
                for item in ["BatchMode", "prod_ed25519", "IdentityFile"] {
                    assert!(!bytes.contains(item))
                }
                let version = || {
                    let bytes = std::fs::read(dir.path().join("workspace.json")).unwrap();
                    serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["version"].clone()
                };
                assert_eq!(version(), 2);
                let mut file = WorkspaceFile::open(dir.path(), &mut s.ws).unwrap();
                s.ws.spaces.active = s.ws.spaces.set_name(None, "Tunnels").unwrap();
                file.save(&s.ws).unwrap();
                drop(file);
                assert_eq!(version(), 3);
                let mut file = WorkspaceFile::open(dir.path(), &mut s.ws).unwrap();
                assert_eq!(s.ws.space().name, "Tunnels");
                assert!(file.tunnels[&id].endpoint == endpoint);
                s.ws.spaces.remove(1).unwrap();
                file.save(&s.ws).unwrap();
                drop(file);
                assert_eq!(version(), 2);
                s.resume = Some(WorkspaceFile::open(dir.path(), &mut s.ws).unwrap());
                assert_eq!(s.tunnel_state(id), TunnelState::Failed(Failure::Port));
                assert!(s.held_tunnel(id).unwrap().endpoint == endpoint);
                assert!(!s.tunnel_changed(id));
                s.ws.catalog.hosts.get_mut(&3).unwrap().port = Some(2222);
                assert!(s.tunnel_changed(id));
                s.ws.catalog.hosts.get_mut(&3).unwrap().port = None;
                assert!(!s.tunnel_changed(id));
                s.ws.catalog.tunnels.get_mut(&id).unwrap().dest_port = 81;
                assert!(s.tunnel_changed(id));
                assert!(s.history.is_empty() && s.ws.sessions.is_empty());
            })
        });
        let activity = if cfg!(target_os = "macos") {
            "cmd-shift-a"
        } else {
            "ctrl-shift-a"
        };
        cx.simulate_keystrokes(activity);
        cx.simulate_keystrokes("tab enter");
        shell.read_with(cx, |s, _| {
            assert_eq!(s.overlay, Some(crate::Overlay::Tunnels));
            let id = s.tunnel_ids()[s.choice];
            assert_eq!(s.tunnel_state(id), TunnelState::Failed(Failure::Port));
            assert!(!s.tunnels.changing);
        });
        cx.simulate_keystrokes(activity);
        shell.read_with(cx, |s, _| assert!(s.overlay.is_none()));
    }

    #[test]
    fn additional_listeners_and_password_proxies_are_rejected() {
        assert!(check_config("localforward a\nremoteforward b", false).is_err());
        assert!(check_config("dynamicforward 127.0.0.1:9000\nproxyjump edge", true).is_err());
        assert!(check_config("localforward a\ntunnel false", true).is_ok());
        assert!(check_config("", false).is_err());
    }
}
