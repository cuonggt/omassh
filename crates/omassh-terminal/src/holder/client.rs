use super::*;
use crate::vt::Vt;
use std::{
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::Instant,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Attaching,
    Live,
    Ended(Option<u32>),
    Lost,
    Unavailable,
    /// Started by an Omassh whose sessions this one cannot show. It is still
    /// running, and can still be ended.
    Outdated,
}

type Packet = (u8, Vec<u8>);
pub(crate) struct Link {
    out: SyncSender<Packet>,
    // Closing the view must wake the socket reader even if the terminal
    // hasn't printed anything in hours.
    stream: Arc<Mutex<Option<UnixStream>>>,
}
pub(crate) struct Reader {
    endpoint: Endpoint,
    profile: PathBuf,
    queue: Receiver<Packet>,
    stream: Arc<Mutex<Option<UnixStream>>>,
    starting: bool,
}

impl Link {
    pub fn new(profile: PathBuf, endpoint: Endpoint, starting: bool) -> (Self, Reader) {
        let (out, queue) = mpsc::sync_channel(256);
        let stream = Arc::new(Mutex::new(None));
        (
            Self {
                out,
                stream: stream.clone(),
            },
            Reader {
                endpoint,
                profile,
                queue,
                stream,
                starting,
            },
        )
    }
    pub fn resize(&self, size: Size) -> bool {
        self.out.try_send((SIZE, size.bytes())).is_ok()
    }
    pub fn write(&self, data: &[u8]) -> bool {
        data.is_empty()
            || data.len() <= MAX_INPUT && self.out.try_send((INPUT, data.to_vec())).is_ok()
    }
    pub fn theme(&self, theme: &Theme) {
        if let Ok(data) = serde_json::to_vec(theme) {
            let _ = self.out.try_send((THEME, data));
        }
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        if let Some(stream) = self.stream.lock().unwrap().take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

impl Reader {
    pub fn run(self, vt: Arc<Mutex<Vt>>, events: async_channel::Sender<State>) -> State {
        let profile = self.profile.clone();
        let endpoint = self.endpoint.clone();
        match self.read(vt, events) {
            Ok(state) => state,
            Err(e) => match endpoint.status(&profile) {
                Some(code) => State::Ended(code),
                None if missing(&e) => State::Lost,
                None => State::Unavailable,
            },
        }
    }

    fn read(self, vt: Arc<Mutex<Vt>>, events: async_channel::Sender<State>) -> Result<State> {
        let deadline = Instant::now()
            + if self.starting {
                Duration::from_secs(5)
            } else {
                Duration::from_millis(450)
            };
        // The window's first layout supplies the actual cell dimensions.
        // A hidden tab keeps its old dimensions until it becomes visible.
        let mut first = self.queue.recv_timeout(Duration::from_millis(120)).ok();
        let grid = if matches!(first, Some((SIZE, _))) {
            first.take().unwrap().1
        } else {
            vec![]
        };
        let mut socket = loop {
            if let Some(code) = self.endpoint.status(&self.profile) {
                return Ok(State::Ended(code));
            }
            let result =
                self.endpoint
                    .connect(&self.profile, ATTACH)
                    .and_then(|(mut stream, peer)| {
                        // Say so plainly when the session speaks another protocol,
                        // instead of offering a reattachment that cannot work.
                        if !(OLDEST..=PROTOCOL).contains(&peer) {
                            return Ok(None);
                        }
                        send(&mut stream, SIZE, &grid)?;
                        Ok(Some(stream))
                    });
            match result {
                Err(e) if missing(&e) && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(25));
                }
                Err(e) => return Err(e),
                Ok(None) => return Ok(State::Outdated),
                Ok(Some(mut stream)) => {
                    let (kind, data) = receive(&mut stream, MAX_SCREEN)?;
                    if kind == BUSY && Instant::now() < deadline {
                        thread::sleep(Duration::from_millis(25));
                        continue;
                    }
                    ensure!(kind == SCREEN, "Cannot attach to session");
                    restore(&vt, &data)?;
                    break stream;
                }
            }
        };
        socket.set_read_timeout(None)?;
        *self.stream.lock().unwrap() = Some(socket.try_clone()?);
        let mut writer = socket.try_clone()?;
        let queue = self.queue;
        thread::Builder::new()
            .name("session-input".into())
            .spawn(move || {
                for (kind, data) in first.into_iter().chain(queue) {
                    if send(&mut writer, kind, &data).is_err() {
                        break;
                    }
                }
                let _ = writer.shutdown(Shutdown::Both);
            })?;
        let _ = events.try_send(State::Live);
        loop {
            let (kind, data) = receive(&mut socket, MAX_SCREEN)?;
            match kind {
                OUTPUT => {
                    let mut vt = vt.lock().unwrap();
                    vt.write(&data);
                    // Only the holder answers terminal device queries.
                    vt.take_replies();
                }
                SCREEN => restore(&vt, &data)?,
                SIZE => {
                    let Size(cols, rows, w, h) = Size::parse(&data)?;
                    vt.lock().unwrap().resize(cols, rows, w.into(), h.into());
                }
                EXIT => return Ok(State::Ended(serde_json::from_slice(&data)?)),
                // A session held by a newer Omassh may send something this
                // window predates. Passing over it keeps the terminal usable.
                _ => {}
            }
            let _ = events.try_send(State::Live);
        }
    }
}

fn restore(vt: &Mutex<Vt>, data: &[u8]) -> Result<()> {
    ensure!(data.len() >= 8, "Missing screen dimensions");
    let Size(cols, rows, w, h) = Size::parse(&data[..8])?;
    vt.lock().unwrap().restore(cols, rows, w, h, &data[8..]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vt::Rgb;

    /// A session another Omassh is holding must be named as that, not reported
    /// as unreachable with a reattachment the user can retry for ever.
    #[test]
    fn a_window_names_a_session_held_by_another_version_rather_than_inviting_a_retry() {
        let profile = std::env::temp_dir().join(format!("omassh-other-{}", Uuid::new_v4()));
        let endpoint = Endpoint::create();
        let dir = endpoint.dir(&profile);
        create_private(&dir).unwrap();
        let listener = UnixListener::bind(dir.join("pty")).unwrap();
        let answering = thread::spawn(move || {
            let mut stream = listener.incoming().flatten().next().unwrap();
            let mut hello = [0; GREETING + 16 + 1];
            stream.read_exact(&mut hello).unwrap();
            stream.write_all(MAGIC).unwrap();
            // A protocol this build cannot follow, as a later one would answer.
            stream.write_all(&[PROTOCOL + 1]).unwrap();
            stream.flush().unwrap();
        });
        let theme = Theme {
            fg: Rgb::hex(0xe0e0e0),
            bg: Rgb::hex(0x16181f),
            cursor: Rgb::hex(0xffffff),
            selection_bg: Rgb::hex(0x444466),
            palette16: [Rgb::hex(0xf14e50); 16],
        };
        let (_link, reader) = Link::new(profile.clone(), endpoint.clone(), false);
        let (events, _watching) = async_channel::bounded(8);
        let state = reader.run(Arc::new(Mutex::new(Vt::new(80, 24, theme))), events);
        answering.join().unwrap();
        endpoint.forget(&profile);
        assert_eq!(state, State::Outdated);
    }
}
