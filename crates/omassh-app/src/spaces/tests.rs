use super::*;
use crate::workspace::{Axis, Spaces};
use gpui::{Modifiers, TestAppContext, VisualTestContext};

fn primary(cx: &mut VisualTestContext, key: &str) {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    cx.simulate_keystrokes(&format!("{modifier}-{key}"));
}

#[gpui::test]
fn create_move_and_remove_keep_the_same_zoomed_tab_and_sessions(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.dispatch(Cmd::Split(Axis::Right), cx);
            s.dispatch(Cmd::Zoom, cx);
        })
    });
    cx.simulate_keystrokes("l s");
    let button = cx.debug_bounds("Switch space").unwrap();
    cx.simulate_click(button.center(), Modifiers::default());
    primary(cx, "t");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Spaces(Page::New(Some(4)))))
    });
    cx.simulate_input("  On call  ");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert!(s.overlay.is_none());
        assert_eq!(s.ws.space().name, "On call");
        assert_eq!(s.ws.active(), Some(4));
        assert!(s.ws.space().tabs[0].zoom);
        assert_eq!(s.ws.space().tabs[0].layout.ids(), [1, 4]);
        assert_eq!(s.ws.spaces.items[0].tabs.len(), 2);
        assert_eq!(s.ws.sessions.len(), 4);
    });
    primary(cx, "shift-[");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.active(), Some(2)));
    primary(cx, "shift-]");
    primary(cx, "shift-space");
    primary(cx, "shift-backspace");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Spaces(Page::Remove(1))))
    });
    primary(cx, "enter");
    cx.simulate_keystrokes("a");
    shell.read_with(cx, |s, _| {
        assert!(s.ws.spaces.is_default());
        assert_eq!(s.ws.active(), Some(4));
        assert_eq!(s.ws.sessions[&4].input, "lsa");
        assert_eq!(s.ws.location(1), Some((0, 2)));
        assert!(s.ws.space().tabs[2].zoom);
        assert_eq!(s.ws.sessions.len(), 4);
    });
}

#[gpui::test]
fn search_rename_and_validation_keep_the_draft_on_failure(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    primary(cx, "shift-space");
    primary(cx, "n");
    cx.simulate_input("default");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert!(s.connect_error.is_some());
        assert_eq!(s.query, "default");
        assert!(s.ws.spaces.is_default());
    });
    primary(cx, "a");
    cx.simulate_input("Review");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.active(), None);
        assert_eq!(s.ws.space().name, "Review");
    });
    primary(cx, "shift-space");
    cx.simulate_keystrokes("d f t enter");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.active(), Some(1)));
    primary(cx, "shift-space");
    cx.simulate_keystrokes("down");
    primary(cx, "e");
    cx.simulate_input("Hà Nội");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.spaces.items[1].name, "Hà Nội");
        assert_eq!(s.ws.active(), Some(1));
    });
    cx.update(|_, cx| {
        shell.update(cx, |s, _| {
            s.database = crate::library::Database::Unavailable("Locked");
            s.resume_warning = Some("Locked");
        })
    });
    primary(cx, "shift-space");
    primary(cx, "t");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.connect_error, Some("Locked"));
        assert_eq!(s.ws.location(1), Some((0, 0)));
        assert_eq!(s.ws.active(), Some(1));
        assert_eq!(s.overlay, Some(Overlay::Spaces(Page::Move(1))));
    });
}

#[gpui::test]
fn activity_can_return_to_an_empty_space_and_host_visits_are_local(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.ws.sessions.get_mut(&1).unwrap().unread = true;
            s.ws.spaces.active = s.ws.spaces.set_name(None, "Review").unwrap();
            cx.notify();
        })
    });
    primary(cx, "shift-a");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.active(), Some(1)));
    primary(cx, "shift-a");
    cx.update(|_, cx| {
        shell.update(cx, |s, _| {
            assert_eq!(s.ws.active(), None);
            assert_eq!(s.ws.space().name, "Review");
            s.ws.visit(s.ws.sessions[&1].host.unwrap());
            assert_eq!(s.ws.active(), Some(4));
            assert_eq!(s.ws.location(1), Some((0, 0)));
            s.ws.end(2);
            assert_eq!(s.ws.location(3), Some((0, 1)));
            assert_eq!(s.ws.active(), Some(4));
            s.ws.focus(3);
            assert_eq!(s.ws.space().name, "Default");
            s.ws.spaces.remove(1).unwrap();
            assert_eq!(s.ws.active(), Some(3));
            assert_eq!(s.ws.location(4), Some((0, 2)));
        })
    });
}

#[gpui::test]
fn an_unmatched_search_becomes_a_name_and_global_session_search_follows_the_owner(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    primary(cx, "shift-space");
    cx.simulate_input("Support");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.query, "Support");
        assert_eq!(s.overlay, Some(Overlay::Spaces(Page::New(None))));
    });
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            assert_eq!(s.ws.space().name, "Support");
            s.dispatch(Cmd::Open(0), cx);
            s.dispatch(Cmd::Space(Action::Cycle(true)), cx);
            assert!(s.record_output(4));
        })
    });
    primary(cx, "shift-s");
    cx.simulate_input("support");
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.ws.active(), Some(1));
        assert!(s.ws.sessions[&4].unread);
        let choices = s.choices(cx);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].cmd, Cmd::Focus(4));
    });
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.space().name, "Support");
        assert_eq!(s.ws.active(), Some(4));
        assert!(!s.ws.sessions[&4].unread);
        assert_eq!(s.ws.sessions.len(), 4);
    });
}

#[test]
fn invalid_names_stale_moves_and_removing_the_last_space_do_not_change_layout() {
    let mut spaces = Spaces::default();
    for name in [
        " ",
        "dEfAuLt",
        "a\nb",
        "safe\u{202e}",
        "x".repeat(65).as_str(),
    ] {
        assert!(spaces.set_name(None, name).is_err());
    }
    assert!(spaces.remove(0).is_err());
    assert!(spaces.is_default());
    let target = spaces.set_name(None, &"e\u{301}".repeat(64)).unwrap();
    assert!(spaces.move_tab(1, target).is_err());
    assert_eq!(spaces.active, 0);
    assert!(spaces.valid());
}
