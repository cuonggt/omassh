//! A shell on this computer, in a tab of its own. Nothing here connects, so a
//! local shell does not pass through `connect.rs`: there is no host to
//! review, no profile to resolve and no argv built for ssh. The holder owns
//! the PTY exactly as it does for a session, so the shell outlives the window.
use super::*;
use std::{ffi::OsString, path::Path};

/// What this computer gives the person, as their own terminal would start it.
/// Only an absolute program is run, because the holder takes nothing else and
/// a relative name would be looked up in whatever folder Omassh was started
/// from.
#[cfg(unix)]
pub fn shell() -> Result<(PathBuf, Vec<OsString>), &'static str> {
    pick(std::env::var_os("SHELL").map(PathBuf::from))
}

/// Started from the Dock or an application menu, Omassh has the short PATH
/// the desktop gives it. A login shell reads the files that put the person's
/// own tools on it, so the commands they know are here too. Only the shells
/// that take the flag get it: dash, which is `/bin/sh` on many systems, exits
/// on an option it does not know.
#[cfg(unix)]
fn login(program: &Path) -> bool {
    matches!(
        program.file_name().and_then(|n| n.to_str()),
        Some("zsh" | "bash" | "fish" | "ksh" | "csh" | "tcsh")
    )
}

#[cfg(unix)]
fn pick(chosen: Option<PathBuf>) -> Result<(PathBuf, Vec<OsString>), &'static str> {
    let program = chosen
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from("/bin/sh"));
    if !program.is_file() {
        return Err("No shell to start. Set SHELL to the shell you use and try again.");
    }
    let args = if login(&program) {
        vec![OsString::from("-l")]
    } else {
        vec![]
    };
    Ok((program, args))
}

/// COMSPEC is what Windows itself says its command interpreter is, and the
/// console a holder opens is the one it expects.
#[cfg(windows)]
pub fn shell() -> Result<(PathBuf, Vec<OsString>), &'static str> {
    let program = std::env::var_os("COMSPEC")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
    if !program.is_file() {
        return Err("No shell to start. Set COMSPEC to the shell you use and try again.");
    }
    Ok((program, vec![]))
}

/// The pane shows the shell's own name, so two of them are still one glance
/// apart from a session on a host.
fn connection(program: &Path) -> catalog::Connection {
    catalog::Connection {
        name: "Local".into(),
        addr: program
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        user: String::new(),
        jump: String::new(),
    }
}

impl Shell {
    pub fn open_local(
        &mut self,
        axis: Option<Axis>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let (program, args) = shell()?;
        let connection = connection(&program);
        if self.demo() {
            self.ws.open_local(connection, axis);
            return Ok(());
        }
        let executable = crate::program()?;
        let theme = self.prefs.terminal_theme();
        let id = self.register(None, connection, axis, None, |endpoint, profile| {
            endpoint
                .launch(profile, &executable, &program, &args, None, theme)
                .is_ok()
        })?;
        self.attach_session(id, true, cx);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Imported one by one: this module's own glob brings in the window
    // toolkit, whose `test` attribute would shadow the one wanted here.
    use super::connection;
    #[cfg(unix)]
    use super::{login, pick};
    use std::path::Path;
    #[cfg(unix)]
    use std::path::PathBuf;

    #[cfg(unix)]
    #[test]
    fn a_login_shell_is_asked_for_only_where_the_shell_takes_the_flag() {
        for name in ["zsh", "bash", "fish", "ksh", "csh", "tcsh"] {
            assert!(login(&Path::new("/bin").join(name)), "{name}");
        }
        // dash answers an option it does not know by exiting, which would look
        // to the person like a shell that will not start at all.
        for name in ["sh", "dash", "busybox"] {
            assert!(!login(&Path::new("/bin").join(name)), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_that_is_not_an_absolute_path_is_never_run() {
        let (program, args) = pick(Some(PathBuf::from("zsh"))).unwrap();
        assert_eq!(program, Path::new("/bin/sh"));
        assert!(args.is_empty());
        assert_eq!(pick(None).unwrap().0, Path::new("/bin/sh"));
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_shell_says_what_to_do_about_it() {
        assert_eq!(
            pick(Some(PathBuf::from("/nonexistent/shell"))),
            Err("No shell to start. Set SHELL to the shell you use and try again.")
        );
    }

    #[test]
    fn the_pane_is_named_for_the_shell_it_runs() {
        let path = if cfg!(windows) {
            r"C:\Windows\System32\cmd.exe"
        } else {
            "/bin/zsh"
        };
        let c = connection(Path::new(path));
        assert_eq!(c.name, "Local");
        assert_eq!(c.addr, if cfg!(windows) { "cmd" } else { "zsh" });
        assert!(c.user.is_empty() && c.jump.is_empty());
    }

    /// The one thing the rest cannot answer: that the program and arguments
    /// chosen here really give a shell that stays up. A shell handed a flag it
    /// does not take prints its complaint and exits at once, so a pane still
    /// live a moment later is what is worth proving. It starts this machine's
    /// own shell, login flag and all.
    #[gpui::test]
    #[ignore = "requires a local PTY and starts this machine's own shell"]
    fn the_chosen_shell_starts_and_stays_up(cx: &mut gpui::TestAppContext) {
        use gpui::{prelude::*, *};
        use omassh_terminal::{TerminalView, holder::State};
        struct Pane(Entity<TerminalView>);
        impl Render for Pane {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(self.0.clone())
            }
        }
        let (program, args) = super::shell().expect("a shell on this computer");
        let theme = crate::theme::Settings::default().terminal_theme();
        cx.executor().allow_parking();
        let (pane, cx) = cx.add_window_view(|_, cx| {
            Pane(
                TerminalView::open(&program, &args, None, theme, 14, cx).expect("the shell starts"),
            )
        });
        let look = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            pane.read_with(cx, |pane, cx| {
                let view = pane.0.read(cx);
                (view.state, view.visible_text())
            })
        };
        // A prompt is the usual first sign of life, but a shell that is simply
        // waiting is just as good: only an exit is a failure.
        for _ in 0..40 {
            let (state, text) = look(cx);
            assert_eq!(state, State::Live, "the shell exited, showing {text:?}");
            if !text.trim().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let (state, text) = look(cx);
        assert_eq!(state, State::Live, "the shell exited, showing {text:?}");
    }
}
