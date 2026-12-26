use crate::{
    Rgb, Theme,
    pty::Pty,
    vt::{self, Vt},
};
use std::{path::Path, sync::mpsc, thread, time::Duration};

fn theme() -> Theme {
    Theme {
        fg: Rgb::hex(0xe0e0e0),
        bg: Rgb::hex(0x16181f),
        cursor: Rgb::hex(0xffffff),
        selection_bg: Rgb::hex(0x444466),
        palette16: [Rgb::hex(0xf14e50); 16],
    }
}
fn vt() -> Vt {
    Vt::new(100, 30, theme())
}
fn key(vt: &mut Vt, name: &str) -> Vec<u8> {
    let (k, shifted, unshifted) = vt::map_key(name).expect("a key libghostty knows");
    vt.encode_key(
        k,
        vt::mods(shifted, false, false, false),
        0,
        None,
        unshifted,
        false,
    )
}

fn ctrl(vt: &mut Vt, name: &str) -> Vec<u8> {
    let (k, _, unshifted) = vt::map_key(name).expect("a key libghostty knows");
    let control = vt::mods(false, true, false, false);
    vt.encode_key(k, control, 0, None, unshifted, false)
}

/// `typed` is what the system makes of the keys by itself.
fn press(keys: &'static str, typed: Option<&str>, option_is_alt: bool) -> Vec<u8> {
    let mut stroke = gpui::Keystroke::parse(keys).unwrap();
    stroke.key_char = typed.map(Into::into);
    crate::view::press(&mut vt(), &stroke, option_is_alt)
}

/// Runs one line in the system's shell until its output ends, answering what
/// the terminal is asked as a session would. `keys` go in once `cue` shows.
fn run(line: &str, cue: &'static str, keys: &'static [u8]) -> (String, Option<u32>) {
    let (shell, flag) = if cfg!(windows) {
        (r"C:\Windows\System32\cmd.exe", "/c")
    } else {
        ("/bin/sh", "-c")
    };
    let args = [flag.into(), line.into()];
    let (pty, mut reader) = Pty::spawn(Path::new(shell), &args, None, 80, 24).unwrap();
    let (done, ended) = mpsc::channel();
    thread::spawn(move || {
        let (mut vt, mut keys) = (vt(), keys);
        let mut bytes = [0; 4096];
        while let Ok(n @ 1..) = reader.read(&mut bytes) {
            vt.write(&bytes[..n]);
            pty.write(&vt.take_replies());
            if vt.frame().text().contains(cue) {
                pty.write(std::mem::take(&mut keys));
            }
        }
        done.send((vt.frame().text(), pty.wait())).unwrap();
    });
    ended
        .recv_timeout(Duration::from_secs(20))
        .expect("the output never ended")
}

#[test]
#[ignore = "requires a local PTY"]
fn a_program_that_ends_delivers_its_last_words_and_its_exit_code() {
    for _ in 0..5 {
        let (screen, code) = run("echo last words&& exit 7", "", b"");
        assert!(screen.contains("last words"), "{screen}");
        assert_eq!(code, Some(7));
    }
}

#[test]
#[ignore = "requires a local PTY"]
fn ctrl_c_stops_a_program_that_reads_nothing() {
    // The cue is a reply, by when ping rather than the shell gets the key.
    let (line, cue) = if cfg!(windows) {
        ("ping -n 30 127.0.0.1&& echo finished", "127.0.0.1:")
    } else {
        ("echo started; sleep 30 && echo finished", "started")
    };
    let (screen, _) = run(line, cue, b"\x03");
    assert!(!screen.contains("finished"), "{screen}");
}

// Without one, the ssh that comes with Windows can hang once it has logged in.
#[cfg(windows)]
#[test]
#[ignore = "requires a local PTY"]
fn a_program_on_windows_11_finds_a_key_waiting_in_its_console() {
    let look = "powershell -NoProfile -Command foreach ($n in 1..25) \
        { if ($Host.UI.RawUI.KeyAvailable) { exit 3 }; Start-Sleep -Milliseconds 20 }";
    let (screen, code) = run(look, "", b"");
    assert_eq!(code, Some(3), "{screen}");
}

#[cfg(target_os = "linux")]
#[gpui::test]
#[ignore = "requires a local PTY"]
fn a_selection_is_there_for_the_middle_button_and_so_is_one_from_elsewhere(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::{prelude::*, *};
    struct Pane(Entity<crate::TerminalView>);
    impl Render for Pane {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }
    cx.executor().allow_parking();
    let (pane, cx) = cx.add_window_view(|_, cx| {
        let args = ["-c".into(), "echo select this; exec cat".into()];
        let sh = std::path::Path::new("/bin/sh");
        Pane(crate::TerminalView::open(sh, &args, None, theme(), 14, cx).unwrap())
    });
    let shows = |cx: &mut VisualTestContext, text: &str| {
        let screen = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            pane.read_with(cx, |pane, cx| pane.0.read(cx).visible_text())
        };
        for _ in 0..400 {
            if screen(cx).contains(text) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("{text:?} never showed in {:?}", screen(cx));
    };
    shows(cx, "select this");

    let m = Modifiers::default();
    let (from, to) = (point(px(1.), px(1.)), point(px(400.), px(300.)));
    cx.simulate_mouse_down(from, MouseButton::Left, m);
    cx.simulate_mouse_move(to, MouseButton::Left, m);
    cx.simulate_mouse_up(to, MouseButton::Left, m);
    let selected = cx.update(|_, cx| cx.read_from_primary().and_then(|item| item.text()));
    assert_eq!(selected.as_deref().map(str::trim), Some("select this"));

    let other = ClipboardItem::new_string("from another program".into());
    cx.update(|_, cx| cx.write_to_primary(other));
    cx.simulate_mouse_down(to, MouseButton::Middle, m);
    cx.simulate_mouse_up(to, MouseButton::Middle, m);
    shows(cx, "from another program");
}

// Telex would make a `∫` of Option+B before the terminal ever saw it.
#[cfg(target_os = "macos")]
#[gpui::test]
#[ignore = "requires a local PTY"]
fn an_input_method_gets_the_letters_but_not_an_option_that_means_alt(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::{prelude::*, *};
    struct Pane(Entity<crate::TerminalView>);
    impl Render for Pane {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }
    cx.executor().allow_parking();
    let (pane, cx) = cx.add_window_view(|_, cx| {
        let cat = std::path::Path::new("/bin/cat");
        Pane(crate::TerminalView::open(cat, &[], None, theme(), 14, cx).unwrap())
    });
    let view = pane.read_with(cx, |pane, _| pane.0.clone());
    let mut first = |held, option_is_alt| {
        cx.simulate_modifiers_change(held);
        cx.update(|window, cx| {
            view.update(cx, |t, _| t.use_option_as_alt(option_is_alt));
            let mut input = crate::view::TerminalInput { view: view.clone() };
            input.prefers_ime_for_printable_keys(window, cx)
        })
    };
    assert!(first(Modifiers::default(), true));
    assert!(first(Modifiers::alt(), false));
    assert!(!first(Modifiers::alt(), true));
}

#[test]
fn colours_written_by_a_program_come_back_in_the_frame() {
    let mut vt = vt();
    vt.write(b"plain \x1b[31mred\x1b[0m \x1b[1;38;2;1;2;3mtrue\x1b[0m");
    let frame = vt.frame();
    let row = &frame.rows[0];
    assert_eq!(frame.text().lines().next(), Some("plain red true"));
    assert_eq!(row[6].fg, theme().palette16[1], "SGR 31 is the theme's red");
    assert_eq!(
        row[10].fg,
        vt::Rgb(1, 2, 3),
        "24-bit colour survives as written"
    );
    assert!(row[10].bold);
    assert_eq!(row[0].fg, theme().fg);
}

#[test]
fn control_keys_and_arrows_follow_the_programs_cursor_key_mode() {
    let mut vt = vt();
    assert_eq!(ctrl(&mut vt, "c"), b"\x03");
    assert_eq!(key(&mut vt, "enter"), b"\r");
    assert_eq!(key(&mut vt, "backspace"), b"\x7f");
    assert_eq!(key(&mut vt, "up"), b"\x1b[A");
    // DECCKM, as vim and less set it: arrows switch to SS3.
    vt.write(b"\x1b[?1h");
    assert_eq!(key(&mut vt, "up"), b"\x1bOA");
}

#[test]
fn alt_puts_an_escape_before_the_letter_and_option_does_so_once_it_is_told_to() {
    // On a US keyboard Option+E is an accent that waits for its letter.
    for (keys, option, letter) in [
        ("alt-b", "∫", "b"),
        ("alt-e", "´", "e"),
        ("alt-shift-f", "Ï", "F"),
        ("alt-.", "≥", "."),
        ("alt->", "˘", ">"),
    ] {
        let mac = cfg!(target_os = "macos");
        let typed = Some(if mac { option } else { letter });
        let alt = format!("\x1b{letter}").into_bytes();
        assert_eq!(press(keys, typed, true), alt, "{keys}");
        let plain = if mac { vec![] } else { alt };
        assert_eq!(press(keys, typed, false), plain, "{keys}");
    }
    assert_eq!(press("alt-space", Some(" "), true), b"\x1b ");
    assert_eq!(press("ctrl-alt-b", None, true), b"\x1b\x02");
    // Without Option nothing changes.
    for on in [true, false] {
        assert!(press("b", Some("b"), on).is_empty());
        assert_eq!(press("ctrl-c", None, on), b"\x03");
        assert_eq!(press("alt-backspace", None, on), b"\x1b\x7f");
    }
}

#[test]
fn alt_with_an_arrow_moves_by_a_word_the_way_each_systems_terminals_do() {
    let mac = cfg!(target_os = "macos");
    for on in [true, false] {
        let (back, on_) = (press("alt-left", None, on), press("alt-right", None, on));
        if mac {
            assert_eq!((&back[..], &on_[..]), (&b"\x1bb"[..], &b"\x1bf"[..]));
        } else {
            assert_eq!(
                (&back[..], &on_[..]),
                (&b"\x1b[1;3D"[..], &b"\x1b[1;3C"[..])
            );
        }
        assert_eq!(press("alt-up", None, on), b"\x1b[1;3A");
    }
}

#[test]
fn a_paste_is_bracketed_only_when_the_program_asked_and_cannot_close_the_bracket_itself() {
    let mut vt = vt();
    assert_eq!(vt.paste_bytes("a\nb"), b"a\rb");
    vt.write(b"\x1b[?2004h");
    assert_eq!(vt.paste_bytes("a\nb"), b"\x1b[200~a\nb\x1b[201~");
    assert_eq!(
        vt.paste_bytes("x\x1b[201~abc"),
        b"\x1b[200~x[201~abc\x1b[201~"
    );
}

#[test]
fn queries_from_the_program_get_answers_to_send_back() {
    let mut vt = vt();
    vt.write(b"\x1b[c"); // primary device attributes, which vim and tmux ask for
    let replies = vt.take_replies();
    assert!(replies.starts_with(b"\x1b[?"), "DA1 reply: {replies:?}");
    vt.write(b"\x1b[6n"); // where is the cursor?
    assert_eq!(vt.take_replies(), b"\x1b[1;1R");
}

#[test]
fn mouse_reports_use_the_encoding_the_program_asked_for() {
    let mut vt = vt();
    let size = (100, 30, 8.0, 16.0);
    use vt::keys::*;
    assert!(!vt.mouse_tracking());
    vt.write(b"\x1b[?1000h\x1b[?1006h");
    assert!(vt.mouse_tracking());
    // Column 3, row 2 (1-based 4;3), SGR encoding.
    let press = vt.encode_mouse(
        GHOSTTY_MOUSE_ACTION_PRESS,
        Some(GHOSTTY_MOUSE_BUTTON_LEFT),
        0,
        (3.0 * 8.0 + 2.0, 2.0 * 16.0 + 4.0),
        size,
        false,
    );
    assert_eq!(press, b"\x1b[<0;4;3M");
    let release = vt.encode_mouse(
        GHOSTTY_MOUSE_ACTION_RELEASE,
        Some(GHOSTTY_MOUSE_BUTTON_LEFT),
        0,
        (3.0 * 8.0 + 2.0, 2.0 * 16.0 + 4.0),
        size,
        false,
    );
    assert_eq!(release, b"\x1b[<0;4;3m");
}

#[test]
fn a_full_screen_program_restores_the_original_grid() {
    let mut vt = vt();
    vt.write("a界ấ".as_bytes());
    vt.write(b"\x1b[?1049h\x1b[Htemporary");
    assert!(vt.alt_screen());
    assert!(vt.frame().text().contains("temporary"));
    vt.write(b"\x1b[?1049l");
    assert!(!vt.alt_screen());
    let screen = vt.frame().text();
    assert!(
        screen.contains("a界ấ") && !screen.contains("temporary"),
        "{screen:?}"
    );
}

#[test]
fn clipboard_requests_have_no_local_handler() {
    let mut vt = vt();
    vt.write(b"\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07");
    assert!(vt.take_replies().is_empty());
}

#[test]
fn reattaching_restores_history_colors_and_the_cursor_without_query_replies() {
    let mut source = vt();
    for n in 0..110 {
        source.write(format!("row {n}\r\n").as_bytes());
    }
    source.write(b"\x1b[?2004h\x1b[32mready\x1b[6n");
    let mut client = vt();
    client.restore(100, 30, 8, 16, &source.snapshot().unwrap());
    assert_eq!(client.frame().text(), source.frame().text());
    assert_eq!(client.scrollbar(), source.scrollbar());
    assert!(client.bracketed_paste());
    assert!(client.take_replies().is_empty());
    source.write(b"!");
    client.write(b"!");
    assert_eq!(client.frame().text(), source.frame().text());
}

#[test]
fn a_late_attachment_recovers_an_unsaved_alternate_screen() {
    let mut source = vt();
    source.write(b"shell\r\n\x1b[?1049h\x1b[?1h\x1b[?1000h\x1b[Hdraft \x1b[2;5Hhere");
    let mut client = vt();
    client.restore(100, 30, 8, 16, &source.snapshot().unwrap());
    assert!(client.alt_screen());
    assert_eq!(client.frame().text(), source.frame().text());
    assert!(client.mouse_tracking());
    assert_eq!(key(&mut client, "up"), key(&mut source, "up"));
}

fn find(t: &mut Vt, text: &str, step: Option<crate::Direction>) -> crate::FindStatus {
    for _ in 0..500 {
        let result = t.find(text, step);
        assert!(!result.failed);
        if !result.pending {
            return result;
        }
    }
    panic!("search did not converge")
}

#[test]
fn find_wraps_through_restored_scrollback_without_changing_the_selection() {
    use crate::Direction::*;
    let mut v = Vt::new(40, 5, theme());
    v.write(b"oldest MATCH\r\n");
    for _ in 0..50 {
        v.write(b"history\r\n");
    }
    v.write(b"more match and newest Match");
    let mut v2 = vt();
    v2.restore(40, 5, 8, 16, &v.snapshot().unwrap());
    let found = find(&mut v2, "match", None);
    assert_eq!((found.current, found.total), (1, 3));
    let frame = v2.frame();
    let colored = |color| {
        frame
            .rows
            .iter()
            .flatten()
            .filter(|c| c.bg == Some(Rgb::hex(color)))
            .count()
    };
    assert_eq!(colored(0xf3c472), 5);
    assert_eq!(colored(0x334f79), 5);
    assert!(v2.selection_text().is_none());
    assert_eq!(find(&mut v2, "match", Some(Newer)).current, 3);
    assert!(v2.frame().text().contains("oldest MATCH"));
    assert_eq!(find(&mut v2, "match", Some(Older)).current, 1);
    assert!(v2.frame().text().contains("newest Match"));
    assert_eq!(find(&mut v2, "absent", None).total, 0);
    assert_eq!(find(&mut v2, "", None), crate::FindStatus::default());
    assert!(v2.frame().rows.iter().flatten().all(|c| c.bg.is_none()));
    assert!(v2.take_replies().is_empty());
}

#[test]
fn find_handles_unicode_soft_wraps_live_output_and_screen_changes() {
    let mut v = Vt::new(10, 5, theme());
    v.write("12345678café".as_bytes());
    assert_eq!(find(&mut v, "café", None).total, 1);
    assert_eq!(
        v.frame()
            .rows
            .iter()
            .flatten()
            .filter(|c| c.bg.is_some())
            .count(),
        4
    );
    v.resize(34, 5, 8, 16);
    v.write(" café".as_bytes());
    assert_eq!(find(&mut v, "café", None).total, 2);
    v.write(b"\x1b[?1049h\x1b[Heditor");
    assert_eq!(find(&mut v, "café", None).total, 0);
    v.write(b"\x1b[?1049l");
    assert_eq!(find(&mut v, "café", None).total, 2);
}

#[test]
fn search_advances_through_large_histories_and_handles_a_new_query() {
    let mut t = vt();
    for n in 0..9_500 {
        t.write(format!("deployment {n:04}   check   healthy\r\n").as_bytes());
    }
    let _ = t.find("check", None);
    let result = find(&mut t, "deployment 0001", None);
    assert_eq!((result.current, result.total), (1, 1));
    assert!(t.frame().text().contains("deployment 0001"));
    assert_eq!(find(&mut t, "healthy", None).total, 9500);
    t.write(b"deployment 9500   check   healthy\r\n");
    assert_eq!(find(&mut t, "healthy", None).total, 9501);
}

#[test]
fn snapshot_and_resize_are_not_unread_output() {
    let mut t = vt();
    t.write(b"previous content");
    let bytes = t.snapshot().unwrap();
    let mut reader = vt();
    reader.restore(100, 30, 8, 16, &bytes);
    reader.resize(55, 25, 8, 16);
    assert!(!reader.output_pending);
    reader.write(b"new");
    assert!(reader.output_pending);
    assert_eq!(find(&mut reader, "new", None).total, 1);
}

#[test]
fn a_prompt_is_told_from_a_question_and_from_a_program_with_a_screen_of_its_own() {
    use vt::Prompt::*;
    for (output, prompt) in [
        ("", Unknown),
        ("Last login: Fri Dec 25\r\n", Unknown),
        ("Last login: Fri Dec 25\r\nme@web:~$ ", Likely),
        ("web# ", Likely),
        ("web%", Likely),
        (r"C:\Users\me>", Likely),
        ("\u{276f} ", Likely),
        // Ends like a prompt, with the cursor somewhere else.
        ("cost in $      ", Unknown),
        ("50 %\r\n", Unknown),
        ("me@web's password: ", Question),
        ("PASSCODE> ", Question),
        (
            "Enter passphrase for key '/home/me/.ssh/id_ed25519': ",
            Question,
        ),
        ("continue connecting (yes/no/[fingerprint])? ", Question),
        // Whatever the prompt looks like, and with the time on the right.
        ("\x1b[?2004h~ on main", Ready),
        ("web$ \x1b[70G10:42\x1b[6G", Likely),
        ("\x1b[?2004hweb$ ls\x1b[?2004l\r\n", Unknown),
        ("\x1b[?1049h\x1b[?2004hweb$ ", Unknown),
    ] {
        let mut vt = vt();
        vt.write(output.as_bytes());
        assert_eq!(vt.prompt(), prompt, "{output:?}");
    }
}

/// Answers what a login asks and what a shell reads, one line each.
#[cfg(unix)]
const LOGIN: &str = r#"
    stty -echo; printf 'password: '; read -r secret; stty echo; echo
    sleep "$1"; printf "$2"; read -r first
    printf '\nsecret=<%s> first=<%s>\n' "$secret" "$first"; exec cat
"#;

#[cfg(unix)]
struct LoginPane(gpui::Entity<crate::TerminalView>);
#[cfg(unix)]
impl gpui::Render for LoginPane {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        self.0.clone()
    }
}

#[cfg(unix)]
fn log_in<'a>(
    cx: &'a mut gpui::TestAppContext,
    prompt: &str,
    script: &str,
) -> (
    gpui::Entity<crate::TerminalView>,
    &'a mut gpui::VisualTestContext,
) {
    cx.executor().allow_parking();
    let args = ["-c", LOGIN, "sh", "0.2", prompt].map(Into::into);
    let (pane, cx) = cx.add_window_view(|_, cx| {
        let sh = std::path::Path::new("/bin/sh");
        LoginPane(crate::TerminalView::open(sh, &args, None, theme(), 14, cx).unwrap())
    });
    let view = pane.read_with(cx, |pane, _| pane.0.clone());
    view.update(cx, |t, cx| t.run_at_login("Work".into(), script, cx));
    (view, cx)
}

/// Lets both clocks run: the program's own and the one the test holds.
#[cfg(unix)]
fn until(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::TerminalView>,
    done: impl Fn(&crate::TerminalView) -> bool,
) -> String {
    for _ in 0..2000 {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        if view.read_with(cx, |t, _| done(t)) {
            return view.read_with(cx, |t, _| t.visible_text());
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("{}", view.read_with(cx, |t, _| t.visible_text()));
}

#[cfg(unix)]
fn typed_after_the_password(cx: &mut gpui::TestAppContext, prompt: &str) {
    let (view, cx) = log_in(cx, prompt, "cd /srv && ls\n");
    until(cx, &view, |t| t.visible_text().contains("password:"));
    // Long past the time that a prompt gets to settle.
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    view.update(cx, |t, cx| {
        // Asking for it by hand does not answer the question either.
        t.type_login_snippet(cx);
        assert!(t.at_login().unwrap().problem.is_some());
        t.input(b"hunter2", cx);
        t.input(b"\r", cx);
        let waiting = t.at_login().unwrap();
        assert!(waiting.problem.is_none() && !waiting.overtaken);
    });
    let screen = until(cx, &view, |t| t.visible_text().contains("first="));
    assert!(screen.contains("secret=<hunter2>"), "{screen}");
    let first = screen.split("first=").nth(1).unwrap();
    assert!(first.contains("cd /srv && ls"), "{screen}");
    view.read_with(cx, |t, _| assert!(t.at_login().is_none()));
}

#[cfg(unix)]
#[gpui::test]
#[ignore = "requires a local PTY"]
fn a_login_snippet_leaves_the_password_alone_and_goes_to_the_prompt_after_it(
    cx: &mut gpui::TestAppContext,
) {
    typed_after_the_password(cx, "web$ ");
}

#[cfg(unix)]
#[gpui::test]
#[ignore = "requires a local PTY"]
fn a_login_snippet_goes_to_a_shell_that_says_it_is_ready_whatever_its_prompt(
    cx: &mut gpui::TestAppContext,
) {
    typed_after_the_password(cx, r"\033[?2004h~ on main ");
}

#[cfg(unix)]
#[gpui::test]
#[ignore = "requires a local PTY"]
fn a_login_snippet_waits_for_the_user_who_was_typing_or_whose_shell_takes_one_line(
    cx: &mut gpui::TestAppContext,
) {
    let several = "cd /srv\nls";
    let (view, cx) = log_in(cx, "web$ ", several);
    until(cx, &view, |t| t.visible_text().contains("password:"));
    view.update(cx, |t, cx| t.input(b"x\rec", cx));
    let screen = until(cx, &view, |t| t.at_login().unwrap().overtaken);
    assert!(!screen.contains("/srv"), "{screen}");
    // The rest of their command goes through as they typed it.
    view.update(cx, |t, cx| t.input(b"ho\r", cx));
    let screen = until(cx, &view, |t| t.visible_text().contains("first="));
    assert!(screen.contains("first=<echo>"), "{screen}");
    view.update(cx, |t, cx| {
        t.type_login_snippet(cx);
        assert!(t.at_login().unwrap().problem.unwrap().contains("one line"));
        t.skip_login_snippet(cx);
        assert!(t.at_login().is_none());
    });
    let screen = view.read_with(cx, |t, _| t.visible_text());
    assert!(!screen.contains("/srv"), "{screen}");
}
