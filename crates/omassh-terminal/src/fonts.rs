//! Fonts that are really there. macOS and Windows always have theirs. What a
//! Linux desktop has is up to its distribution and its owner, and fontconfig
//! knows. Asking GPUI for one that is missing draws a terminal in a
//! proportional font, where no column lines up, or stops the app altogether.
use gpui::App;
use std::sync::OnceLock;

static MONO: OnceLock<String> = OnceLock::new();
static SANS: OnceLock<String> = OnceLock::new();

/// For terminals, and for anything else that has to line up.
pub fn mono() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(windows) {
        "Consolas"
    } else {
        MONO.get().map_or("DejaVu Sans Mono", String::as_str)
    }
}

/// For everything else. This is GPUI's name for what the system uses.
pub fn sans() -> &'static str {
    SANS.get().map_or(".SystemUIFont", String::as_str)
}

/// Settles on this desktop's own two. Call it once, before anything is drawn.
pub(crate) fn choose(cx: &App) {
    if cfg!(any(target_os = "macos", windows)) {
        return;
    }
    let installed = cx.text_system().all_font_names();
    // A bitmap font would come back by name here and then fail to load.
    let ask = |generic: &str| {
        let out = std::process::Command::new("fc-match")
            .args(["--format=%{family[0]}", &format!("{generic}:outline=true")])
            .output();
        out.ok().and_then(|out| String::from_utf8(out.stdout).ok())
    };
    for (chosen, generic, hint) in [(&MONO, "monospace", "Mono"), (&SANS, "system-ui", "Sans")] {
        if let Some(name) = pick(ask(generic), hint, &installed) {
            let _ = chosen.set(name);
        }
    }
}

/// Without fontconfig, any font that is named like the wanted kind will do,
/// and in the end any font at all.
fn pick(preferred: Option<String>, hint: &str, installed: &[String]) -> Option<String> {
    preferred
        .filter(|name| installed.contains(name))
        .or_else(|| installed.iter().find(|name| name.ends_with(hint)).cloned())
        .or_else(|| installed.iter().find(|name| name.contains(hint)).cloned())
        .or_else(|| installed.first().cloned())
}

#[test]
fn the_desktops_own_font_is_used_if_it_can_be_drawn_and_another_if_not() {
    let arch = [
        "JetBrainsMono Nerd Font",
        "Noto Sans",
        "Noto Sans CJK JP",
        "Noto Sans Mono",
    ]
    .map(str::to_owned);
    let mono = |preferred: Option<&str>| pick(preferred.map(Into::into), "Mono", &arch);
    assert_eq!(
        mono(Some("JetBrainsMono Nerd Font")).as_deref(),
        Some("JetBrainsMono Nerd Font")
    );
    // Known to fontconfig, but nothing GPUI can load.
    assert_eq!(mono(Some("Terminus")).as_deref(), Some("Noto Sans Mono"));
    assert_eq!(pick(None, "Sans", &arch).as_deref(), Some("Noto Sans"));
    let one = ["Hack".to_owned()];
    assert_eq!(pick(None, "Sans", &one).as_deref(), Some("Hack"));
    assert_eq!(pick(None, "Sans", &[]), None);
}
