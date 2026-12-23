//! The session owns the child through detach/reattach. Neither an output
//! flood nor a remote program that stops reading can block GPUI on I/O.
use anyhow::Result;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    ffi::OsString,
    io::{Read, Write},
    path::Path,
    sync::{Arc, Mutex},
};

pub struct Pty {
    _askpass: Option<crate::askpass::Channel>,
    // Empty once the program is over, on Windows alone.
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    child: Option<Box<dyn Child + Send + Sync>>,
    pub input: async_channel::Sender<Vec<u8>>,
}

impl Pty {
    pub fn spawn(
        program: &Path,
        args: &[OsString],
        password: Option<crate::askpass::Password>,
        cols: u16,
        rows: u16,
    ) -> Result<(Self, Box<dyn Read + Send>)> {
        let pair = native_pty_system().openpty(PtySize {
            cols,
            rows,
            ..Default::default()
        })?;
        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "Omassh");
        let askpass = if let Some(password) = password {
            let channel = crate::askpass::Channel::open(password)?;
            channel.configure(&mut cmd);
            Some(channel)
        } else {
            cmd.env("SSH_ASKPASS_REQUIRE", "never");
            None
        };
        cmd.env_remove("TMUX");
        cmd.env_remove("TMUX_PANE");
        if std::env::var_os("LANG").is_none() {
            cmd.env("LANG", "en_US.UTF-8");
        }

        let reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let (input, rx) = async_channel::bounded::<Vec<u8>>(256);
        std::thread::Builder::new()
            .name("ssh-input".into())
            .spawn(move || {
                while let Ok(bytes) = rx.recv_blocking() {
                    if writer
                        .write_all(&bytes)
                        .and_then(|()| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        #[cfg(windows)]
        let reader = Box::new(KeyWaiting {
            output: reader,
            input: Some(input.clone()),
            start: Vec::new(),
        });
        #[cfg(windows)]
        accept_ctrl_c();
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        let pty = Self {
            _askpass: askpass,
            master: Arc::new(Mutex::new(Some(pair.master))),
            child: Some(child),
            input,
        };
        #[cfg(windows)]
        pty.close_after()?;
        Ok((pty, reader))
    }

    /// Elsewhere the output ends when the program does. A Windows console
    /// stays open for as long as anyone holds it, so a shell that had exited
    /// would look like a quiet one. Closing it still delivers what was
    /// written before.
    #[cfg(windows)]
    fn close_after(&self) -> Result<()> {
        use std::os::windows::io::{AsRawHandle, BorrowedHandle};
        use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
        let handle = self.child.as_ref().and_then(|child| child.as_raw_handle());
        let handle = anyhow::Context::context(handle, "Missing process handle")?;
        // SAFETY: the child keeps this handle open until the copy is made.
        let process = unsafe { BorrowedHandle::borrow_raw(handle) }.try_clone_to_owned()?;
        let master = self.master.clone();
        std::thread::Builder::new()
            .name("console-exit".into())
            .spawn(move || {
                // SAFETY: this thread owns the handle it waits on.
                unsafe { WaitForSingleObject(process.as_raw_handle(), INFINITE) };
                // Closing waits for the output to be read, and whoever reads it
                // may be waiting to resize. Let go of the lock before closing.
                let console = master.lock().unwrap().take();
                drop(console);
            })?;
        Ok(())
    }

    pub fn terminate(&mut self) -> std::io::Result<()> {
        if let Some(child) = &mut self.child {
            child.kill()?;
        }
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16, cell_w: u16, cell_h: u16) {
        if let Some(master) = &*self.master.lock().unwrap() {
            let _ = master.resize(PtySize {
                rows,
                cols,
                pixel_width: cols.saturating_mul(cell_w),
                pixel_height: rows.saturating_mul(cell_h),
            });
        }
    }

    pub fn write(&self, bytes: &[u8]) -> bool {
        bytes.is_empty() || self.input.try_send(bytes.to_vec()).is_ok()
    }

    /// Called after the slave closed, on a background thread. Take the
    /// handle exactly once so Drop never signals a recycled process id.
    pub fn wait(mut self) -> Option<u32> {
        self.input.close();
        self.child.take()?.wait().ok().map(|s| s.exit_code())
    }
}

/// Ctrl+C is a signal on Windows, and a program started by one that ignores
/// it ignores it too. That left no way to stop an ssh still trying to connect.
#[cfg(windows)]
fn accept_ctrl_c() {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    // SAFETY: with no handler this only clears the flag that children inherit.
    unsafe { SetConsoleCtrlHandler(None, 0) };
}

/// Presses Shift once in a new Windows console, which types nothing.
///
/// Windows comes with ssh 9.5. Once that has logged in, it looks at the first
/// input waiting in its console, and with none there it goes by whatever that
/// memory held before. On an ARM machine about one login in fifteen with a
/// saved password took that for a resize and waited to read it, on an empty
/// screen, until somebody pressed a key. With one waiting there is always
/// something to look at.
#[cfg(windows)]
struct KeyWaiting {
    output: Box<dyn Read + Send>,
    input: Option<async_channel::Sender<Vec<u8>>>,
    start: Vec<u8>,
}

#[cfg(windows)]
impl Read for KeyWaiting {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // The console offers to take keys in this form before its program can
        // write. The same offer further on is from a console at the far end.
        const OFFER: &[u8] = b"\x1b[?9001h";
        const EARLY: usize = 64;
        const SHIFT: &[u8] = b"\x1b[16;42;0;1;16;1_\x1b[16;42;0;0;0;1_";
        let n = self.output.read(buf)?;
        if let Some(input) = &self.input {
            let room = EARLY - self.start.len();
            self.start.extend(buf[..n].iter().take(room));
            let offered = self.start.windows(OFFER.len()).any(|w| w == OFFER);
            if offered {
                let _ = input.try_send(SHIFT.to_vec());
            }
            if offered || self.start.len() == EARLY {
                self.input = None;
            }
        }
        Ok(n)
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.input.close();
        if let Some(mut child) = self.child.take()
            && matches!(child.try_wait(), Ok(None))
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
