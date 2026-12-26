//! A GPUI pane backed by a local PTY. The caller supplies a program and a
//! vector of arguments. No command string passes through a local shell.
pub mod askpass;
mod fonts;
pub mod holder;
mod pty;
mod sprites;
mod view;
mod vt;

use std::path::PathBuf;

/// Where the sockets go. Their paths can hold about a hundred bytes, which
/// rules out the deep temporary folder macOS gives each user. On Windows a
/// temporary folder can be shared between users, and what looks unused in it
/// gets cleaned up, so there they go with the user's own application data.
pub(crate) fn sockets() -> PathBuf {
    #[cfg(unix)]
    return "/tmp".into();
    #[cfg(windows)]
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("omassh-desktop")
}

pub use fonts::{mono, sans};
pub use view::{AtLogin, Exit, LoginChanged, Output, TerminalView, init};
pub use vt::{Direction, FindStatus, Rgb, Theme};

#[cfg(test)]
mod tests;
