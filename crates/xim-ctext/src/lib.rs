//! Stands in for the xim-ctext 0.3 that GPUI's X11 input asks for. See
//! `[patch.crates-io]` in the workspace's Cargo.toml.
//!
//! An input method on X11 sends text in an encoding older than Unicode, and
//! 0.3 reads next to nothing but the UTF-8 in it. GPUI's side takes any error
//! as fatal, so one é or ć typed with IBus running closed the window. Remove
//! this when GPUI asks for 0.5 itself.
pub use ctext::{CText, DecodeError, utf8_to_compound_text};

/// Never an error, for what one does to the caller. What cannot be read is
/// left out.
pub fn compound_text_to_utf8(bytes: &[u8]) -> Result<String, DecodeError> {
    Ok(ctext::compound_text_to_utf8(bytes).unwrap_or_default())
}

#[test]
fn letters_from_older_alphabets_arrive_and_nonsense_is_no_error() {
    let read = |bytes: &[u8]| compound_text_to_utf8(bytes).unwrap();
    assert_eq!(read(b"\xe9"), "é", "what every such text starts out in");
    assert_eq!(read(b"\x1b-B\xe6"), "ć");
    assert_eq!(read(b"\x1b-F\xeb"), "λ");
    assert_eq!(read(&utf8_to_compound_text("tiếng Việt")), "tiếng Việt");
    // An escape nobody defined, and one that stops halfway.
    for broken in [&b"\x1b-!\xe6"[..], b"\x1b%"] {
        read(broken);
    }
}
