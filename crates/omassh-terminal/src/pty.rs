//! The session owns the child through detach/reattach. Neither an output
//! flood nor a remote program that stops reading can block GPUI on I/O.
use anyhow::Result;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    ffi::OsString,
    io::{Read, Write},
    path::Path,
};

pub struct Pty {
    _askpass: Option<crate::askpass::Channel>,
    master: Box<dyn MasterPty + Send>,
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
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        Ok((
            Self {
                _askpass: askpass,
                master: pair.master,
                child: Some(child),
                input,
            },
            reader,
        ))
    }

    pub fn terminate(&mut self) -> std::io::Result<()> {
        if let Some(child) = &mut self.child {
            child.kill()?;
        }
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16, cell_w: u16, cell_h: u16) {
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: cols.saturating_mul(cell_w),
            pixel_height: rows.saturating_mul(cell_h),
        });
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
