//! A GPUI pane backed by a local PTY. The caller supplies a program and a
//! vector of arguments. No command string passes through a local shell.
pub mod askpass;
pub mod holder;
mod pty;
mod sprites;
mod view;
mod vt;

pub use view::{Exit, Output, TerminalView, bind_keys};
pub use vt::{Direction, FindStatus, Rgb, Theme};

#[cfg(test)]
mod tests;
