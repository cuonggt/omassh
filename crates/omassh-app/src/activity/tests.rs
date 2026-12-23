use super::*;
use crate::workspace::Axis;
use gpui::{Modifiers, TestAppContext, VisualTestContext};

fn toggle(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-a"
    } else {
        "ctrl-shift-a"
    });
}

#[gpui::test]
fn peeking_keeps_unread_output_and_return_restores_the_exact_zoomed_pane(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.ws.detach(2);
            let session = s.ws.sessions.get_mut(&2).unwrap();
            session.unread = true;
            session.connection.addr = "a-long-name.".repeat(20);
            s.ws.split(Axis::Right);
            s.ws.zoom();
            cx.notify();
        })
    });
    cx.simulate_keystrokes("l s");
    let origin = shell.read_with(cx, |s, _| s.ws.active().unwrap());
    toggle(cx);
    cx.simulate_keystrokes("tab");
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.activity.filter, Filter::Attention);
        assert_eq!(s.activity_rows(cx).0, 0);
        assert_eq!(s.activity.selected, None);
    });
    cx.simulate_keystrokes("shift-tab");
    cx.simulate_input("detached");
    cx.simulate_keystrokes("space right");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.activity.detail.offset().x, px(-72.));
        assert!(s.activity.peeking(2));
        assert!(s.ws.sessions[&2].unread);
        assert_eq!(s.ws.active(), Some(origin));
        assert_eq!(s.ws.location(2), None);
        assert_eq!(s.ws.sessions[&origin].input, "ls");
    });
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.active(), Some(2));
        assert!(!s.ws.sessions[&2].unread);
    });
    toggle(cx);
    cx.simulate_keystrokes("a");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.active(), Some(origin));
        assert!(s.ws.space().tabs[s.ws.space().current].zoom);
        assert_eq!(s.ws.location(2), None);
        assert_eq!(s.ws.sessions[&origin].input, "lsa");
        assert!(s.ws.sessions[&2].input.is_empty());
        assert!(s.overlay.is_none());
    });
}

#[gpui::test]
fn the_palette_and_footer_open_activity_and_a_stale_click_never_opens_a_neighbor(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-p"
    } else {
        "ctrl-shift-p"
    });
    cx.simulate_keystrokes("a c t i v i t y enter");
    shell.read_with(cx, |s, _| assert_eq!(s.overlay, Some(Overlay::Activity)));
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.ws.detach(2);
            s.ws.detach(3);
            cx.notify();
        })
    });
    let button = cx.debug_bounds("Activity").unwrap();
    cx.simulate_click(button.center(), Modifiers::default());
    shell.read_with(cx, |s, _| {
        assert_eq!(s.activity.selected, Some(Source::Session(3)))
    });
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.ws.end(3);
            s.activity_action(Action::Open(Source::Session(3)), cx);
            assert_eq!(s.overlay, Some(Overlay::Activity));
            assert_eq!(s.ws.location(2), None);
        })
    });
    cx.simulate_keystrokes("escape");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.active(), Some(1)));
}

#[gpui::test]
fn switching_tabs_after_a_jump_releases_the_return_shortcut(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.ws.detach(2);
            cx.notify()
        })
    });
    toggle(cx);
    cx.simulate_keystrokes("enter ctrl-shift-tab");
    toggle(cx);
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Activity));
        assert!(s.ws.location(2).is_some());
    });
}
