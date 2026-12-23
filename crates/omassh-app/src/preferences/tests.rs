use super::*;
use crate::theme::Settings;
use gpui::{Modifiers, TestAppContext, VisualTestContext};
use std::fs;

fn paths(root: &std::path::Path) -> Paths {
    Paths {
        root: root.into(),
        omarchy: vec![root.join("current/theme/colors.toml")],
    }
}

#[test]
fn palette_roundtrip_preserves_panel_and_terminal_colors_and_never_replaces_a_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = paths(tmp.path());
    for id in palette::PRESETS {
        let p = Palette::preset(id);
        assert_eq!(Palette::parse(&p.export()).unwrap(), p);
    }
    let first = Palette::preset("paper");
    let (_, a) = paths.duplicate(first).unwrap();
    let (_, b) = paths.duplicate(Palette::preset("ink")).unwrap();
    assert_ne!(a, b);
    assert_eq!(fs::read(a).unwrap(), first.export());
    let mut file: serde_json::Value = serde_json::from_slice(&first.export()).unwrap();
    file["colors"] = serde_json::json!({"accent":"#abcdef","chrome":"#010203"});
    file.as_object_mut().unwrap().remove("cursor");
    let read = |doc: &serde_json::Value| Palette::parse(&serde_json::to_vec(doc).unwrap());
    let p = read(&file).unwrap();
    assert_eq!(p.ui.blue, 0xabcdef);
    assert_eq!(p.ui.chrome, 0x010203);
    assert_eq!(p.foreground, p.cursor);
    assert!(p.light());
    file["ansi"][1] = "abc".into();
    assert!(read(&file).is_err());
    file["ansi"] = serde_json::json!(["#000000"]);
    assert!(read(&file).is_err());
}

#[test]
fn omarchy_reads_named_and_numbered_colors_with_role_fallbacks() {
    // Omarchy's own file, as it ships.
    let p = Palette::omarchy(include_bytes!("testdata/tokyo-night-colors.toml")).unwrap();
    assert_eq!(p.ansi[2], 0x9ece6a);
    assert_eq!(p.ansi[13], 0xbb9af7);
    assert_eq!(p.cursor, 0xc0caf5);
    assert_eq!(p.ui.line, 0x414868);
    assert_eq!(p.ui.blue, 0x7aa2f7);
    assert_eq!(p.selection, 0x292e42);
    let p = Palette::omarchy(
        br##"bg = "#fafafa"
        fg = "#222222"
        accent = "#224488"
        color1 = "#bb2200"
        color5 = "#995522"
        color8 = "#aaccbb"
        muted = "rgba(0,0,0,1)"
        color15 = "#272727"
        selection_background = "#112233"
        "##,
    )
    .unwrap();
    assert!(p.light());
    assert_eq!(p.ansi[1], 0xbb2200);
    assert_eq!(p.ansi[5], 0x995522);
    assert_eq!(p.cursor, 0x272727);
    assert_eq!(p.ui.line, 0xaaccbb);
    assert_eq!(p.selection, 0x112233);
    assert!(Palette::omarchy(b"bg = 'oops'").is_err());
}

#[cfg(unix)]
#[test]
fn theme_directory_swap_is_detected_without_a_timestamp_or_generation_change() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let paths = paths(tmp.path());
    let current = tmp.path().join("current");
    fs::create_dir(&current).unwrap();
    let mut prefs = Preferences::default();
    for (i, bg) in ["#010203", "#040506"].into_iter().enumerate() {
        let target = tmp.path().join(format!("theme-{i}"));
        fs::create_dir(&target).unwrap();
        fs::write(
            target.join("colors.toml"),
            format!("bg='{bg}'\nfg='#eeeeee'"),
        )
        .unwrap();
        symlink(&target, current.join("new")).unwrap();
        fs::rename(current.join("new"), current.join("theme")).unwrap();
        let data = Snapshot::load(&paths);
        assert!(data != prefs.snapshot);
        prefs.reload(data, "omarchy");
        assert_eq!(
            prefs.themes.last().unwrap().1.background,
            [0x010203, 0x040506][i]
        );
        assert!(prefs.warning().is_none());
    }
    fs::write(&paths.omarchy[0], "bad config").unwrap();
    prefs.reload(Snapshot::load(&paths), "omarchy");
    assert_eq!(prefs.themes.last().unwrap().1.background, 0x040506);
    assert!(prefs.warning().is_some());
}

#[test]
fn settings_can_be_saved_while_something_is_reading_them() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let saved = AtomicBool::new(false);
    write_file(&path, b"first", true).unwrap();
    std::thread::scope(|s| {
        s.spawn(|| {
            while !saved.load(Ordering::Relaxed) {
                assert!([&b"first"[..], b"again"].contains(&&*fs::read(&path).unwrap()));
            }
        });
        let results: Vec<_> = (0..200)
            .map(|_| write_file(&path, b"again", false))
            .collect();
        saved.store(true, Ordering::Relaxed);
        assert!(results.iter().all(Result::is_ok), "{results:?}");
    });
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_shortcut_is_labelled_with_the_names_on_the_keys() {
    let map = Keymap::parse(br#"{"global":{"alt-up":"tab.prev","f8":"tab.next"}}"#).unwrap();
    assert_eq!(map.hint(Shortcut::TabNext), "F8");
    if !cfg!(target_os = "macos") {
        assert_eq!(map.hint(Shortcut::Hosts), "Ctrl Shift K");
        assert_eq!(map.hint(Shortcut::Spaces), "Ctrl Shift Space");
        assert_eq!(map.hint(Shortcut::TabPrev), "Alt Up");
    }
}

#[test]
fn keys_are_scoped_and_conflicts_or_unsafe_edits_fail_as_a_unit() {
    let file = br#"{"global":{"f7":"app.palette"},"terminal":{"f7":"terminal.search"}}"#;
    let map = Keymap::parse(file).unwrap();
    let k = Keystroke::parse("f7").unwrap();
    assert_eq!(map.lookup(&k, false), Some(Shortcut::Palette));
    assert_eq!(map.lookup(&k, true), Some(Shortcut::Find));
    let old = Keystroke::parse(if cfg!(target_os = "macos") {
        "cmd-shift-p"
    } else {
        "ctrl-shift-p"
    })
    .unwrap();
    assert_eq!(map.lookup(&old, false), None);
    for raw in [
        r#"{"global":{"f2":"app.palette","f2":"app.settings"}}"#,
        r#"{"global":{"f2":"app.palette","f3":"app.palette"}}"#,
        r#"{"global":{"ctrl-shift-b":"app.palette","shift-ctrl-b":"app.settings"}}"#,
        r#"{"global":{"f5":"send:enter"}}"#,
        r#"{"global":{"f5":"ssh.confirm"}}"#,
        r#"{"global":{"x":"app.settings"}}"#,
        r#"{"global":{"ctrl-c":"app.settings"}}"#,
        r#"{"global":{"ctrl-d":"app.settings"}}"#,
        r#"{"global":{"enter":"app.settings"}}"#,
        r#"{"global":{"alt-right":"app.settings"}}"#,
        r#"{"typo":{"f3":"app.settings"}}"#,
    ] {
        assert!(Keymap::parse(raw.as_bytes()).is_err(), "{raw}");
    }
    let swap =
        Keymap::parse(br#"{"global":{"alt-right":"pane.prev","alt-left":"pane.next"}}"#).unwrap();
    assert_eq!(
        swap.lookup(&Keystroke::parse("alt-right").unwrap(), false),
        Some(Shortcut::PrevPane)
    );
}

#[test]
fn bad_edits_preserve_working_shortcuts_and_stale_writes_leave_the_editor_file_intact() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = paths(tmp.path());
    let mut p = Preferences {
        paths: Some(paths.clone()),
        ..Default::default()
    };
    let key = Keystroke::parse("f5").unwrap();
    let edited = p.keys.edit(Shortcut::Sidebar, Some(&key)).unwrap();
    p.write_keys(edited).unwrap();
    assert_eq!(
        Snapshot::load(&paths).keys().unwrap().lookup(&key, false),
        Some(Shortcut::Sidebar)
    );
    fs::write(paths.keys(), b"{").unwrap();
    assert!(p.write_keys(Keymap::default()).is_err());
    p.reload(Snapshot::load(&paths), "paper");
    assert!(p.warning().is_some());
    assert_eq!(p.keys.lookup(&key, false), Some(Shortcut::Sidebar));
    assert!(p.write_keys(Keymap::default()).is_err());
    assert_eq!(fs::read(paths.keys()).unwrap(), b"{");
    fs::write(paths.keys(), b"{}").unwrap();
    p.reload(Snapshot::load(&paths), "paper");
    assert!(p.warning().is_none());
    assert_eq!(p.keys.lookup(&key, false), None);
}

fn click(cx: &mut VisualTestContext, label: &'static str) {
    let b = cx.debug_bounds(label).unwrap();
    cx.simulate_click(b.center(), Modifiers::default());
}

#[gpui::test]
fn preview_is_reversible_and_only_the_committed_theme_is_persisted(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("settings.json");
    let (shell, cx) = cx.add_window_view(Shell::new);
    cx.update(|_, cx| shell.update(cx, |s, _| s.path = Some(path.clone())));
    click(cx, "Settings");
    cx.simulate_keystrokes("down down");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.prefs.theme_name(), "graphite");
        assert_eq!(s.prefs.palette, Some(Palette::preset("moss")));
    });
    click(cx, "Larger");
    assert_eq!(Settings::load(&path).unwrap().theme_name(), "graphite");
    cx.simulate_keystrokes("escape");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.prefs.palette, Some(Palette::preset("graphite")))
    });
    click(cx, "Switch theme");
    cx.simulate_keystrokes("down down enter");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.overlay, None);
        assert_eq!(s.prefs.theme_name(), "moss");
        assert_eq!(s.ws.active(), Some(1));
    });
    assert_eq!(Settings::load(&path).unwrap().theme_name(), "moss");
    assert!(!fs::read_to_string(path).unwrap().contains("ansi"));
}

#[gpui::test]
fn recorder_catches_conflicts_then_updates_the_palette_and_dispatch(cx: &mut TestAppContext) {
    let (shell, cx) = cx.add_window_view(Shell::new);
    click(cx, "Settings");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("sidebar");
    cx.simulate_keystrokes("enter alt-right");
    shell.read_with(cx, |s, _| {
        assert_eq!(s.preferences.recording, Some(Shortcut::Sidebar));
        assert!(s.preferences.error.is_some());
    });
    cx.simulate_keystrokes("f8 escape f8");
    shell.read_with(cx, |s, _| {
        assert!(!s.prefs.sidebar);
        assert!(s.overlay.is_none());
        assert_eq!(s.ws.sessions[&1].input, "");
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-p"
    } else {
        "ctrl-shift-p"
    });
    cx.simulate_input("sidebar");
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.choices(cx)[0].hint.to_uppercase(), "F8")
    });
    cx.simulate_keystrokes("escape");
    click(cx, "Settings");
    click(cx, "Shortcuts");
    cx.simulate_input("sidebar");
    click(cx, "Restore shortcut");
    shell.read_with(cx, |s, _| {
        assert!(!s.preferences.keys.custom(Shortcut::Sidebar))
    });
}

#[gpui::test]
fn reloading_settings_keeps_drafts_and_protects_malformed_data(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(dir.path());
    let path = dir.path().join("settings.json");
    let (shell, cx) = cx.add_window_view(Shell::new);
    click(cx, "Find host or session");
    cx.simulate_input("worker");
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.path = Some(path.clone());
            fs::write(&path, r#"{"light":true}"#).unwrap();
            s.install_config(Snapshot::load(&paths), cx);
            assert_eq!(s.prefs.palette, Some(Palette::preset("paper")));
            fs::write(&path, r#"{"theme":"moss","font":16}"#).unwrap();
            s.install_config(Snapshot::load(&paths), cx);
            assert_eq!(s.prefs.palette, Some(Palette::preset("moss")));
            assert_eq!(s.prefs.font, 16);
            fs::write(&path, "{").unwrap();
            s.save();
            assert_eq!(fs::read_to_string(&path).unwrap(), "{");
            s.install_config(Snapshot::load(&paths), cx);
            s.save();
            assert!(s.preferences.warning().is_some());
            assert_eq!(s.query, "worker");
            assert_eq!(s.prefs.theme_name(), "moss");
            assert_eq!(fs::read_to_string(&path).unwrap(), "{");
        })
    });
}
