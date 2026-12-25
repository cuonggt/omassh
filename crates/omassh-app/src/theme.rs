use gpui::*;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::PathBuf};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub light: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(skip)]
    pub palette: Option<crate::preferences::Palette>,
    pub width: f32,
    pub sidebar: bool,
    pub font: u8,
    pub show_addresses: bool,
    /// Only a Mac asks. There Option types characters of its own.
    pub option_as_alt: bool,
    /// The one thing Omassh looks up for itself. Turning it off stops the app
    /// making any request of its own accord.
    pub check_for_updates: bool,
    pub window: Option<[f32; 4]>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            light: false,
            theme: None,
            palette: None,
            width: 258.,
            sidebar: true,
            font: 14,
            show_addresses: false,
            option_as_alt: false,
            check_for_updates: true,
            window: None,
        }
    }
}

impl Settings {
    pub fn load(path: &std::path::Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => Self::decode(&bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut s: Self = serde_json::from_slice(bytes)?;
        s.width = s.width.clamp(194., 420.);
        s.font = s.font.clamp(11, 22);
        Ok(s)
    }
    // A removed monitor or changed display scale must not strand a window.
    pub fn initial_bounds(cx: &App) -> Bounds<Pixels> {
        let saved = Self::path()
            .and_then(|p| Self::load(&p).ok())
            .and_then(|s| s.window);
        let mut preferred = size(px(1190.), px(758.));
        if let Some([x, y, w, h]) = saved
            && w >= 740.
            && h >= 470.
        {
            preferred = size(px(w), px(h));
            let bounds = Bounds::new(point(px(x), px(y)), preferred);
            if cx.displays().iter().any(|d| {
                let screen = d.visible_bounds();
                bounds.left() >= screen.left()
                    && bounds.top() >= screen.top()
                    && bounds.right() <= screen.right()
                    && bounds.bottom() <= screen.bottom()
            }) {
                return bounds;
            }
        }
        if let Some(display) = cx.primary_display() {
            preferred = preferred.min(&display.visible_bounds().size);
        }
        Bounds::centered(None, preferred, cx)
    }

    pub fn path() -> Option<PathBuf> {
        if let Some(dir) = std::env::var_os("OMASSH_APP_HOME") {
            return Some(PathBuf::from(dir).join("settings.json"));
        }
        dirs::config_dir().map(|p| p.join("omassh-desktop/settings.json"))
    }
    pub fn save(&self, path: &std::path::Path) -> io::Result<Vec<u8>> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let bytes = serde_json::to_vec_pretty(self)?;
        crate::preferences::write_file(path, &bytes, false)?;
        Ok(bytes)
    }
    pub fn colors(&self) -> Colors {
        self.palette
            .map_or_else(|| Self::default_colors(self.light), |p| p.ui)
    }

    pub fn default_colors(light: bool) -> Colors {
        if light {
            Colors {
                chrome: 0xebeef3,
                base: 0xffffff,
                raised: 0xf6f8fc,
                hover: 0xdfe4ec,
                selected: 0xd9e6ff,
                line: 0xd7dde7,
                text: 0x222c42,
                muted: 0x5c6980,
                dim: 0x65738a,
                accent: 0x5a44b3,
                blue: 0x235aae,
                green: 0x147458,
                amber: 0x98570c,
            }
        } else {
            Colors {
                chrome: 0x191b22,
                base: 0x101218,
                raised: 0x1f222c,
                hover: 0x2b2e39,
                selected: 0x303a51,
                line: 0x30333e,
                text: 0xdde2ef,
                muted: 0xa8b0c3,
                dim: 0x919bb0,
                accent: 0xbb9af7,
                blue: 0x8cb4ff,
                green: 0x73d6ac,
                amber: 0xf1bc74,
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub chrome: u32,
    pub base: u32,
    pub raised: u32,
    pub hover: u32,
    pub selected: u32,
    pub line: u32,
    pub text: u32,
    pub muted: u32,
    pub dim: u32,
    pub accent: u32,
    pub blue: u32,
    pub green: u32,
    pub amber: u32,
}

pub fn row() -> Div {
    div().flex().flex_row().items_center()
}
pub fn col() -> Div {
    div().flex().flex_col()
}
/// Scrolls sideways to whatever does not fit. It has to be a row: a block or a
/// column cuts its content to its own width, and then there is nothing left to
/// scroll to.
pub fn sideways(area: Stateful<Div>) -> Stateful<Div> {
    area.flex()
        .items_start()
        .overflow_x_scroll()
        .whitespace_nowrap()
}
pub fn spacer() -> Div {
    div().flex_1().min_w_0()
}
pub fn dot(color: u32) -> Div {
    div().size(px(7.)).flex_none().rounded_full().bg(rgb(color))
}
pub fn key(text: impl Into<SharedString>, c: Colors) -> Div {
    row()
        .flex_none()
        .text_size(px(11.))
        .text_color(rgb(c.muted))
        .bg(rgb(c.chrome))
        .border_1()
        .border_color(rgb(c.line))
        .rounded(px(4.))
        .h(px(19.))
        .px(px(5.))
        .child(text.into())
}

#[derive(Clone, Copy)]
pub enum Icon {
    Refresh,
    History,
    Activity,
    Search,
    Palette,
    Panel,
    Server,
    Folder,
    Document,
    Script,
    Upload,
    Download,
    Home,
    Power,
    Left,
    Right,
    Down,
    Up,
    Plus,
    Close,
    Term,
    Settings,
    Sun,
    Moon,
    SplitRight,
    SplitDown,
    Zoom,
    Restore,
    Minus,
    Detach,
    Square,
    Layers,
    Key,
    Edit,
    NewFolder,
    Route,
    User,
    Trash,
    Check,
}

pub fn icon(kind: Icon) -> Svg {
    use Icon::*;
    let d = match kind {
        Refresh => "M21 4v6h-6M21 10A9 9 0 1 0 20 17",
        History => "M3 4v6h6M3 10a9 9 0 1 1 1.5 7M12 7v5l3 2",
        Search => "M17 10A7 7 0 1 1 3 10a7 7 0 1 1 14 0M15 15l6 6",
        Palette => "M9 9V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3V9",
        Panel => "M4 4h16q1 0 1 1v14q0 1-1 1H4q-1 0-1-1V5q0-1 1-1M9 4v16",
        Server => "M4 4h16v6H4zM4 14h16v6H4zM7 7h1M7 17h1",
        Activity => "M2 12h5l3-9 4 18 3-9h5",
        Script => "M5 3h14v18H5zM8 8l3 3-3 3M12 15h4",
        Document => "M6 3h8l5 5v13H6zM14 3v6h5M9 13h7M9 17h5",
        Upload => "M12 16V4m-5 5 5-5 5 5M4 15v5h16v-5",
        Download => "M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5",
        Home => "M3 10l9-7 9 7M5 9v12h5v-7h4v7h5V9",
        Power => "M12 2v10M7 5a9 9 0 1 0 10 0",
        Folder => "M3 6q0-2 2-2h5l3 3h6q2 0 2 2v9q0 2-2 2H5q-2 0-2-2z",
        Left => "M15 6l-6 6 6 6",
        Right => "M9 6l6 6-6 6",
        Up => "M6 15l6-6 6 6",
        Down => "M6 9l6 6 6-6",
        Plus => "M4 12h16M12 4v16",
        Close => "M6 6l12 12M6 18 18 6",
        Term => "M4 6l6 6-6 6M12 18h8",
        Settings => {
            "M9 4l1-2h4l1 2 2 1h2l2 4-1 2v2l1 2-2 4h-2l-2 1-1 2h-4l-1-2-2-1H5l-2-4 1-2v-2L3 9l2-4h2zM15.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0"
        }
        Sun => {
            "M16 12a4 4 0 1 1-8 0 4 4 0 1 1 8 0M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1 1m12 12 1 1M5 19l1-1M18 6l1-1"
        }
        Moon => "M20 15a9 9 0 0 1-11-11 9 9 0 1 0 11 11Z",
        SplitRight => "M3 4h18v16H3zM12 4v16M15 12h3m-1.5-1.5v3",
        SplitDown => "M3 4h18v16H3zM3 12h18M10 16h4m-2-2v4",
        Zoom => "M4 9V4h5m6 0h5v5m0 6v5h-5m-6 0H4v-5",
        Restore => "M4 9h5V4m6 0v5h5m0 6h-5v5m-6 0v-5H4",
        Minus => "M5 12h14",
        Detach => "M14 4h6v6m-8 2 8-8M10 5H4v15h15v-6",
        Square => "M5 5h14v14H5z",
        Key => "M21 8a5 5 0 1 1-10 0 5 5 0 0 1 10 0M12 12 3 21M6 18l2 2M9 15l2 2",
        Edit => "M4 16 16 4q2-2 4 0t0 4L8 20l-5 1zM14 6l4 4",
        NewFolder => "M3 6q0-2 2-2h5l3 3h6q2 0 2 2v9q0 2-2 2H5q-2 0-2-2zM9 13h6M12 10v6",
        Route => {
            "M5 5h11a4 4 0 0 1 0 8H8a3 3 0 0 0 0 6h11m-3-3 3 3-3 3M7 5a2 2 0 1 1-4 0 2 2 0 1 1 4 0"
        }
        User => "M16 7a4 4 0 1 1-8 0 4 4 0 1 1 8 0M4 21v-2a5 5 0 0 1 5-5h6a5 5 0 0 1 5 5v2",
        Trash => "M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7",
        Check => "M4 12l5 5L20 6",
        Layers => "M2 8l10-5 10 5-10 5zM2 12l10 5 10-5M2 16l10 5 10-5",
    };
    svg().data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="{d}"/></svg>"#).as_bytes()).size(px(16.)).flex_none().text_color(rgb(0x8894ac))
}
