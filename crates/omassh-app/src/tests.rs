use super::{Overlay, Shell};
use gpui::{
    Context, IntoElement, KeyDownEvent, Keystroke, Modifiers, MouseButton, ParentElement, Render,
    ScrollHandle, TestAppContext, VisualTestContext, Window, point, prelude::*, px,
};

fn click(cx: &mut VisualTestContext, label: &'static str) {
    let bounds = cx
        .debug_bounds(label)
        .unwrap_or_else(|| panic!("{label} is not visible"));
    cx.simulate_click(bounds.center(), Modifiers::default());
}

struct Values([ScrollHandle; 2]);
impl Render for Values {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let long = "~/keys/a-folder-with-a-long-name/".repeat(9);
        let [first, second] = &self.0;
        super::theme::col().children(
            [("long", first, long), ("short", second, "~/.ssh".into())].map(
                |(id, handle, value)| {
                    super::theme::row().w(px(300.)).child(
                        super::theme::sideways(gpui::div().id(id).min_w_0())
                            .track_scroll(handle)
                            .child(value),
                    )
                },
            ),
        )
    }
}

#[gpui::test]
fn a_reviewed_value_that_does_not_fit_scrolls_to_its_end(cx: &mut TestAppContext) {
    let (values, cx) = cx.add_window_view(|_, _| Values(Default::default()));
    values.read_with(cx, |v, _| {
        let [long, short] = v.0.each_ref().map(|handle| handle.max_offset().x);
        assert!(long > px(500.), "{long:?}");
        assert_eq!(short, px(0.));
    });
}

#[gpui::test]
fn picking_a_host_by_tag_leaves_the_previous_command_intact(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.simulate_keystrokes("l s");
    click(cx, "Find host or session");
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
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.space().tabs[0].layout.ids(), [1, 4])
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-enter"
    } else {
        "ctrl-shift-enter"
    });
    shell.read_with(cx, |s, _| assert!(s.ws.space().tabs[0].zoom));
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
fn a_window_that_draws_its_own_frame_has_buttons_and_still_follows_the_mouse(
    cx: &mut TestAppContext,
) {
    use gpui::{Decorations, Tiling};
    let window = cx.add_window(Shell::new);
    let shell = window.root(cx).unwrap();
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let frame = |cx: &mut VisualTestContext, tiling| {
        cx.simulate_window_decorations_change(window.into(), Decorations::Client { tiling });
        cx.run_until_parked();
    };
    let place = |cx: &mut VisualTestContext, name| cx.debug_bounds(name).unwrap().origin;
    cx.run_until_parked();
    // macOS and most desktops with a title bar of their own.
    assert_eq!(cx.debug_bounds("Close window").is_some(), cfg!(windows));
    let framed_by_others = place(cx, "Toggle sidebar");

    frame(cx, Tiling::default());
    let shadow = place(cx, "Toggle sidebar") - framed_by_others;
    assert!(shadow.x > px(0.) && shadow.x == shadow.y, "{shadow:?}");
    let edge = |x: f32| point(px(x), px(200.)) + shadow;
    let m = Modifiers::default();
    cx.simulate_mouse_down(edge(256.), MouseButton::Left, m);
    cx.simulate_mouse_move(edge(310.), MouseButton::Left, m);
    cx.simulate_mouse_up(edge(310.), MouseButton::Left, m);
    shell.read_with(cx, |s, _| assert_eq!(s.prefs.width, 310.));

    // Snapped to the left half of the screen, only the right side is free.
    let half = Tiling {
        right: false,
        ..Tiling::tiled()
    };
    frame(cx, half);
    assert_eq!(place(cx, "Find host or session").x + shadow.x, {
        frame(cx, Tiling::default());
        place(cx, "Find host or session").x
    });

    click(cx, "Close window");
    cx.run_until_parked();
    assert!(window.root(cx).is_err());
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

#[cfg(target_os = "macos")]
#[gpui::test]
fn option_can_be_told_to_be_alt_and_defaults_take_that_back(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    click(cx, "Settings");
    click(cx, "Use Option as Alt");
    shell.read_with(cx, |s, _| {
        assert!(s.prefs.option_as_alt);
        assert_eq!(s.overlay, Some(Overlay::Settings));
    });
    click(cx, "Restore defaults");
    shell.read_with(cx, |s, _| assert!(!s.prefs.option_as_alt));
}

/// Looking up new versions is the only thing Omassh asks the network for on
/// its own, so turning it off has to be reachable and has to stick.
#[gpui::test]
fn the_version_check_can_be_turned_off_and_is_on_to_begin_with(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    shell.read_with(cx, |s, _| assert!(s.prefs.check_for_updates));
    click(cx, "Settings");
    click(cx, "Tell me about new versions");
    shell.read_with(cx, |s, _| {
        assert!(!s.prefs.check_for_updates);
        assert_eq!(s.overlay, Some(Overlay::Settings));
    });
    click(cx, "Restore defaults");
    shell.read_with(cx, |s, _| assert!(s.prefs.check_for_updates));
}

#[gpui::test]
fn a_newer_version_is_offered_along_the_bottom_once_one_is_found(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    assert!(
        cx.debug_bounds("Open the downloads page").is_none(),
        "there is nothing to say until a newer version has been found"
    );
    shell.update(cx, |s, cx| {
        s.newer_version = Some("0.99.0".into());
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("Open the downloads page").is_some());
}

#[gpui::test]
fn alt_arrows_belong_to_the_program_until_there_is_another_pane(cx: &mut TestAppContext) {
    use crate::preferences::Shortcut::{NextPane, PrevPane};
    let (shell, cx) = cx.add_window_view(Shell::new);
    let taken = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, cx| {
            [NextPane, PrevPane].map(|key| key.command(s, cx).is_some())
        })
    };
    assert_eq!(taken(cx), [false, false]);
    keys(cx, "cmd-d", "ctrl-shift-d");
    assert_eq!(taken(cx), [true, true]);
    let first = shell.read_with(cx, |s, _| s.ws.active());
    cx.simulate_keystrokes("alt-right");
    shell.read_with(cx, |s, _| assert_ne!(s.ws.active(), first));
}

#[gpui::test]
fn a_second_host_can_join_the_tab_without_changing_the_first_shell(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    click(cx, "Find host or session");
    cx.simulate_keystrokes("r e d i s shift-enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.space().tabs[0].layout.ids(), [1, 4]);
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
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.space().tabs[0].layout.ids(), [1, 4])
    });
    click(cx, "Detach session");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.space().tabs[0].layout.ids().len(), 1);
        assert_eq!(s.ws.sessions.len(), 4)
    });
    click(cx, "New session");
    cx.simulate_keystrokes("s t u d i o enter");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.host(), Some(8)));
    click(cx, "Detach tab");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.space().tabs.len(), 3));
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
        window: Some([23., 55., 1120., 680.]),
        ..Settings::default()
    };
    prefs.save(&path).unwrap();
    assert_eq!(Settings::load(&path).unwrap(), prefs);
    fs::write(&path, "{broken").unwrap();
    assert!(Settings::load(&path).is_err());
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

use crate::{
    catalog::{Kind, Method},
    form::{Editor, Field},
    mock,
};

fn keys(cx: &mut VisualTestContext, mac: &str, other: &str) {
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        mac
    } else {
        other
    });
}

/// Types `text` with AltGr held, which Windows reports as Ctrl+Alt.
fn altgr(cx: &mut VisualTestContext, key: &str, text: &str) {
    cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers {
                control: true,
                alt: true,
                ..Default::default()
            },
            key: key.into(),
            key_char: Some(text.into()),
        },
        is_held: false,
        prefer_character_input: true,
    });
    cx.simulate_input(text);
}

#[gpui::test]
fn characters_typed_with_altgr_are_never_shortcuts(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    keys(cx, "cmd-n", "ctrl-shift-n");
    // On a Polish keyboard. Ctrl with these letters selects everything,
    // copies, starts a credential and saves.
    for (key, text) in [("a", "ą"), ("c", "ć"), ("n", "ń"), ("s", "ś")] {
        altgr(cx, key, text);
    }
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.value(Field::Name), "ąćńś");
        assert!(e.errors.is_empty());
    });
}

#[gpui::test]
fn invalid_fields_get_focus_and_the_corrected_host_can_be_found_and_opened(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.simulate_keystrokes("l s");
    keys(cx, "cmd-n", "ctrl-shift-n");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.focus, Field::Name);
        assert!(e.errors.contains_key(&Field::Address));
    });
    cx.simulate_keystrokes("c a c h e tab h o s t tab 7 0 0 0 0 tab");
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.focus, Field::Group);
        assert_eq!(e.errors.len(), 1);
        assert!(e.errors.contains_key(&Field::Port));
    });
    cx.simulate_keystrokes("l a b tab down space enter enter");
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.focus, Field::Port);
        assert_eq!(e.selection.range(), 0..5);
        assert_eq!(s.ws.catalog.groups.len(), 5);
        assert_eq!(s.ws.sessions[&1].input, "ls");
    });
    cx.simulate_keystrokes("2 2 2 2");
    keys(cx, "cmd-s", "ctrl-s");
    shell.read_with(cx, |s, _| {
        assert!(s.editor.is_none());
        let data = &s.ws.catalog;
        let id = data.named(Kind::Host, "cache").unwrap();
        assert_eq!(data.hosts[&id].tags, ["api"]);
        assert_eq!(data.path(data.hosts[&id].profile.group), "lab");
    });
    click(cx, "Find host or session");
    cx.simulate_keystrokes("c a c h e enter");
    shell.read_with(cx, |s, _| {
        let connection = &s.ws.sessions[&s.ws.active().unwrap()].connection;
        assert_eq!(connection.addr, "host:2222");
        assert_eq!(connection.name, "cache");
    });
}

#[gpui::test]
fn editing_a_group_updates_only_new_connections_and_escape_preserves_the_terminal(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.simulate_keystrokes("p w d");
    click(cx, "Command palette");
    cx.simulate_keystrokes("e d i t g r o u p u s enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.editor.as_ref().unwrap().id, Some(mock::EAST))
    });
    cx.simulate_keystrokes("tab tab tab a d m i n enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.catalog.connect(0).user, "admin");
        assert_eq!(s.ws.catalog.connect(1).user, "ops");
        assert_eq!(s.ws.sessions[&1].connection.user, "deploy");
    });
    keys(cx, "cmd-e", "ctrl-shift-h");
    cx.simulate_keystrokes("shift-tab shift-tab down escape");
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.focus, Field::Jump);
        assert!(e.picker.is_none());
    });
    cx.simulate_keystrokes("b a d escape");
    keys(cx, "cmd-d", "ctrl-shift-d");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.sessions[&1].input, "pwd");
        assert_eq!(s.ws.sessions[&4].connection.user, "admin");
        assert_eq!(s.ws.sessions[&4].connection.jump, "edge-01");
    });
}

#[gpui::test]
fn credential_methods_change_fields_and_only_password_bullets_reach_the_view(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    click(cx, "Credentials");
    click(cx, "New credential");
    cx.simulate_keystrokes("t e a m tab right tab a d m i n");
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.method, Method::Agent);
        assert_eq!(e.focus, Field::User);
        assert!(!e.fields().any(|f| f == Field::Key || f == Field::Password));
    });
    cx.simulate_keystrokes("shift-tab right enter");
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.focus, Field::Password);
        assert!(e.errors.contains_key(&Field::Password));
        assert_eq!(e.text(Field::User), "admin");
    });
    cx.simulate_keystrokes("d u m m y");
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.text(Field::Password), "•••••");
        assert!(e.values.values().all(|v| !v.contains("dummy")));
        assert!(s.ws.sessions[&1].input.is_empty());
    });
    click(cx, "Save");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Credentials));
        let data = &s.ws.catalog;
        let id = data.named(Kind::Credential, "team").unwrap();
        assert_eq!(data.credentials[&id].method, Method::Password);
        assert!(data.credentials[&id].key.is_empty());
    });
    click(cx, "team");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.editor.as_ref().unwrap().text(Field::Password), "")
    });
    click(cx, "Delete");
    cx.simulate_keystrokes("escape");
    click(cx, "Delete");
    click(cx, "Confirm delete");
    shell.read_with(cx, |s, _| {
        assert!(s.ws.catalog.named(Kind::Credential, "team").is_none())
    });
}

#[gpui::test]
fn clicking_an_edit_icon_and_picking_values_never_opens_a_session(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    click(cx, "Edit host web-01");
    click(cx, "Choose credential");
    click(cx, "Development");
    click(cx, "Choose tags");
    click(cx, "api");
    click(cx, "data");
    cx.simulate_keystrokes("enter");
    click(cx, "Username");
    cx.simulate_keystrokes("r o o t left shift-left e");
    click(cx, "Save");
    shell.read_with(cx, |s, _| {
        assert!(s.editor.is_none());
        let h = &s.ws.catalog.hosts[&0];
        assert_eq!(h.tags, ["nginx", "data"]);
        assert_eq!(h.profile.user, "roet");
        assert_eq!(h.profile.credential, Some(mock::DEPLOY + 1));
        assert_eq!(s.ws.sessions.len(), 3);
        assert_eq!(s.ws.active(), Some(1));
    });
}

#[gpui::test]
fn a_new_child_group_is_visible_empty_and_can_be_renamed_in_a_small_window(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.simulate_resize(gpui::size(px(740.), px(470.)));
    click(cx, "New group");
    cx.simulate_keystrokes("l a b tab down");
    click(cx, "Staging");
    cx.simulate_keystrokes("enter");
    assert!(cx.debug_bounds("Staging / lab").is_some());
    click(cx, "Command palette");
    cx.simulate_keystrokes("e d i t g r o u p l a b enter");
    keys(cx, "cmd-a", "ctrl-a");
    cx.simulate_keystrokes("c i enter");
    shell.read_with(cx, |s, _| {
        assert!(s.ws.catalog.named(Kind::Group, "lab").is_none());
        let id = s.ws.catalog.named(Kind::Group, "ci").unwrap();
        assert_eq!(s.ws.catalog.path(Some(id)), "Staging / ci");
    });
}

#[gpui::test]
fn editing_from_the_host_picker_keeps_the_active_tab_and_reveals_the_selected_group(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    click(cx, "Find host or session");
    cx.simulate_keystrokes("s t u d i o");
    keys(cx, "cmd-e", "ctrl-shift-h");
    cx.simulate_keystrokes("end 2 enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.catalog.hosts[&8].name, "studio2");
        assert_eq!(s.ws.active(), Some(1));
        assert!(!s.ws.collapsed.contains(&mock::PERSONAL));
    });
}

#[test]
fn changing_a_parent_or_credential_never_bakes_in_an_inherited_value() {
    let mut data = mock::sample();
    let e = Editor::new(&data, Kind::Host, Some(0));
    let p = e.profile(&data);
    assert!(p.user.is_empty() && p.key.is_empty() && p.jump.is_empty() && p.credential.is_none());
    let r = data.resolve(&p);
    assert_eq!(r.user.from.as_deref(), Some("Prod deploy"));
    assert_eq!(r.key.from.as_deref(), Some("Prod deploy"));
    assert_eq!(r.credential.from.as_deref(), Some("Production"));
    assert_eq!(r.jump.from.as_deref(), Some("US East"));
    data.groups.get_mut(&mock::PRODUCTION).unwrap().profile.user = "root".into();
    assert_eq!(data.resolve(&p).user.text, "root");
    let mut p = p;
    p.credential = Some(mock::DEPLOY + 1);
    let r = data.resolve(&p);
    assert_eq!(r.user.text, "dev");
    assert_eq!(r.method, Some(Method::Agent));
    assert_eq!(r.key.text, "~/.ssh/prod_ed25519");
    p.user = "typed".into();
    assert_eq!(data.resolve(&p).user.from, None);
    assert_eq!(data.resolve(&p).user.text, "typed");
}

#[test]
fn parents_and_jump_hosts_cannot_form_cycles_even_through_inheritance() {
    let data = mock::sample();
    let mut e = Editor::new(&data, Kind::Group, Some(mock::PRODUCTION));
    e.focus_on(Field::Group);
    assert!(
        !e.choices(&data)
            .iter()
            .any(|v| v == "US East" || v == "Production")
    );
    e.values.insert(Field::Group, "us East".into());
    assert!(
        e.candidate(&data)
            .err()
            .unwrap()
            .contains_key(&Field::Group)
    );
    e.values.remove(&Field::Group);
    e.values.insert(Field::Jump, "edge-01".into());
    assert!(e.candidate(&data).err().unwrap().contains_key(&Field::Jump));
    let mut edge = Editor::new(&data, Kind::Host, Some(3));
    edge.values.insert(Field::Jump, "web-01".into());
    assert!(
        edge.candidate(&data)
            .err()
            .unwrap()
            .contains_key(&Field::Jump)
    );
    edge.values.remove(&Field::Jump);
    edge.values.insert(Field::Name, "gateway".into());
    let (updated, _) = edge.candidate(&data).unwrap();
    assert_eq!(updated.connect(0).jump, "gateway");
    assert_eq!(data.connect(0).jump, "edge-01");
}

#[test]
fn renaming_and_removing_a_credential_or_group_preserves_the_rest_of_the_tree() {
    let data = mock::sample();
    let mut e = Editor::new(&data, Kind::Credential, Some(mock::DEPLOY));
    e.values.insert(Field::Name, "Team".into());
    e.values.insert(Field::User, "builder".into());
    let (mut next, _) = e.candidate(&data).unwrap();
    assert_eq!(next.connect(0).user, "builder");
    assert_eq!(
        next.resolve(&next.hosts[&0].profile).user.from.as_deref(),
        Some("Team")
    );
    assert!(next.remove(Kind::Host, 3).is_err());
    next.remove(Kind::Group, mock::EAST).unwrap();
    assert_eq!(next.path(next.hosts[&0].profile.group), "Production");
    assert_eq!(next.connect(0).jump, "");
    next.remove(Kind::Credential, mock::DEPLOY).unwrap();
    assert!(next.profiles().all(|p| p.credential != Some(mock::DEPLOY)));
    assert_eq!(next.connect(0).user, "demo");
}

#[test]
fn a_bad_port_or_credential_does_not_create_the_typed_group() {
    let data = mock::sample();
    let mut e = Editor::new(&data, Kind::Host, Some(1));
    e.values.insert(Field::Group, "Sandbox".into());
    e.values.insert(Field::Credential, "Missing".into());
    e.values.insert(Field::Address, "2001:db8::1".into());
    e.values.insert(Field::Jump, "ops@edge.example:2222".into());
    for port in ["-1", "0", "65536", "22.1", "+22"] {
        e.values.insert(Field::Port, port.into());
        let errors = e.candidate(&data).err().unwrap();
        assert!(errors.contains_key(&Field::Port) && errors.contains_key(&Field::Credential));
    }
    assert!(data.named(Kind::Group, "Sandbox").is_none());
    e.values.remove(&Field::Credential);
    e.values.insert(Field::Port, "65535".into());
    e.values.insert(Field::Tags, "CI, ci , Api, ,API".into());
    let (saved, id) = e.candidate(&data).unwrap();
    assert_eq!(saved.connect(id).addr, "[2001:db8::1]:65535");
    assert_eq!(saved.hosts[&id].tags, ["CI", "Api"]);
    assert_eq!(saved.path(saved.hosts[&id].profile.group), "Sandbox");
}

#[gpui::test]
fn making_a_credential_inside_a_host_draft_returns_to_the_original_field(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    click(cx, "New host");
    cx.simulate_keystrokes("n a s tab s e r v e r tab tab tab tab t e a m down");
    click(cx, "New credential");
    cx.simulate_keystrokes("escape");
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.focus, Field::Credential);
        assert_eq!(e.text(Field::Name), "nas");
        assert_eq!(e.text(Field::Credential), "team");
        assert!(s.ws.catalog.named(Kind::Credential, "team").is_none());
    });
    keys(cx, "cmd-n", "ctrl-n");
    cx.simulate_keystrokes("right tab a l e x enter");
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.focus, Field::Credential);
        let data = &s.ws.catalog;
        let r = data.resolve(&e.profile(data));
        assert_eq!(r.user.text, "alex");
        assert_eq!(r.user.from.as_deref(), Some("team"));
        assert!(data.named(Kind::Host, "nas").is_none());
    });
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        let data = &s.ws.catalog;
        let id = data.named(Kind::Host, "nas").unwrap();
        assert_eq!(data.connect(id).user, "alex");
    });
}

#[test]
fn each_credential_method_requires_only_its_own_fields() {
    let data = mock::sample();
    let mut e = Editor::new(&data, Kind::Credential, None);
    e.values.insert(Field::Name, "Prod deploy".into());
    e.values.insert(Field::Key, "~/.ssh/config.pub".into());
    let errors = e.candidate(&data).err().unwrap();
    assert!(errors.contains_key(&Field::Name) && errors.contains_key(&Field::Key));
    e.values.insert(Field::Name, "New profile".into());
    e.values.insert(Field::Key, "~/.ssh/deploy".into());
    assert!(e.candidate(&data).is_ok());
    e.set_method(Method::Agent);
    assert!(e.candidate(&data).err().unwrap().contains_key(&Field::User));
    e.values.insert(Field::User, "deploy".into());
    let (updated, id) = e.candidate(&data).unwrap();
    assert!(updated.credentials[&id].key.is_empty());
    e.set_method(Method::Password);
    assert!(
        e.candidate(&data)
            .err()
            .unwrap()
            .contains_key(&Field::Password)
    );
    e.focus_on(Field::Password);
    e.replace(0..0, "🔑é");
    assert_eq!(e.text(Field::Password), "••");
    e.set_method(Method::Key);
    assert!(e.text(Field::Password).is_empty());
    assert_eq!(e.text(Field::Key), "~/.ssh/deploy");
}

#[test]
fn invalid_destinations_and_duplicate_names_are_rejected_before_saving() {
    let data = mock::sample();
    let mut e = Editor::new(&data, Kind::Host, Some(0));
    e.values.insert(Field::Name, "WORKER-02".into());
    e.values.insert(Field::Jump, "user@host:70000".into());
    for bad in [
        "host:22",
        "ssh://web",
        "a b",
        "bad..domain",
        "-V",
        "256.1.2.3",
        "user@host",
        "[::1",
    ] {
        e.values.insert(Field::Address, bad.into());
        let errors = e.candidate(&data).err().unwrap();
        assert!(errors.contains_key(&Field::Address), "{bad}");
        assert!(errors.contains_key(&Field::Jump) && errors.contains_key(&Field::Name));
    }
}

#[gpui::test]
fn the_group_pencil_opens_its_editor_without_collapsing_the_tree(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    let row = cx.debug_bounds("Production").unwrap();
    cx.simulate_mouse_move(row.center(), None, Modifiers::default());
    cx.run_until_parked();
    click(cx, "Edit group Production");
    shell.read_with(cx, |s, _| {
        let editor = s.editor.as_ref().unwrap();
        assert_eq!(editor.id, Some(mock::PRODUCTION));
        assert!(!s.ws.collapsed.contains(&mock::PRODUCTION));
    });
    cx.simulate_keystrokes("escape");
    click(cx, "Edit host web-01");
    click(cx, "Delete");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert!(s.ws.catalog.hosts.contains_key(&0));
        assert!(s.editor.is_some());
        assert_eq!(s.ws.sessions.len(), 3);
    });
}

#[gpui::test]
fn composition_and_paste_respect_the_selection_and_never_paste_a_private_key(
    cx: &mut TestAppContext,
) {
    use gpui::{ClipboardItem, EntityInputHandler};
    let (shell, cx) = cx.add_window_view(Shell::new);
    click(cx, "New host");
    cx.update(|w, cx| {
        shell.update(cx, |s, cx| {
            s.replace_text_in_range(None, "🌐", w, cx);
            s.replace_and_mark_text_in_range(None, "a", Some(1..1), w, cx);
            s.replace_text_in_range(None, "á", w, cx);
            assert_eq!(s.selected_text_range(false, w, cx).unwrap().range, 3..3);
        });
        cx.write_to_clipboard(ClipboardItem::new_string("db".into()));
    });
    cx.simulate_keystrokes("shift-left");
    keys(cx, "cmd-v", "ctrl-v");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.editor.as_ref().unwrap().text(Field::Name), "🌐db")
    });
    click(cx, "Private key path");
    cx.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(
            "-----BEGIN OPENSSH PRIVATE KEY-----\nexample".into(),
        ))
    });
    keys(cx, "cmd-v", "ctrl-v");
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.text(Field::Key), "");
        assert!(e.errors.contains_key(&Field::Key));
        assert!(s.ws.sessions[&1].input.is_empty());
    });
}

#[gpui::test]
fn an_invalid_jump_gets_scrolled_into_view_at_the_minimum_size(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.simulate_resize(gpui::size(px(740.), px(470.)));
    keys(cx, "cmd-n", "ctrl-shift-n");
    cx.simulate_keystrokes("shift-tab shift-tab b a d space h o p enter");
    cx.simulate_keystrokes("w e b tab h o s t enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.editor.as_ref().unwrap().focus, Field::Jump)
    });
    let jump = cx.debug_bounds("Jump host").unwrap();
    assert!(jump.bottom() < cx.debug_bounds("Save").unwrap().top());
    cx.simulate_keystrokes("b a s t i o n enter");
    shell.read_with(cx, |s, _| {
        let id = s.ws.catalog.named(Kind::Host, "web").unwrap();
        assert_eq!(s.ws.catalog.connect(id).jump, "bastion");
    });
}

#[gpui::test]
fn ssh_diagnostics_can_be_opened_without_typing_into_the_session(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.simulate_keystrokes("l s");
    keys(cx, "cmd-shift-i", "ctrl-shift-i");
    cx.simulate_keystrokes("a b c");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Diagnostics));
        assert_eq!(s.ws.sessions[&1].input, "ls");
    });
    cx.simulate_keystrokes("escape");
    click(cx, "Show SSH status");
    click(cx, "Done");
    keys(cx, "cmd-shift-p", "ctrl-shift-p");
    cx.simulate_keystrokes("o p e n s s h enter");
    shell.read_with(cx, |s, _| assert_eq!(s.overlay, Some(Overlay::Diagnostics)));
    cx.simulate_keystrokes("enter");
    click(cx, "Settings");
    click(cx, "OpenSSH diagnostics");
    cx.simulate_keystrokes("escape");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Settings));
        assert_eq!(s.ws.sessions[&1].input, "ls");
    });
}

#[gpui::test]
fn choosing_an_ssh_destination_always_reviews_before_starting_a_process(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    keys(cx, "cmd-shift-o", "ctrl-shift-o");
    cx.simulate_keystrokes("w e b - 0 1 enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Review(0, None)));
        assert!(s.terminals.is_empty());
    });
    cx.simulate_keystrokes("escape");
    click(cx, "Connect via SSH");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert!(s.connect_error.is_some());
        assert_eq!(s.ws.active(), Some(1));
        assert!(s.terminals.is_empty());
    });
}

/// The session that a confirmed review opens, once ssh has been asked for its
/// settings.
pub(crate) fn opened(
    shell: &gpui::Entity<Shell>,
    cx: &mut VisualTestContext,
) -> gpui::Entity<omassh_terminal::TerminalView> {
    let start = std::time::Instant::now();
    loop {
        cx.run_until_parked();
        if let Some(view) = shell.read_with(cx, |s, _| s.terminal().cloned()) {
            return view;
        }
        assert!(start.elapsed().as_secs() < 20, "no session opened");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[gpui::test]
#[ignore = "requires OpenSSH, a local PTY and loopback"]
fn interactive_openssh_survives_detach_and_propagates_resize_and_exit(cx: &mut TestAppContext) {
    use crate::catalog::{Host, Profile};
    use omassh_loopback::{CLIENT, Login, Server};
    use std::time::{Duration, Instant};
    let dir = omassh_loopback::scratch();
    let scratch = dir.path();
    let server = Server::start(scratch, Login::Key);
    let port = server.port;
    cx.executor().allow_parking();
    cx.update(omassh_terminal::init);
    let (shell, cx) = cx.add_window_view(Shell::new);
    // Behind other windows, even the open session turns unread when the
    // remote prompt arrives late.
    cx.update(|window, _| window.activate_window());
    let report = crate::openssh::isolated_report();
    assert_eq!(
        report.client.as_ref().unwrap().executable,
        std::path::Path::new(CLIENT)
    );
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.ssh = Some(report);
            s.test_config = Some(scratch.join("ssh_config"));
            let id = s.ws.catalog.allocate();
            s.ws.catalog.put_host(
                id,
                Host {
                    name: "loopback".into(),
                    addr: "127.0.0.1".into(),
                    port: Some(port),
                    profile: Profile {
                        user: "tester".into(),
                        key: scratch.join("test-key").to_string_lossy().into_owned(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            );
            cx.notify();
        })
    });
    click(cx, "Connect with OpenSSH");
    cx.simulate_keystrokes("l o o p b a c k enter");
    let jump = format!("tester@fixture-jump:{port}");
    let denied = format!("untrusted@fixture-jump:{port}");
    let original_keys = std::fs::read(scratch.join("known_hosts")).unwrap();
    use crate::probe::Status;
    for (address, route, expected) in [
        ("127.0.0.1", jump.as_str(), Some(Status::ViaJump)),
        ("fixture-destination", "", Some(Status::ViaJump)),
        (
            "127.0.0.1",
            denied.as_str(),
            Some(Status::Unknown("Check jump login")),
        ),
        ("127.0.0.1", "", None),
    ] {
        cx.update(|_, cx| {
            shell.update(cx, |s, cx| {
                let Some(Overlay::Review(id, _)) = s.overlay else {
                    panic!()
                };
                let host = s.ws.catalog.hosts.get_mut(&id).unwrap();
                host.addr = address.into();
                host.port = (address == "127.0.0.1").then_some(port);
                host.profile.jump = route.into();
                s.dispatch(crate::Cmd::Show(Overlay::Review(id, None)), cx);
                assert!(s.reachability.is_none() && s.checking.is_none());
            })
        });
        cx.simulate_keystrokes("p");
        let start = Instant::now();
        loop {
            cx.run_until_parked();
            if let Some(status) = shell.read_with(cx, |s, _| s.reachability) {
                if let Some(expected) = expected {
                    assert_eq!(status, expected, "checking {address} via {route}")
                } else {
                    assert!(matches!(status, Status::Open(_)))
                }
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(10));
        }
        shell.read_with(cx, |s, _| {
            assert!(s.terminals.is_empty() && s.history.is_empty())
        });
    }
    assert_eq!(
        original_keys,
        std::fs::read(scratch.join("known_hosts")).unwrap()
    );
    click(cx, "Connect now");
    let view = opened(&shell, cx);
    let wait = |cx: &mut VisualTestContext, expected: &str| {
        let start = Instant::now();
        loop {
            cx.run_until_parked();
            let text = view.read_with(cx, |t, _| t.visible_text());
            if text.contains(expected) {
                return text;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "missing {expected} in {text}"
            );
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    wait(cx, "omassh $");
    // This fixture starts a plain interactive shell without bracketed paste.
    // A script containing a newline must not accidentally submit a command.
    view.update(cx, |t, cx| {
        assert!(t.paste_snippet("echo one\necho two", cx).is_err())
    });
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            let id = s.ws.catalog.allocate();
            s.ws.catalog.snippets.insert(
                id,
                crate::catalog::Snippet {
                    name: "Paste test".into(),
                    script: "echo paste-\n".into(),
                },
            );
            s.dispatch(crate::Cmd::Show(Overlay::Snippets), cx);
        })
    });
    keys(cx, "cmd-p", "ctrl-p");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert!(matches!(s.overlay, Some(Overlay::Snippets)))
    });
    keys(cx, "cmd-enter", "ctrl-enter");
    shell.read_with(cx, |s, _| assert!(s.overlay.is_none()));
    wait(cx, "echo paste-");
    cx.simulate_input("confirmed");
    cx.simulate_keystrokes("enter");
    wait(cx, "\npaste-confirmed\n");
    // Taken for Ctrl+C, this would throw the line away.
    cx.simulate_input("echo zosta");
    altgr(cx, "c", "ć");
    cx.simulate_keystrokes("enter");
    wait(cx, "\nzostać\n");
    cx.simulate_input(
        "token=omassh; printf 'tty=%s %s\\n' \"$TERM\" \"$(tty)\"; stty size; echo ready-$token",
    );
    cx.simulate_keystrokes("enter");
    let before = wait(cx, "ready-omassh");
    assert!(before.contains("tty=xterm-256color /dev/"));
    let dimensions = |screen: &str| {
        screen
            .lines()
            .filter_map(|l| l.split_once(' '))
            .filter_map(|(h, w)| Some((h.parse::<usize>().ok()?, w.parse::<usize>().ok()?)))
            .next_back()
    };
    let original = dimensions(&before).expect("pty dimensions");
    cx.simulate_input("printf 'marker-%s\\n' one two three");
    cx.simulate_keystrokes("enter");
    wait(cx, "marker-three");
    keys(cx, "cmd-f", "ctrl-shift-f");
    cx.simulate_input("marker-");
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.overlay, Some(Overlay::Find(4)));
        let result = s.terminal().unwrap().read(cx).find_status;
        assert_eq!((result.current, result.total), (1, 4));
    });
    keys(cx, "cmd-g", "enter");
    assert_eq!(view.read_with(cx, |t, _| t.find_status.current), 2);
    keys(cx, "cmd-shift-g", "shift-enter");
    assert_eq!(view.read_with(cx, |t, _| t.find_status.current), 1);
    // A remote job continues to produce output with the find bar open.
    view.update(cx, |t, cx| t.input(b"echo mar'ker-'live\r", cx));
    wait(cx, "marker-live");
    assert_eq!(view.read_with(cx, |t, _| t.find_status.total), 5);
    keys(cx, "cmd-a", "ctrl-a");
    cx.simulate_input("unrelated-query");
    assert_eq!(view.read_with(cx, |t, _| t.find_status.total), 0);
    cx.simulate_keystrokes("escape");
    assert_eq!(view.read_with(cx, |t, _| t.find_status.total), 0);
    assert!(
        !view
            .read_with(cx, |t, _| t.visible_text())
            .contains("unrelated-query")
    );
    // Rebind a function key while an unsent line is on the remote PTY.
    // Both the preview and the recorder must leave that line intact.
    cx.simulate_input("echo after-");
    keys(cx, "cmd-,", "ctrl-,");
    cx.simulate_keystrokes("down escape");
    keys(cx, "cmd-,", "ctrl-,");
    cx.simulate_keystrokes("tab enter f8 escape f8");
    shell.read_with(cx, |s, _| assert_eq!(s.overlay, Some(Overlay::Commands)));
    cx.simulate_keystrokes("escape");
    keys(cx, "cmd-,", "ctrl-,");
    cx.simulate_keystrokes("tab");
    click(cx, "Restore shortcut");
    cx.simulate_keystrokes("escape");
    cx.simulate_input("$token");
    cx.simulate_keystrokes("enter");
    wait(cx, "after-omassh");
    keys(cx, "cmd-w", "ctrl-shift-w");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.location(4), None));
    view.update(cx, |t, cx| t.input(b"echo detached-$token\r", cx));
    wait(cx, "detached-omassh");
    shell.read_with(cx, |s, _| assert!(s.ws.sessions[&4].unread));
    keys(cx, "cmd-shift-a", "ctrl-shift-a");
    cx.simulate_keystrokes("l o o p b a c k space");
    shell.read_with(cx, |s, _| {
        assert!(s.activity.peeking(4));
        assert!(s.ws.sessions[&4].unread);
        assert!(s.ws.location(4).is_none());
    });
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.active(), Some(4)));
    keys(cx, "cmd-shift-a", "ctrl-shift-a");
    shell.read_with(cx, |s, _| assert!(s.ws.location(4).is_none()));
    click(cx, "Switch to loopback session 4");
    shell.read_with(cx, |s, _| assert!(!s.ws.sessions[&4].unread));
    keys(cx, "cmd-b", "ctrl-shift-b");
    keys(cx, "cmd-shift-p", "ctrl-shift-p");
    cx.simulate_keystrokes("e c h o escape");
    // On Windows ssh hears of a new size beside the keys, not in line with
    // them, so the first answer can still be the old one.
    let mut wider = false;
    for attempt in 1..=20 {
        cx.simulate_input(&format!("stty size; echo $token-alive{attempt}"));
        cx.simulate_keystrokes("enter");
        let after = wait(cx, &format!("omassh-alive{attempt}"));
        assert!(!after.contains("echostty"));
        wider = dimensions(&after).unwrap().1 > original.1;
        if wider {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(wider);
    cx.simulate_input("printf '\\033]52;c;YmFk\\007'; echo $((21*2))");
    cx.simulate_keystrokes("enter");
    wait(cx, "\n42\n");
    assert!(cx.read_from_clipboard().is_none());
    cx.simulate_keystrokes("e x i t enter");
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if let Some(exit) = view.read_with(cx, |t, _| t.exit) {
            assert_eq!(exit.0, Some(0));
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(15));
    }
    click(cx, "Close ended session");
    shell.read_with(cx, |s, _| {
        assert!(s.terminals.is_empty() && !s.ws.sessions.contains_key(&4))
    });

    // Remove trust from this test alone. A new connection must let OpenSSH
    // reject the host and retain the explanation on screen.
    std::fs::write(scratch.join("known_hosts"), "").unwrap();
    keys(cx, "cmd-shift-o", "ctrl-shift-o");
    cx.simulate_keystrokes("l o o p b a c k enter enter");
    let rejected = opened(&shell, cx);
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if let Some(exit) = rejected.read_with(cx, |t, _| t.exit) {
            assert_eq!(exit.0, Some(255));
            let output = rejected.read_with(cx, |t, _| t.visible_text());
            assert!(output.contains("Host key verification failed"));
            assert!(!output.contains("omassh $"));
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(15));
    }
    server.stop();
}

fn add_snippet(shell: &gpui::Entity<Shell>, cx: &mut VisualTestContext, script: &str) -> usize {
    shell.update(cx, |s, cx| {
        let id = s.ws.catalog.allocate();
        s.ws.catalog.snippets.insert(
            id,
            crate::catalog::Snippet {
                name: "Work".into(),
                script: script.into(),
            },
        );
        cx.notify();
        id
    })
}

#[gpui::test]
fn a_snippet_chosen_for_login_is_reviewed_skipped_once_and_cleared_when_deleted(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    let snippet = add_snippet(&shell, cx, "cd /srv/api\nls");
    let edit = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            shell.update(cx, |s, cx| {
                s.dispatch(crate::Cmd::Edit(Kind::Host, Some(0)), cx);
                s.editor.as_mut().unwrap().focus_on(Field::AtLogin);
            })
        });
        cx.run_until_parked();
    };
    edit(cx);
    cx.simulate_keystrokes("n o p e enter");
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert!(e.errors.contains_key(&Field::AtLogin));
    });
    cx.simulate_keystrokes("ctrl-u down enter enter");
    shell.read_with(cx, |s, _| {
        assert!(s.editor.is_none());
        assert_eq!(s.ws.catalog.hosts[&0].profile.at_login, Some(snippet));
    });
    // Opening it again and saving changes nothing.
    edit(cx);
    cx.simulate_keystrokes("enter");
    let review = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            shell.update(cx, |s, cx| {
                s.dispatch(crate::Cmd::Show(Overlay::Review(0, None)), cx)
            })
        });
        cx.run_until_parked();
    };
    review(cx);
    click(cx, "Skip once");
    cx.run_until_parked();
    assert!(cx.debug_bounds("Run it").is_some());
    cx.simulate_keystrokes("s");
    shell.read_with(cx, |s, _| assert!(!s.skip_snippet));
    cx.simulate_keystrokes("s escape");
    review(cx);
    shell.read_with(cx, |s, _| assert!(!s.skip_snippet));
    cx.simulate_keystrokes("escape");

    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.dispatch(crate::Cmd::Show(Overlay::Snippets), cx)
        })
    });
    keys(cx, "cmd-shift-backspace", "ctrl-shift-backspace");
    keys(cx, "cmd-enter", "ctrl-enter");
    shell.read_with(cx, |s, _| {
        assert!(s.ws.catalog.snippets.is_empty());
        assert_eq!(s.ws.catalog.hosts[&0].profile.at_login, None);
    });
}

#[gpui::test]
#[ignore = "requires OpenSSH, a local PTY and loopback"]
fn a_login_snippet_waits_for_the_password_and_leaves_the_shell_where_it_went(
    cx: &mut TestAppContext,
) {
    use crate::catalog::{Credential, Host, Method, Profile};
    use omassh_loopback::{Login, Server};
    use std::time::{Duration, Instant};
    let dir = omassh_loopback::scratch();
    let scratch = dir.path();
    let server = Server::start(scratch, Login::Password);
    // The other tests have nobody to answer. Here ssh has to ask.
    let config = scratch.join("ssh_config");
    let asks = std::fs::read_to_string(&config)
        .unwrap()
        .replace("BatchMode yes", "BatchMode no");
    std::fs::write(&config, asks).unwrap();
    cx.executor().allow_parking();
    cx.update(omassh_terminal::init);
    let (shell, cx) = cx.add_window_view(Shell::new);
    let snippet = add_snippet(&shell, cx, "cd / && echo \"now in $PWD\"\n");
    shell.update(cx, |s, cx| {
        s.ssh = Some(crate::openssh::isolated_report());
        s.test_config = Some(config);
        let data = &mut s.ws.catalog;
        let login = data.allocate();
        data.credentials.insert(
            login,
            Credential {
                name: "Loopback".into(),
                method: Method::Password,
                user: "tester".into(),
                ..Default::default()
            },
        );
        let id = data.allocate();
        data.put_host(
            id,
            Host {
                name: "loopback".into(),
                addr: "127.0.0.1".into(),
                port: Some(server.port),
                profile: Profile {
                    credential: Some(login),
                    at_login: Some(snippet),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        cx.notify();
    });
    let connect = |cx: &mut VisualTestContext, keys: &str| {
        let before = shell.read_with(cx, |s, _| s.ws.active());
        click(cx, "Connect with OpenSSH");
        cx.simulate_keystrokes("l o o p b a c k enter");
        cx.simulate_keystrokes(keys);
        let start = Instant::now();
        while shell.read_with(cx, |s, _| s.ws.active()) == before {
            assert!(start.elapsed() < Duration::from_secs(20), "no session");
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
        opened(&shell, cx)
    };
    let view = connect(cx, "enter");
    let wait = |cx: &mut VisualTestContext, expected: &str| {
        let start = Instant::now();
        loop {
            // The time a prompt gets to settle is on the test's own clock.
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
            let text = view.read_with(cx, |t, _| t.visible_text());
            if text.contains(expected) {
                return text;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "missing {expected} in {text}"
            );
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    wait(cx, "password:");
    click(cx, "Run now");
    let problem = view.read_with(cx, |t, _| t.at_login().unwrap().problem);
    assert!(problem.unwrap().starts_with("Answer the question"));
    cx.simulate_input(&server.password);
    cx.simulate_keystrokes("enter");
    wait(cx, "\nnow in /\n");
    cx.run_until_parked();
    assert!(cx.debug_bounds("Run now").is_none());
    cx.simulate_input("echo \"still $PWD\"");
    cx.simulate_keystrokes("enter");
    let screen = wait(cx, "\nstill /\n");
    assert_eq!(screen.matches("\nnow in /\n").count(), 1, "{screen}");

    let skipped = connect(cx, "s enter");
    skipped.read_with(cx, |t, _| assert!(t.at_login().is_none()));
    server.stop();
}

#[gpui::test]
fn saved_hosts_groups_and_inline_credentials_reopen_in_a_new_workspace(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_owned();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut s = Shell::new(window, cx);
        (s.database, s.ws) = crate::library::Database::open(Some(&path));
        s
    });
    shell.read_with(cx, |s, _| {
        assert!(s.ws.catalog.hosts.is_empty() && s.ws.sessions.is_empty())
    });
    keys(cx, "cmd-n", "ctrl-shift-n");
    cx.simulate_keystrokes("w e b tab h o s t tab 2 2 2 2 tab l a b tab a p i tab");
    keys(cx, "cmd-n", "ctrl-n");
    cx.simulate_keystrokes("t e a m tab right tab d e v");
    keys(cx, "cmd-s", "ctrl-s");
    cx.run_until_parked();
    shell.read_with(cx, |s, _| {
        assert_eq!(s.editor.as_ref().unwrap().text(Field::Credential), "team")
    });
    keys(cx, "cmd-s", "ctrl-s");
    cx.run_until_parked();
    let (db, ws) = crate::library::Database::open(Some(dir.path()));
    let id = ws.catalog.named(Kind::Host, "web").unwrap();
    assert_eq!(ws.catalog.connect(id).user, "dev");
    assert_eq!(ws.catalog.connect(id).addr, "host:2222");
    assert_eq!(ws.catalog.hosts[&id].tags, ["api"]);
    assert_eq!(ws.catalog.path(ws.catalog.hosts[&id].profile.group), "lab");
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            (s.database, s.ws) = (db, ws);
            cx.notify();
        })
    });
    cx.run_until_parked();
    click(cx, "web");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Review(id, None)));
        assert!(s.ws.sessions.is_empty());
    });
    cx.simulate_keystrokes("escape");
    let row = cx.debug_bounds("web").unwrap();
    cx.simulate_mouse_move(row.center(), None, Modifiers::default());
    cx.run_until_parked();
    click(cx, "Edit host web");
    click(cx, "Delete");
    click(cx, "Confirm delete");
    cx.run_until_parked();
    let (_, after) = omassh_core::store::Store::open(dir.path()).unwrap();
    assert!(after.hosts.is_empty());
    assert_eq!(after.credentials.len(), 1);
    assert_eq!(after.groups.len(), 1);
}

#[gpui::test]
fn failed_persistence_keeps_the_draft_and_its_new_group_out_of_the_sidebar(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_owned();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut s = Shell::new(window, cx);
        (s.database, s.ws) = crate::library::Database::open(Some(&path));
        s
    });
    keys(cx, "cmd-n", "ctrl-shift-n");
    cx.simulate_keystrokes("w e b tab h o s t tab tab l a b");
    let (mut db, mut data) = omassh_core::store::Store::open(dir.path()).unwrap();
    db.save(&mut data, None, &omassh_core::vault::System)
        .unwrap();
    click(cx, "Save");
    cx.run_until_parked();
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert!(e.save_error.is_some());
        assert_eq!(e.text(Field::Group), "lab");
        assert!(s.ws.catalog.groups.is_empty() && s.ws.catalog.hosts.is_empty());
    });
}

/// "Restore a backup and restart" is what Omassh tells someone whose catalog
/// cannot be read, so one has to exist, and it has to open. The copy is taken
/// before a newly installed version can write anything of its own.
#[test]
fn a_launch_keeps_the_catalog_it_found_and_that_copy_opens_on_its_own() {
    use omassh_core::{store::Store, vault::System};
    let dir = tempfile::tempdir().unwrap();
    let spare = dir.path().join("catalog.sqlite3.1");

    // A profile created a moment ago has nothing worth keeping.
    let (mut db, mut data) = Store::open(dir.path()).unwrap();
    assert!(!spare.exists());
    let id = data.allocate();
    data.groups.insert(
        id,
        omassh_core::catalog::Group {
            name: "Lab".into(),
            ..Default::default()
        },
    );
    db.save(&mut data, None, &System).unwrap();

    // The next launch keeps what it found, before it changes anything.
    let (_, found) = Store::open(dir.path()).unwrap();
    assert!(spare.exists());
    assert!(found == data);

    // Launching again with nothing changed does not push it out.
    let again = std::fs::metadata(&spare).unwrap().modified().unwrap();
    Store::open(dir.path()).unwrap();
    assert_eq!(
        std::fs::metadata(&spare).unwrap().modified().unwrap(),
        again
    );

    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::copy(&spare, elsewhere.path().join("catalog.sqlite3")).unwrap();
    let (_, restored) = Store::open(elsewhere.path()).unwrap();
    assert!(restored == data, "a kept catalog must open on its own");
    assert_eq!(restored.groups[&id].name, "Lab");
}

#[test]
fn selecting_and_replacing_unicode_password_characters_never_exposes_them_in_the_form() {
    let data = crate::catalog::Catalog::default();
    let mut e = Editor::new(&data, Kind::Credential, None);
    e.set_method(Method::Password);
    e.focus_on(Field::Password);
    e.replace(0..0, "œ🐳雪");
    e.replace(3..6, "aé");
    assert_eq!(e.password.as_str(), "œaé雪");
    assert_eq!(e.text(Field::Password), "••••");
    e.set_method(Method::Agent);
    assert!(e.password.is_empty());
}

#[gpui::test]
fn the_session_switcher_restores_a_detached_pane_without_a_new_connection(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-w cmd-shift-s"
    } else {
        "ctrl-shift-w ctrl-shift-s"
    });
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Sessions));
        assert_eq!(s.ws.location(1), None);
    });
    cx.simulate_keystrokes("w e b enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.active(), Some(1));
        assert_eq!(s.ws.sessions.len(), 3);
        assert_eq!(s.overlay, None);
    });
}

#[gpui::test]
fn rename_and_unified_search_keep_the_host_identity_and_original_session(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    keys(cx, "cmd-shift-m", "ctrl-shift-m");
    cx.simulate_input("Build logs");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, None);
        assert_eq!(s.ws.sessions[&1].title(), "Build logs");
        assert_eq!(s.ws.sessions[&1].connection.name, "web-01");
        assert_eq!(s.ws.catalog.hosts[&0].name, "web-01");
    });
    keys(cx, "cmd-w", "ctrl-shift-w");
    keys(cx, "cmd-k", "ctrl-shift-k");
    cx.simulate_input("build logs");
    shell.read_with(cx, |s, cx| {
        let choices = s.choices(cx);
        assert_eq!(choices[0].cmd, crate::Cmd::Focus(1));
        assert!(choices[0].hint.contains("Detached"));
    });
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.active(), Some(1));
        assert_eq!(s.ws.sessions.len(), 3);
    });
    click(cx, "Rename session");
    cx.simulate_input(&"x".repeat(65));
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| assert_eq!(s.overlay, Some(Overlay::Rename(1))));
    cx.simulate_keystrokes("escape");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.ws.sessions[&1].title(), "Build logs")
    });
    keys(cx, "cmd-shift-m", "ctrl-shift-m");
    cx.simulate_keystrokes("backspace enter");
    shell.read_with(cx, |s, _| assert_eq!(s.ws.sessions[&1].title(), "web-01"));
}

#[gpui::test]
fn unread_output_is_coalesced_and_clears_only_when_its_pane_is_focused(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    shell.update(cx, |s, cx| {
        s.window_active = true;
        assert!(!s.record_output(1));
        assert!(s.record_output(2));
        assert!(!s.record_output(2));
        s.dispatch(crate::Cmd::Detach(3), cx);
        assert!(s.record_output(3));
        s.dispatch(crate::Cmd::Show(Overlay::Sessions), cx);
        s.query = "unread".into();
        assert_eq!(s.choices(cx).len(), 2);
        s.dispatch(crate::Cmd::Focus(2), cx);
        assert!(!s.ws.sessions[&2].unread);
        assert!(s.ws.sessions[&3].unread);
        s.window_active = false;
        assert!(s.record_output(2));
        s.dispatch(crate::Cmd::Focus(3), cx);
        assert!(!s.ws.sessions[&3].unread);
    });
}

#[gpui::test]
fn browsing_for_a_key_validates_the_file_without_saving_the_draft(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test");
    let public = dir.path().join("test.pub");
    std::fs::write(&path, "-----BEGIN OPENSSH PRIVATE KEY-----\ndummy").unwrap();
    std::fs::write(&public, "ssh-ed25519 fixture").unwrap();
    let (shell, cx) = cx.add_window_view(Shell::new);
    for kind in [Kind::Host, Kind::Group, Kind::Credential] {
        cx.update(|_, cx| shell.update(cx, |s, cx| s.dispatch(crate::Cmd::Edit(kind, None), cx)));
        cx.run_until_parked();
        click(cx, "Browse for private key");
        cx.simulate_path_prompt_response(|_| Some(vec![public.clone()]));
        cx.run_until_parked();
        shell.read_with(cx, |s, _| {
            let e = s.editor.as_ref().unwrap();
            assert!(e.save_error.is_some());
            assert_eq!(e.value(Field::Key), "");
        });
        keys(cx, "cmd-o", "ctrl-o");
        cx.simulate_path_prompt_response(|_| Some(vec![path.clone()]));
        cx.run_until_parked();
        shell.read_with(cx, |s, _| {
            let e = s.editor.as_ref().unwrap();
            assert_eq!(e.value(Field::Key), path.to_str().unwrap());
            assert!(e.save_error.is_none());
            assert_eq!(e.focus, Field::Key);
        });
        cx.simulate_keystrokes("escape");
    }
}

#[gpui::test]
#[ignore = "requires ssh-keygen and a local PTY"]
fn keygen_uses_an_ephemeral_terminal_and_only_fills_in_the_path(cx: &mut TestAppContext) {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("encrypted test");
    cx.executor().allow_parking();
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.dispatch(crate::Cmd::Edit(Kind::Host, None), cx);
            let e = s.editor.as_mut().unwrap();
            e.values.insert(
                Field::Key,
                dir.path().join("draft").to_string_lossy().into_owned(),
            );
            e.focus_on(Field::Key);
        })
    });
    cx.run_until_parked();
    let start = |cx: &mut VisualTestContext| {
        keys(cx, "cmd-g", "ctrl-g");
        cx.simulate_new_path_selection(|_| Some(path.clone()));
        cx.run_until_parked();
        shell.read_with(cx, |s, _| {
            s.keygen.as_ref().unwrap().terminal().unwrap().clone()
        })
    };
    let _ = start(cx);
    cx.simulate_keystrokes("escape");
    assert!(!path.exists());
    shell.read_with(cx, |s, _| {
        assert!(s.keygen.is_none());
        assert!(
            s.editor
                .as_ref()
                .unwrap()
                .value(Field::Key)
                .ends_with("draft")
        );
    });
    let view = start(cx);
    for message in ["passphrase", "again", "finished"] {
        let before = Instant::now();
        loop {
            cx.run_until_parked();
            let text = view.read_with(cx, |t, _| t.visible_text());
            assert!(!text.contains("fixture-only"));
            if message == "finished" {
                if shell.read_with(cx, |s, _| s.keygen.as_ref().is_some_and(|g| g.done())) {
                    break;
                }
            } else if text.contains(message) {
                cx.simulate_input("fixture-only");
                cx.simulate_keystrokes("enter");
                break;
            }
            assert!(
                before.elapsed() < Duration::from_secs(20),
                "waiting for {message}, showing {text:?}"
            );
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    let public = std::fs::read_to_string(path.with_extension("pub")).unwrap();
    assert!(public.starts_with("ssh-ed25519 "));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    shell.read_with(cx, |s, _| {
        assert!(s.terminals.is_empty());
        assert!(s.history.is_empty());
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.value(Field::Key), path.to_str().unwrap());
        assert!(!e.values.values().any(|v| v.contains("fixture-only")));
    });
    click(cx, "Copy public key");
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            public.trim()
        )
    });
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| assert!(s.keygen.is_none() && s.editor.is_some()));
}

#[gpui::test]
fn history_search_reviews_current_host_and_clears_only_on_confirmation(cx: &mut TestAppContext) {
    use crate::{
        catalog::{Host, Profile},
        library::Database,
    };
    let dir = tempfile::tempdir().unwrap();
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            (s.database, s.ws) = Database::open(Some(dir.path()));
            let id = s.ws.catalog.allocate();
            s.ws.catalog.put_host(
                id,
                Host {
                    name: "old".into(),
                    addr: "127.0.0.1".into(),
                    profile: Profile {
                        user: "tester".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            );
            let Database::Local(store) = &mut s.database else {
                panic!()
            };
            store
                .save(&mut s.ws.catalog, None, &omassh_core::vault::System)
                .unwrap();
            let snapshot = s.ws.catalog.connect(id);
            s.record_launch(id, &snapshot, true);
            s.ws.catalog.hosts.get_mut(&id).unwrap().name = "renamed".into();
            cx.notify();
        })
    });
    keys(cx, "cmd-y", "ctrl-shift-y");
    cx.simulate_keystrokes("r e n a m e d");
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.overlay, Some(Overlay::History));
        let choices = s.choices(cx);
        assert_eq!(choices.len(), 1);
        assert!(choices[0].label.contains("old"));
        assert!(choices[0].hint.contains("External"));
    });
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Review(0, None)));
        assert!(s.ws.sessions.is_empty() && s.checking.is_none());
    });
    cx.simulate_keystrokes("escape");
    click(cx, "Connection history");
    click(cx, "Clear connection history");
    cx.simulate_keystrokes("escape");
    shell.read_with(cx, |s, _| assert_eq!(s.history.len(), 1));
    click(cx, "Clear connection history");
    keys(cx, "cmd-enter", "ctrl-enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::History));
        assert!(s.history.is_empty());
        assert_eq!(s.ws.catalog.hosts.len(), 1);
    });
}

#[gpui::test]
fn tunnel_editor_validates_switches_direction_and_reviews_without_connecting(
    cx: &mut TestAppContext,
) {
    use omassh_core::tunnel::Forward;
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.dispatch(crate::Cmd::Show(Overlay::Tunnels), cx)
        })
    });
    cx.run_until_parked();
    keys(cx, "cmd-n", "ctrl-n");
    cx.simulate_keystrokes("tab right tab");
    cx.simulate_input("65536");
    cx.simulate_keystrokes("enter");
    shell.read_with(cx, |s, _| {
        let e = s.editor.as_ref().unwrap();
        assert_eq!(e.forward, Forward::Remote);
        assert_eq!(e.focus, Field::Listen);
        assert!(e.errors.contains_key(&Field::Destination));
        assert!(s.ws.catalog.tunnels.is_empty());
    });
    cx.simulate_input("8080");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("[::1]:3000");
    cx.simulate_keystrokes("enter");
    let id = shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::Tunnels));
        let (&id, rule) = s.ws.catalog.tunnels.iter().next().unwrap();
        assert_eq!(rule.spec().unwrap(), "127.0.0.1:8080:[::1]:3000");
        id
    });
    cx.simulate_keystrokes("8 0 8 0 enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, Some(Overlay::TunnelReview(id)));
        assert!(s.held_tunnel(id).is_none() && s.history.is_empty());
    });
    cx.simulate_keystrokes("escape");
    keys(cx, "cmd-e", "ctrl-e");
    click(cx, "Dynamic");
    keys(cx, "cmd-s", "ctrl-s");
    shell.read_with(cx, |s, _| {
        let t = &s.ws.catalog.tunnels[&id];
        assert_eq!(t.kind, Forward::Dynamic);
        assert!(t.dest.is_empty());
        assert_eq!(t.spec().as_deref(), Some("127.0.0.1:8080"));
    });
    keys(
        cx,
        "cmd-e cmd-shift-backspace enter",
        "ctrl-e ctrl-shift-backspace enter",
    );
    shell.read_with(cx, |s, _| assert!(s.ws.catalog.tunnels.is_empty()));
}

#[gpui::test]
fn a_local_shell_opens_a_pane_of_its_own_with_no_host_to_edit(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    shell.update(cx, |s, cx| s.dispatch(super::Cmd::Local, cx));
    shell.read_with(cx, |s, cx| {
        let id = s.ws.active().expect("a pane for the shell");
        assert!(s.ws.is_local(id));
        assert_eq!(s.ws.sessions[&id].title(), "Local");
        assert_eq!(s.ws.sessions[&id].host, None);
        assert!(s.warning.is_none());
        // There is no host behind this pane, so nothing offers to edit one.
        assert_eq!(s.ws.host(), None);
        assert_eq!(s.edit_selected(cx), None);
    });
}

#[gpui::test]
fn splitting_a_local_pane_opens_another_shell_rather_than_a_host_review(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    shell.update(cx, |s, cx| {
        s.dispatch(super::Cmd::Local, cx);
        s.dispatch(super::Cmd::Split(super::Axis::Right), cx);
    });
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, None);
        let space = s.ws.space();
        let ids = space.tabs[space.current].layout.ids();
        assert_eq!(ids.len(), 2);
        assert!(ids.iter().all(|id| s.ws.is_local(*id)));
    });
}
