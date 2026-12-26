//! A snippet for the first prompt after a login. It is typed there, so it can
//! leave the shell in another folder or inside tmux, as the user could.
//!
//! Typed too early it would answer a question about a password. So it waits
//! for a shell that takes a command, and where that is not clear the user says
//! when. It lives in this view alone: a session that is attached again never
//! runs it a second time.
use super::*;
use crate::vt::Prompt;
use std::time::Duration;

/// How long a line has to stay as it is to count as a prompt. What a server
/// says at a login can arrive in pieces, and one of them can end like one.
const SETTLED: Duration = Duration::from_millis(600);

pub struct AtLogin {
    pub name: String,
    script: String,
    /// Keys that no Enter has followed yet. The script would end up in the
    /// middle of that line.
    unsent: bool,
    /// The user got to the prompt first. Running it after whatever they are
    /// doing there would come out of nowhere.
    pub overtaken: bool,
    pub problem: Option<&'static str>,
    settling: Option<Task<()>>,
}

/// The snippet was typed or skipped, or now needs the user.
pub struct LoginChanged;
impl EventEmitter<LoginChanged> for TerminalView {}

fn takes_commands(prompt: Prompt) -> bool {
    matches!(prompt, Prompt::Ready | Prompt::Likely)
}

impl TerminalView {
    pub fn run_at_login(&mut self, name: String, script: &str, cx: &mut Context<Self>) {
        self.at_login = Some(AtLogin {
            name,
            script: script.replace("\r\n", "\n").trim_end_matches('\n').into(),
            unsent: false,
            overtaken: false,
            problem: None,
            settling: None,
        });
        self.look_for_prompt(cx);
        cx.emit(LoginChanged);
    }

    /// What still waits to be typed.
    pub fn at_login(&self) -> Option<&AtLogin> {
        let open = matches!(self.state, State::Live | State::Attaching);
        self.at_login.as_ref().filter(|_| open)
    }

    pub fn skip_login_snippet(&mut self, cx: &mut Context<Self>) {
        self.at_login = None;
        cx.emit(LoginChanged);
    }

    /// Every change of the screen and of the state comes past here.
    pub(super) fn look_for_prompt(&mut self, cx: &mut Context<Self>) {
        if self.at_login.is_none() || self.state == State::Attaching {
            return;
        }
        if self.state != State::Live {
            return self.skip_login_snippet(cx);
        }
        let prompt = self.vt().prompt();
        let Some(login) = &mut self.at_login else {
            return;
        };
        login.settling = None;
        if login.overtaken || !takes_commands(prompt) {
            return;
        }
        if login.unsent {
            login.overtaken = true;
            return cx.emit(LoginChanged);
        }
        if prompt == Prompt::Ready {
            return self.type_login_snippet(cx);
        }
        login.settling = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLED).await;
            let _ = this.update(cx, |s, cx| s.type_login_snippet(cx));
        }));
    }

    pub(super) fn keys_before_login_snippet(&mut self, keys: &[u8], cx: &mut Context<Self>) {
        if self.at_login.is_none() {
            return;
        }
        let prompt = self.vt().prompt();
        if let Some(login) = &mut self.at_login {
            login.settling = None;
            login.problem = None;
            login.unsent = !keys.ends_with(b"\r");
            login.overtaken |= takes_commands(prompt);
            cx.emit(LoginChanged);
        }
    }

    /// Types it and presses Enter.
    pub fn type_login_snippet(&mut self, cx: &mut Context<Self>) {
        // Taken out first, or its own keys would count as the user's.
        let Some(mut login) = self.at_login.take() else {
            return;
        };
        let (prompt, bracketed) = {
            let mut vt = self.vt();
            (vt.prompt(), vt.bracketed_paste())
        };
        let typed = if prompt == Prompt::Question {
            Err("Answer the question in the terminal first.")
        } else if login.script.contains(['\n', '\t']) && !bracketed {
            Err("This shell takes one line at a time. Put the snippet on one line, without tabs.")
        } else {
            self.paste_snippet(&login.script, cx)
        };
        match typed {
            Ok(()) => self.input(b"\r", cx),
            Err(problem) if self.state == State::Live => {
                login.settling = None;
                login.problem = Some(problem);
                self.at_login = Some(login);
            }
            Err(_) => (),
        }
        cx.emit(LoginChanged);
    }
}
