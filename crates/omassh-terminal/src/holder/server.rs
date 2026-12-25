use super::*;
use crate::{pty::Pty, vt::Vt};
use std::{
    sync::{
        Arc, Mutex,
        mpsc::{self, SyncSender},
    },
    thread,
};

type Packet = (u8, Vec<u8>);
type Shared = Arc<Mutex<Session>>;

struct Subscriber {
    id: Uuid,
    out: SyncSender<Packet>,
    stream: UnixStream,
    restore_primary: bool,
    flushed: mpsc::Receiver<()>,
}

struct Session {
    pty: Option<Pty>,
    vt: Vt,
    grid: Size,
    client: Option<Subscriber>,
    stop: Option<UnixStream>,
}

impl Session {
    fn resize(&mut self, grid: Size) {
        let Size(cols, rows, w, h) = grid;
        self.vt.resize(cols, rows, w.into(), h.into());
        if let Some(pty) = &self.pty {
            pty.resize(cols, rows, w, h);
        }
        self.grid = grid;
    }

    // Never block the PTY on a window. The client can reattach to a fresh
    // screen if it falls more than a bounded queue behind.
    fn publish(&mut self, kind: u8, data: Vec<u8>) {
        if self
            .client
            .as_ref()
            .is_some_and(|c| c.out.try_send((kind, data)).is_err())
            && let Some(c) = self.client.take()
        {
            let _ = c.stream.shutdown(Shutdown::Both);
        }
    }

    fn snapshot(&mut self) -> Result<Vec<u8>> {
        let mut bytes = self.grid.bytes();
        bytes.extend(self.vt.snapshot().context("Unable to format screen")?);
        ensure!(bytes.len() <= MAX_SCREEN, "Screen too large");
        Ok(bytes)
    }

    fn output(&mut self, bytes: &[u8]) {
        self.vt.write(bytes);
        let replies = self.vt.take_replies();
        if !replies.is_empty()
            && let Some(pty) = &self.pty
        {
            pty.write(&replies);
        }
        let Some(client) = &mut self.client else {
            return;
        };
        // An attachment made inside an editor initially saw only the alternate
        // screen. Fetch the primary history when the editor gives it back.
        if client.restore_primary && !self.vt.alt_screen() {
            client.restore_primary = false;
            if let Ok(frame) = self.snapshot() {
                self.publish(SCREEN, frame);
                return;
            }
        }
        self.publish(OUTPUT, bytes.to_vec());
    }
}

pub(super) fn run(
    dir: &Path,
    endpoint: Endpoint,
    program: &Path,
    args: &[OsString],
    password: Option<Password>,
    theme: Theme,
) -> Result<()> {
    let listener = UnixListener::bind(dir.join("pty"))?;
    let (pty, mut reader) = Pty::spawn(program, args, password, 80, 24)?;
    let shared = Arc::new(Mutex::new(Session {
        pty: Some(pty),
        vt: Vt::new(80, 24, theme),
        grid: Size(80, 24, 8, 16),
        client: None,
        stop: None,
    }));
    let sessions = shared.clone();
    thread::Builder::new()
        .name("session-control".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let sessions = sessions.clone();
                let endpoint = endpoint.clone();
                thread::spawn(move || {
                    let _ = serve(stream, &endpoint, &sessions);
                });
            }
        })?;

    let mut buffer = [0u8; 65536];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => shared.lock().unwrap().output(&buffer[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    let pty = shared.lock().unwrap().pty.take().unwrap();
    let code = serde_json::to_vec(&pty.wait())?;
    // Leave only an exit code when nobody is attached. A dead holder with
    // no such record is a lost session, never a successful shell exit.
    let _ = fs::write(dir.join("exit"), &code);
    let _ = fs::remove_file(dir.join("pty"));
    let (stop, client) = {
        let mut state = shared.lock().unwrap();
        state.publish(EXIT, code.clone());
        (state.stop.take(), state.client.take())
    };
    if let Some(stop) = stop {
        farewell(stop, &code);
    }
    if let Some(client) = client {
        drop(client.out);
        let _ = client.flushed.recv_timeout(TIMEOUT);
    }
    Ok(())
}

pub(super) fn authorize(stream: &mut UnixStream, endpoint: &Endpoint) -> Result<u8> {
    secure(stream)?;
    let mut hello = [0; GREETING + 16 + 1];
    stream.read_exact(&mut hello)?;
    ensure!(
        &hello[..MAGIC.len()] == MAGIC && &hello[GREETING..GREETING + 16] == endpoint.0.as_bytes(),
        "Unauthorized attachment"
    );
    // Answer whichever protocol the window named and leave the choice to it.
    // Stopping needs nothing beyond this greeting, so even a window too new to
    // show this session can end it instead of leaving it running for good.
    stream.write_all(MAGIC)?;
    stream.write_all(&[PROTOCOL])?;
    Ok(hello[hello.len() - 1])
}

fn serve(mut stream: UnixStream, endpoint: &Endpoint, shared: &Shared) -> Result<()> {
    let action = authorize(&mut stream, endpoint)?;
    if action == STOP {
        let mut state = shared.lock().unwrap();
        ensure!(state.stop.is_none(), "Already stopping");
        state.pty.as_mut().context("Already ended")?.terminate()?;
        state.stop = Some(stream);
        return Ok(());
    }
    ensure!(action == ATTACH, "Unknown action");
    let (kind, data) = receive(&mut stream, 8)?;
    ensure!(kind == SIZE, "Expected initial size");
    let id = Uuid::new_v4();
    let (out, queue) = mpsc::sync_channel::<Packet>(128);
    let (done, flushed) = mpsc::channel();
    let initial = {
        let mut session = shared.lock().unwrap();
        ensure!(session.pty.is_some(), "Already ended");
        if session.client.is_some() {
            drop(session);
            send(&mut stream, BUSY, &[])?;
            return Ok(());
        }
        if !data.is_empty() {
            session.resize(Size::parse(&data)?);
        }
        // Output cannot be lost between producing the initial state and
        // registering the subscriber. The PTY reader takes this same lock.
        let screen = session.snapshot()?;
        session.client = Some(Subscriber {
            id,
            out,
            stream: stream.try_clone()?,
            restore_primary: session.vt.alt_screen(),
            flushed,
        });
        screen
    };
    let result = (|| -> Result<()> {
        stream.set_read_timeout(None)?;
        let mut writer = stream.try_clone()?;
        thread::Builder::new()
            .name("session-output".into())
            .spawn(move || {
                if send(&mut writer, SCREEN, &initial).is_ok() {
                    for (kind, data) in queue {
                        if send(&mut writer, kind, &data).is_err() || kind == EXIT {
                            break;
                        }
                    }
                }
                let _ = writer.shutdown(Shutdown::Both);
                let _ = done.send(());
            })?;
        loop {
            let (kind, data) = receive(&mut stream, MAX_INPUT)?;
            let mut session = shared.lock().unwrap();
            ensure!(
                session.client.as_ref().is_some_and(|c| c.id == id),
                "Detached"
            );
            match kind {
                INPUT => ensure!(
                    session.pty.as_ref().is_some_and(|p| p.write(&data)),
                    "Input backlog"
                ),
                SIZE => {
                    session.resize(Size::parse(&data)?);
                    session.publish(SIZE, data);
                }
                THEME => session.vt.set_theme(serde_json::from_slice(&data)?),
                // A newer window may ask for something this session predates.
                // Passing over it keeps the shell alive; ending the session
                // would make every later change strand whatever is running.
                _ => {}
            }
        }
    })();
    let mut session = shared.lock().unwrap();
    if session.client.as_ref().is_some_and(|c| c.id == id) {
        session.client = None;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_matching_holder_and_protocol_can_attach_or_stop() {
        let owner = Endpoint::create();
        for action in [ATTACH, STOP] {
            for (correct_magic, token) in [
                (true, owner.clone()),
                (true, Endpoint::create()),
                (false, owner.clone()),
            ] {
                let (mut client, mut server) = UnixStream::pair().unwrap();
                let mut header = MAGIC.to_vec();
                if !correct_magic {
                    header[0] = 0;
                }
                header.push(OLDEST);
                header.extend_from_slice(token.0.as_bytes());
                header.push(action);
                client.write_all(&header).unwrap();
                let auth = authorize(&mut server, &owner);
                assert_eq!(
                    auth.ok(),
                    (correct_magic && token == owner).then_some(action)
                );
            }
        }
    }

    /// Every holder since 0.24 reads ten fixed bytes and refuses anything else,
    /// and a running one cannot be taught otherwise. If this fails, sessions
    /// started by an installed Omassh would be left running with no window
    /// able to show or stop them.
    #[test]
    fn a_window_still_greets_a_session_the_way_every_omassh_since_0_24_demands() {
        assert_eq!([MAGIC, &[OLDEST][..]].concat(), b"OmasshPTY\x01");
    }

    /// Whatever protocol a window names, it is told what this session speaks,
    /// so it can report an unusable session plainly and still end it. Refusing
    /// here instead would leave the window guessing at a dropped connection.
    #[test]
    fn a_session_tells_every_window_it_trusts_which_protocol_it_speaks() {
        for floor in [OLDEST, PROTOCOL, PROTOCOL + 1] {
            let owner = Endpoint::create();
            let (mut client, mut server) = UnixStream::pair().unwrap();
            let mut header = MAGIC.to_vec();
            header.push(floor);
            header.extend_from_slice(owner.0.as_bytes());
            header.push(ATTACH);
            client.write_all(&header).unwrap();
            assert_eq!(authorize(&mut server, &owner).ok(), Some(ATTACH));
            let mut greeting = [0; GREETING];
            client.read_exact(&mut greeting).unwrap();
            assert_eq!(&greeting[..MAGIC.len()], MAGIC);
            assert_eq!(greeting[MAGIC.len()], PROTOCOL);
        }
    }

    #[test]
    fn a_reconnect_never_removes_a_live_socket_and_clears_a_dead_one_on_windows() {
        let (endpoint, profile) = (Endpoint::create(), Path::new("a profile"));
        let dir = endpoint.dir(profile);
        create_private(&dir).unwrap();
        let live = UnixListener::bind(dir.join("pty")).unwrap();
        endpoint.forget_exited(profile);
        assert!(dir.exists());
        drop(live);
        endpoint.forget_exited(profile);
        assert_eq!(dir.exists(), !cfg!(windows));
        endpoint.forget(profile);
        assert!(!dir.exists());
    }

    #[test]
    fn bad_packets_and_oversized_grids_are_refused_before_allocation() {
        assert!(receive(&mut &[INPUT, 255, 255, 255, 255][..], MAX_INPUT).is_err());
        for grid in [
            Size(0, 24, 9, 14),
            Size(80, 0, 9, 14),
            Size(4096, 2048, 9, 14),
        ] {
            assert!(Size::parse(&grid.bytes()).is_err());
        }
    }
}
