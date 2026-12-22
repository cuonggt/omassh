use super::*;
use crate::vt::Vt;
use std::{
    net::Shutdown,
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
            let result = self
                .endpoint
                .connect(&self.profile, ATTACH)
                .and_then(|mut stream| {
                    send(&mut stream, SIZE, &grid)?;
                    Ok(stream)
                });
            match result {
                Err(e) if missing(&e) && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(25));
                }
                Err(e) => return Err(e),
                Ok(mut stream) => {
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
                _ => anyhow::bail!("Unexpected terminal packet"),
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
