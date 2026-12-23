//! Paths, never private key bodies, belong in editor drafts. ssh-keygen owns
//! its passphrase prompt in a temporary local terminal with no holder.
use super::*;
use crate::theme::*;
use omassh_terminal::{Exit, TerminalView};
use std::{fs, io::Read, path::Path};

const PICKER: &str = if cfg!(target_os = "linux") {
    "No file picker found. Install xdg-desktop-portal or type the path."
} else {
    "Could not open the file picker. Check the folder or enter the key path."
};
const INVALID: &str = "Choose a private key file. Public keys and certificates cannot sign in.";
const EXISTS: &str = "That key or its .pub file already exists. Choose a new name.";
const FILE: &str = "Could not create the key pair. Choose a writable local folder.";
const NAME: &str = "Choose a plain file name without control characters or a .pub suffix.";

pub(super) fn directory() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    if let Some(root) = std::env::var_os("OMASSH_APP_HOME") {
        Some(PathBuf::from(root).join(".ssh"))
    } else if cfg!(feature = "capture") && std::env::var_os("OMASSH_CAPTURE").is_some() {
        None
    } else {
        dirs::home_dir().map(|home| home.join(".ssh"))
    }
}

fn path_text(path: &Path) -> Option<&str> {
    let text = path.to_str()?;
    (path.is_absolute()
        && text.trim() == text
        && !text.contains(char::is_control)
        && !text.ends_with(".pub")
        && !text.contains("PRIVATE KEY-----"))
    .then_some(text)
}

fn private_key(path: &Path) -> bool {
    if path_text(path).is_none() || !path.is_file() {
        return false;
    }
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut line = zeroize::Zeroizing::new(Vec::new());
    // Read only the bounded header, without buffering key material.
    let mut byte = [0];
    while line.len() < 64 {
        match file.read(&mut byte) {
            Ok(0) => break,
            Ok(_) if matches!(byte[0], b'\n' | b'\r') => break,
            Ok(_) => line.push(byte[0]),
            Err(_) => return false,
        }
    }
    matches!(
        line.as_slice(),
        b"-----BEGIN OPENSSH PRIVATE KEY-----"
            | b"-----BEGIN RSA PRIVATE KEY-----"
            | b"-----BEGIN EC PRIVATE KEY-----"
            | b"-----BEGIN DSA PRIVATE KEY-----"
            | b"-----BEGIN PRIVATE KEY-----"
            | b"-----BEGIN ENCRYPTED PRIVATE KEY-----"
    )
}

fn discover(dir: &Path) -> Vec<String> {
    let Ok(files) = fs::read_dir(dir) else {
        return vec![];
    };
    files
        .flatten()
        .filter(|f| f.file_type().is_ok_and(|t| t.is_file()))
        .map(|f| f.path())
        .filter(|path| private_key(path))
        .filter_map(|path| path.into_os_string().into_string().ok())
        .collect()
}

pub(super) struct Pending {
    dir: tempfile::TempDir,
    path: PathBuf,
}

impl Pending {
    fn new(path: PathBuf) -> Result<Self, &'static str> {
        let text = path_text(&path).ok_or(NAME)?;
        for file in [&path, &PathBuf::from(format!("{text}.pub"))] {
            match file.symlink_metadata() {
                Ok(_) => return Err(EXISTS),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(_) => return Err(FILE),
            }
        }
        let mut builder = tempfile::Builder::new();
        builder.prefix(".omassh-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let dir = builder
            .tempdir_in(path.parent().ok_or(FILE)?)
            .map_err(|_| FILE)?;
        Ok(Self { dir, path })
    }

    fn publish(self) -> Result<(String, String), &'static str> {
        let path = self.path.to_str().ok_or(NAME)?.to_owned();
        let private = self.dir.path().join("key");
        let public = self.dir.path().join("key.pub");
        if !private_key(&private)
            || !public.is_file()
            || public.metadata().map_err(|_| FILE)?.len() > 4096
        {
            return Err(FILE);
        }
        let value = fs::read_to_string(&public).map_err(|_| FILE)?;
        if !value.starts_with("ssh-ed25519 ") || value.lines().count() != 1 {
            return Err(FILE);
        }
        // Each link is no-clobber even if a file appeared while the user
        // was entering their passphrase. Preserve ssh-keygen's permissions.
        let destination = format!("{path}.pub");
        let failure = |e: std::io::Error| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                EXISTS
            } else {
                FILE
            }
        };
        fs::hard_link(public, &destination).map_err(failure)?;
        if let Err(error) = fs::hard_link(private, &self.path) {
            let _ = fs::remove_file(destination);
            return Err(failure(error));
        }
        Ok((path, value.trim_end().to_owned()))
    }
}

pub enum Generator {
    Running {
        view: Entity<TerminalView>,
        pending: Pending,
    },
    Ready {
        public: String,
        copied: bool,
    },
}

impl Generator {
    pub fn terminal(&self) -> Option<&Entity<TerminalView>> {
        match self {
            Self::Running { view, .. } => Some(view),
            _ => None,
        }
    }
    pub fn done(&self) -> bool {
        self.terminal().is_none()
    }
}

impl Shell {
    pub fn scan_keys(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = directory() else { return };
        let scan = cx.background_spawn(async move { discover(&dir) });
        self.key_task = Some(cx.spawn(async move |this, cx| {
            let keys = scan.await;
            let _ = this.update(cx, |s, cx| {
                let Some(e) = &mut s.editor else { return };
                if e.focus != Field::Key {
                    return;
                }
                let Some(index) = e.picker else { return };
                let previous = e
                    .choices(&s.ws.catalog)
                    .get(index)
                    .filter(|k| !k.is_empty())
                    .cloned();
                e.local_keys = keys;
                let index = e
                    .choices(&s.ws.catalog)
                    .iter()
                    .position(|k| Some(k) == previous.as_ref())
                    .unwrap_or(0);
                e.picker = Some(index);
                s.picker.scroll_to_item(index);
                cx.notify();
            });
        }));
    }

    pub fn choose_key(&mut self, generate: bool, cx: &mut Context<Self>) {
        let Some(e) = &mut self.editor else { return };
        if !e.fields().any(|f| f == Field::Key) || e.deleting {
            return;
        }
        e.focus_on(Field::Key);
        e.save_error = None;
        let name: String = e
            .value(Field::Name)
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || "-_".contains(ch) {
                    ch
                } else {
                    '-'
                }
            })
            .take(64)
            .collect();
        let name = if name.is_empty() { "id_ed25519" } else { &name };
        let typed = Path::new(e.value(Field::Key));
        let suggestion = typed
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(name)
            .to_owned();
        let dir = typed
            .parent()
            .filter(|p| p.is_absolute())
            .map(Path::to_owned)
            .or_else(directory);
        self.key_task = Some(cx.spawn(async move |this, cx| {
            let choice = if generate {
                let Some(dir) = dir else {
                    let _ = this.update(cx, |s, cx| {
                        s.key_error("Enter an absolute path for the new key.", cx)
                    });
                    return;
                };
                if Some(&dir) == directory().as_ref() && !dir.exists() {
                    let mut builder = fs::DirBuilder::new();
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::DirBuilderExt;
                        builder.mode(0o700);
                    }
                    if builder.recursive(true).create(&dir).is_err() {
                        let _ = this.update(cx, |s, cx| s.key_error(FILE, cx));
                        return;
                    }
                }
                cx.update(|cx| cx.prompt_for_new_path(&dir, Some(&suggestion)))
                    .await
                    .ok()
                    .and_then(Result::ok)
            } else {
                cx.update(|cx| {
                    cx.prompt_for_paths(PathPromptOptions {
                        files: true,
                        directories: false,
                        multiple: false,
                        prompt: Some("Choose private key".into()),
                    })
                })
                .await
                .ok()
                .and_then(Result::ok)
                .map(|files| files.and_then(|mut paths| paths.pop()))
            };
            let result = match choice {
                Some(Some(path)) if !generate => {
                    cx.background_spawn(async move {
                        if private_key(&path) {
                            Ok(path)
                        } else {
                            Err(INVALID)
                        }
                    })
                    .await
                }
                Some(Some(path)) => Ok(path),
                Some(None) => return,
                None => Err(PICKER),
            };
            let _ = this.update(cx, |s, cx| {
                if !s.editor.as_ref().is_some_and(|e| e.focus == Field::Key) {
                    return;
                }
                match result {
                    Err(reason) => s.key_error(reason, cx),
                    Ok(path) if generate => {
                        if let Err(reason) = s.generate_key(path, cx) {
                            s.key_error(reason, cx)
                        }
                    }
                    Ok(path) => s.set_key(path.to_string_lossy().into_owned(), cx),
                }
            });
        }));
        cx.notify();
    }

    fn key_error(&mut self, reason: &'static str, cx: &mut Context<Self>) {
        if let Some(e) = &mut self.editor {
            e.save_error = Some(reason)
        }
        cx.notify();
    }

    fn set_key(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(e) = &mut self.editor {
            e.save_error = None;
            e.values.insert(Field::Key, path);
            e.focus_on(Field::Key);
            self.revalidate();
            self.scroll_field();
        }
        cx.notify();
    }

    pub fn generate_key(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let program = openssh::find_tool("ssh-keygen", self.client().ok())
            .ok_or("Install ssh-keygen with OpenSSH to generate a key.")?;
        let pending = Pending::new(path)?;
        let args = [
            "-q".into(),
            "-t".into(),
            "ed25519".into(),
            "-C".into(),
            "Omassh".into(),
            "-f".into(),
            pending.dir.path().join("key").into_os_string(),
        ];
        let view = TerminalView::open(
            &program,
            &args,
            None,
            self.prefs.terminal_theme(),
            self.prefs.font,
            cx,
        )
        .map_err(|_| "Could not launch ssh-keygen.")?;
        cx.subscribe(&view, |s, term, exit: &Exit, cx| {
            if s.keygen.as_ref().and_then(Generator::terminal) != Some(&term) {
                return;
            }
            let Some(Generator::Running { pending, .. }) = s.keygen.take() else {
                return;
            };
            if exit.0 != Some(0) {
                return s.key_error("Key generation stopped. The key path has not changed.", cx);
            }
            match pending.publish() {
                Ok((path, public)) => {
                    s.set_key(path, cx);
                    s.keygen = Some(Generator::Ready {
                        public,
                        copied: false,
                    });
                }
                Err(reason) => s.key_error(reason, cx),
            }
        })
        .detach();
        self.keygen = Some(Generator::Running { view, pending });
        cx.notify();
        Ok(())
    }

    pub fn keygen_action(&mut self, cmd: Cmd, cx: &mut Context<Self>) {
        if cmd == Cmd::Dismiss {
            if let Some(Generator::Running { view, pending }) = self.keygen.take() {
                view.update(cx, |t, _| t.stop());
                drop(pending);
            }
        } else if cmd == Cmd::CopyPublicKey
            && let Some(Generator::Ready { public, copied }) = &mut self.keygen
        {
            cx.write_to_clipboard(ClipboardItem::new_string(public.clone()));
            *copied = true;
        }
        cx.notify();
    }

    pub fn keygen_modal(&self, generator: &Generator, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let done = generator.done();
        let mut frame = col()
            .w(px(548.))
            .rounded(px(12.))
            .overflow_hidden()
            .shadow_lg()
            .border_1()
            .border_color(rgb(c.line))
            .bg(rgb(c.raised))
            .child(
                row()
                    .h(px(50.))
                    .px(px(18.))
                    .gap(px(9.))
                    .border_b_1()
                    .border_color(rgb(c.line))
                    .child(icon(Icon::Key).text_color(rgb(c.blue)))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if done {
                                "Key pair saved"
                            } else {
                                "Generate Ed25519 key"
                            }),
                    )
                    .child(spacer())
                    .child(key("Esc", c)),
            );
        let mut buttons = row().px(px(16.)).h(px(50.)).gap(px(10.)).child(spacer());
        match generator {
            Generator::Running { view, pending } => {
                frame=frame.child(col().p(px(18.)).gap(px(10.))
                    .child(div().id("key-dest").overflow_x_scroll().whitespace_nowrap().child(pending.path.to_string_lossy().into_owned()))
                    .child(div().text_color(rgb(c.muted)).child("Enter and confirm a passphrase in ssh-keygen. It uses a temporary file until both keys are ready."))
                    .child(div().bg(rgb(c.base)).rounded_md().p(px(10.)).h(px(150.)).child(view.clone())));
            }
            Generator::Ready { public, copied } => {
                frame=frame.child(col().p(px(18.)).gap(px(12.))
                    .child(div().text_color(rgb(c.muted)).child("Add the public key to the server’s authorized_keys. Save your changes in the editor to use the private key."))
                    .child(div().rounded_md().bg(rgb(c.base)).p(px(10.)).id("public-key").overflow_x_scroll().whitespace_nowrap().child(public.clone())));
                buttons = buttons.child(
                    self.button("copy-key", "Copy public key", Cmd::CopyPublicKey, cx)
                        .h(px(30.))
                        .px(px(10.))
                        .text_color(rgb(c.blue))
                        .child(if *copied { "Copied" } else { "Copy public key" }),
                );
            }
        }
        let action = if done { "Done" } else { "Cancel" };
        self.frame
            .round(div().absolute().inset_0())
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x06080faa))
            .capture_key_down(cx.listener(|s, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    s.dispatch(Cmd::Dismiss, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .child(
                frame.child(
                    buttons.child(
                        self.button("finish-key", action, Cmd::Dismiss, cx)
                            .px(px(12.))
                            .h(px(30.))
                            .bg(rgb(c.selected))
                            .child(action),
                    ),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{EXISTS, NAME, Pending, discover, fs};

    #[test]
    fn discover_only_private_key_headers_and_reject_existing_names() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let path = dir.join("custom.pem");
        fs::write(&path, "-----BEGIN RSA PRIVATE KEY-----\nfixture").unwrap();
        fs::write(dir.join("config"), "Host localhost").unwrap();
        fs::write(dir.join("id.pub"), "ssh-ed25519 fixture").unwrap();
        fs::write(dir.join("id-cert.pub"), "-----BEGIN PRIVATE KEY-----").unwrap();
        fs::write(dir.join("known_hosts"), "a".repeat(4096)).unwrap();
        assert_eq!(discover(dir), vec![path.to_str().unwrap()]);
        assert_eq!(Pending::new(path).err(), Some(EXISTS));
        assert_eq!(Pending::new(dir.join("id")).err(), Some(EXISTS));
        assert_eq!(Pending::new(dir.join("unused.pub")).err(), Some(NAME));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("missing", dir.join("link")).unwrap();
            assert_eq!(Pending::new(dir.join("link")).err(), Some(EXISTS));
        }
    }

    #[test]
    fn competing_writes_never_replace_either_file() {
        for file in ["deploy", "deploy.pub"] {
            let dir = tempfile::tempdir().unwrap();
            let pending = Pending::new(dir.path().join("deploy")).unwrap();
            fs::write(
                pending.dir.path().join("key"),
                "-----BEGIN OPENSSH PRIVATE KEY-----",
            )
            .unwrap();
            fs::write(pending.dir.path().join("key.pub"), "ssh-ed25519 fixture").unwrap();
            let other = dir.path().join(file);
            fs::write(&other, "keep").unwrap();
            assert_eq!(pending.publish(), Err(EXISTS));
            assert_eq!(fs::read_to_string(other).unwrap(), "keep");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }
}
