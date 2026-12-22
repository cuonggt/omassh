//! File themes share the desktop palette format with Herdr. Terminal colors
//! are literal. Derive the surrounding controls separately so that a strong
//! terminal selection does not make text in a selected row disappear.
use crate::theme::{Colors, Settings};
use omassh_terminal::{Rgb, Theme};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PRESETS: [&str; 4] = ["graphite", "ink", "moss", "paper"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub ui: Colors,
    pub background: u32,
    pub foreground: u32,
    pub selection: u32,
    pub cursor: u32,
    pub ansi: [u32; 16],
}

impl Settings {
    pub fn theme_name(&self) -> &str {
        self.theme
            .as_deref()
            .unwrap_or(if self.light { "paper" } else { "graphite" })
    }
    pub fn terminal_theme(&self) -> Theme {
        let p = self.palette.unwrap_or_else(|| Palette::classic(self.light));
        Theme {
            fg: Rgb::hex(p.foreground),
            bg: Rgb::hex(p.background),
            cursor: Rgb::hex(p.cursor),
            selection_bg: Rgb::hex(p.selection),
            palette16: p.ansi.map(Rgb::hex),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct ThemeFile {
    background: String,
    foreground: String,
    selection: String,
    cursor: Option<String>,
    ansi: [String; 16],
    #[serde(default)]
    colors: BTreeMap<String, String>,
}

fn color(s: &str) -> Option<u32> {
    let v = s.strip_prefix('#')?;
    (v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(v, 16).ok())
        .flatten()
}
fn hex(c: u32) -> String {
    format!("#{c:06x}")
}

fn mix(a: u32, b: u32, percent: u32) -> u32 {
    let channel = |i: u32| (((a >> i) & 255) * (100 - percent) + ((b >> i) & 255) * percent) / 100;
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

fn light(c: u32) -> bool {
    ((c >> 16) * 299 + ((c >> 8) & 255) * 587 + (c & 255) * 114) >= 128000
}

fn default_ansi(light: bool) -> [u32; 16] {
    if light {
        [
            0x202a40, 0xb42642, 0x147458, 0x98570c, 0x235aae, 0x6540a0, 0x126882, 0x707a90,
            0x596677, 0xc13254, 0x08755f, 0x935703, 0x235ab9, 0x7540bb, 0x006e88, 0x374566,
        ]
    } else {
        [
            0x32344a, 0xf7768e, 0x73d6ac, 0xe0af68, 0x8cb4ff, 0xbb9af7, 0x69cbd4, 0xc1c9df,
            0x65738a, 0xff8097, 0x94e8bd, 0xf1bc74, 0x99bfff, 0xc5adff, 0x89ddff, 0xe7ebf8,
        ]
    }
}

impl Palette {
    pub fn classic(light: bool) -> Self {
        let ui = Settings::default_colors(light);
        Self {
            background: ui.base,
            foreground: ui.text,
            selection: ui.selected,
            cursor: ui.blue,
            ansi: default_ansi(light),
            ui,
        }
    }

    pub fn preset(id: &str) -> Self {
        match id {
            "paper" => Self::classic(true),
            "ink" => Self::derived(
                0x0d1018,
                0xcedaf1,
                0x293657,
                0x95baff,
                [
                    0x1e2435, 0xfa8790, 0x8dd9c3, 0xefc586, 0x95baff, 0xcba4ff, 0x81d6ef, 0xcbd6ed,
                    0x5e6985, 0xff9eab, 0xa6f3d6, 0xffdfa0, 0xa9ccff, 0xe2c1ff, 0x9cebff, 0xf6f8ff,
                ],
            ),
            "moss" => Self::derived(
                0x141c19,
                0xd6e4d8,
                0x344a3f,
                0x95d6ae,
                [
                    0x29352e, 0xe98a83, 0xb0d889, 0xecc580, 0x92d3b1, 0xc2a9db, 0x80cdcb, 0xcad9ce,
                    0x617669, 0xffa49c, 0xc8efaa, 0xffdb9d, 0xa5ecce, 0xd6beed, 0x9ce4df, 0xf4faf5,
                ],
            ),
            _ => Self::classic(false),
        }
    }
    pub fn light(self) -> bool {
        light(self.background)
    }

    fn derived(bg: u32, fg: u32, selection: u32, cursor: u32, ansi: [u32; 16]) -> Self {
        let ui = Colors {
            base: bg,
            text: fg,
            chrome: mix(bg, fg, 5),
            raised: mix(bg, fg, 8),
            hover: mix(bg, fg, 13),
            line: mix(bg, fg, 18),
            selected: mix(bg, ansi[4], 23),
            muted: mix(bg, fg, 76),
            dim: mix(bg, fg, 63),
            blue: ansi[4],
            accent: ansi[5],
            amber: ansi[3],
            green: ansi[2],
        };
        Self {
            background: bg,
            foreground: fg,
            selection,
            cursor,
            ansi,
            ui,
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let f: ThemeFile = serde_json::from_slice(bytes).map_err(|e| {
            format!(
                "Invalid theme on line {}. Check the palette and 16 ANSI colors.",
                e.line()
            )
        })?;
        let read = |key: &str, value: &str| {
            color(value).ok_or_else(|| format!("Expected #rrggbb for {key}."))
        };
        let mut ansi = [0; 16];
        for (i, v) in f.ansi.iter().enumerate() {
            ansi[i] = read(&format!("ansi[{i}]"), v)?;
        }
        let mut p = Self::derived(
            read("background", &f.background)?,
            read("foreground", &f.foreground)?,
            read("selection", &f.selection)?,
            read("cursor", f.cursor.as_ref().unwrap_or(&f.foreground))?,
            ansi,
        );
        let ui = &mut p.ui;
        for (key, val) in f.colors {
            let slot = match key.as_str() {
                "chrome" => &mut ui.chrome,
                "canvas" | "base" => &mut ui.base,
                "panel" | "surface" | "raised" => &mut ui.raised,
                "hover" => &mut ui.hover,
                "selection" | "selected" => &mut ui.selected,
                "border" | "line" => &mut ui.line,
                "foreground" | "text" => &mut ui.text,
                "muted" => &mut ui.muted,
                "dim" => &mut ui.dim,
                "purple" | "magenta" => &mut ui.accent,
                "accent" | "blue" => &mut ui.blue,
                "success" | "green" => &mut ui.green,
                "warning" | "amber" => &mut ui.amber,
                // Other desktop apps may have extra components.
                _ => continue,
            };
            *slot = read(&key, &val)?;
        }
        Ok(p)
    }

    pub fn export(self) -> Vec<u8> {
        let c = self.ui;
        // Only write true overrides. A later edit to background or
        // foreground should still update the derived panel colors.
        let derived = Self::derived(
            self.background,
            self.foreground,
            self.selection,
            self.cursor,
            self.ansi,
        )
        .ui;
        let colors = [
            ("chrome", c.chrome, derived.chrome),
            ("canvas", c.base, derived.base),
            ("panel", c.raised, derived.raised),
            ("hover", c.hover, derived.hover),
            ("selected", c.selected, derived.selected),
            ("border", c.line, derived.line),
            ("text", c.text, derived.text),
            ("muted", c.muted, derived.muted),
            ("dim", c.dim, derived.dim),
            ("purple", c.accent, derived.accent),
            ("accent", c.blue, derived.blue),
            ("green", c.green, derived.green),
            ("amber", c.amber, derived.amber),
        ]
        .into_iter()
        .filter(|(_, v, base)| v != base)
        .map(|(k, v, _)| (k.to_owned(), hex(v)))
        .collect();
        serde_json::to_vec_pretty(&ThemeFile {
            background: hex(self.background),
            foreground: hex(self.foreground),
            selection: hex(self.selection),
            cursor: Some(hex(self.cursor)),
            ansi: self.ansi.map(hex),
            colors,
        })
        .unwrap()
    }

    pub fn omarchy(bytes: &[u8]) -> Result<Self, String> {
        let fail = "Check Omarchy’s colors.toml.";
        let table = std::str::from_utf8(bytes)
            .ok()
            .and_then(|s| s.parse::<toml::Table>().ok())
            .ok_or(fail)?;
        let first = |keys: &[&str]| keys.iter().find_map(|&k| color(table.get(k)?.as_str()?));
        let bg = first(&["background", "bg", "color0"]).ok_or(fail)?;
        let fg = first(&["foreground", "fg", "color7"]).ok_or(fail)?;
        let mut ansi = default_ansi(light(bg));
        let roles = [
            "black",
            "red",
            "green",
            "yellow",
            "blue",
            "magenta",
            "cyan",
            "white",
            "bright_black",
            "bright_red",
            "bright_green",
            "bright_yellow",
            "bright_blue",
            "bright_magenta",
            "bright_cyan",
            "bright_white",
        ];
        for (i, slot) in ansi.iter_mut().enumerate() {
            let fallback = match i {
                0 => Some(bg),
                5 => first(&["purple"]),
                7 => Some(fg),
                8 => first(&["muted", "dark_foreground", "dark_fg"]),
                13 => first(&["bright_purple"]),
                15 => first(&["bright_foreground", "bright_fg"]),
                _ => None,
            };
            *slot = first(&[roles[i], &format!("color{i}")])
                .or(fallback)
                .unwrap_or(*slot);
        }
        let selection = first(&["selection", "selection_background", "color8", "color0"])
            .unwrap_or_else(|| mix(bg, fg, 24));
        let cursor = first(&["cursor", "bright_foreground", "bright_fg", "color15"]).unwrap_or(fg);
        let mut p = Self::derived(bg, fg, selection, cursor, ansi);
        p.ui.blue = first(&["accent"]).unwrap_or(p.ui.blue);
        p.ui.line = first(&["muted", "color8"]).unwrap_or(p.ui.line);
        p.ui.chrome = first(&["dark_background", "dark_bg"]).unwrap_or(p.ui.chrome);
        p.ui.raised = first(&["lighter_background", "lighter_bg"]).unwrap_or(p.ui.raised);
        Ok(p)
    }
}
