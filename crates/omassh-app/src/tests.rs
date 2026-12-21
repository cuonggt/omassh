use super::{Overlay, Shell};
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

fn click(cx: &mut VisualTestContext, label: &'static str) {
    let bounds = cx
        .debug_bounds(label)
        .unwrap_or_else(|| panic!("{label} is not visible"));
    cx.simulate_click(bounds.center(), Modifiers::default());
}

#[gpui::test]
fn picking_a_host_by_tag_leaves_the_previous_command_intact(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.simulate_keystrokes("l s");
    click(cx, "Find host or tag");
    cx.simulate_keystrokes("r e d i s");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Hosts));
        assert_eq!(s.query, "redis");
        assert_eq!(s.ws.sessions[&1].input, "ls");
    });
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.host(), Some(1)));
    cx.simulate_keystrokes("ctrl-shift-tab");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.active(), Some(1)));
}

#[gpui::test]
fn the_palette_dispatches_a_split_then_the_keyboard_zooms_and_detaches_it(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-p"
    } else {
        "ctrl-shift-p"
    });
    cx.simulate_keystrokes("s p l i t d enter");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.tabs[0].layout.ids(), [1, 4]));
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-enter"
    } else {
        "ctrl-shift-enter"
    });
    shell.read_with(cx, |s, _| assert!(s.ws.tabs[0].zoom));
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-shift-w"
    });
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.active(), Some(1));
        assert_eq!(s.ws.location(4), None);
        assert!(s.ws.sessions.contains_key(&4));
    });
}

#[gpui::test]
fn clicking_settings_applies_appearance_and_the_sidebar_drag_resizes(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    click(cx, "Settings");
    click(cx, "Appearance");
    click(cx, "Show addresses");
    click(cx, "Done");
    shell.read_with(cx, |s, _| {
        assert!(s.prefs.light && s.prefs.show_addresses);
        assert_eq!(s.overlay, None)
    });
    let m = Modifiers::default();
    cx.simulate_mouse_down(point(px(256.), px(200.)), MouseButton::Left, m);
    let end = point(px(310.), px(200.));
    cx.simulate_mouse_move(end, MouseButton::Left, m);
    cx.simulate_mouse_up(end, MouseButton::Left, m);
    shell.read_with(cx, |s, _| assert_eq!(s.prefs.width, 310.));
    click(cx, "Toggle sidebar");
    shell.read_with(cx, |s, _| assert!(!s.prefs.sidebar));
}

#[gpui::test]
fn a_second_host_can_join_the_tab_without_changing_the_first_shell(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    click(cx, "Find host or tag");
    cx.simulate_keystrokes("r e d i s shift-enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.tabs[0].layout.ids(), [1, 4]);
        assert_eq!(s.ws.host(), Some(1));
    });
    cx.simulate_keystrokes("h e l p enter");
    shell.read_with(cx, |s, _| {
        assert!(
            s.ws.sessions[&4]
                .lines
                .iter()
                .flatten()
                .any(|(_, part)| part.contains("Mock commands"))
        )
    });
    cx.simulate_keystrokes("e x i t enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.active(), Some(1));
        assert_eq!(s.ws.sessions.len(), 3);
    });
    click(cx, "Production");
    assert!(cx.debug_bounds("Production / US East").is_none());
    click(cx, "Production");
    click(cx, "Production / US East");
    assert!(cx.debug_bounds("Production / US East").is_some());
}

#[gpui::test]
fn clicking_the_split_and_close_buttons_does_not_send_a_click_to_the_tab_behind(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    click(cx, "Split down");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.tabs[0].layout.ids(), [1, 4]));
    click(cx, "Detach session");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.tabs[0].layout.ids().len(), 1);
        assert_eq!(s.ws.sessions.len(), 4)
    });
    click(cx, "New session");
    cx.simulate_keystrokes("s t u d i o enter");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.host(), Some(8)));
    click(cx, "Detach tab");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.tabs.len(), 3));
    click(cx, "Command palette");
    cx.simulate_keystrokes("z z z z enter");
    shell.read_with(cx, |s, _| assert_eq!(s.overlay, Some(Overlay::Commands)));
    cx.simulate_keystrokes("escape");
    shell.read_with(cx, |s, _| assert_eq!(s.overlay, None));
}

#[test]
fn desktop_preferences_round_trip_and_unreadable_data_is_reported() {
    use crate::theme::Settings;
    use std::fs;
    let dir = std::env::temp_dir().join(format!("omassh-desktop-test-{}", std::process::id()));
    let path = dir.join("settings.json");
    let prefs = Settings {
        light: true,
        width: 310.,
        ..Settings::default()
    };
    prefs.save(&path).unwrap();
    assert_eq!(Settings::load(&path).unwrap(), prefs);
    fs::write(&path, "{broken").unwrap();
    assert!(Settings::load(&path).is_err());
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}
