use super::{Keymap, Palette, palette::PRESETS};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub(crate) fn write_file(path: &Path, bytes: &[u8], new: bool) -> io::Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    if new {
        tmp.persist_noclobber(path)?;
        Ok(())
    } else {
        replace(tmp.into_temp_path(), path)
    }
}

/// Puts a finished file in place of another. `persist` cannot do that on
/// Windows while anyone has the old one open, and this app itself reads its
/// settings once a second. The standard library's rename can.
pub(crate) fn replace(finished: tempfile::TempPath, path: &Path) -> io::Result<()> {
    let finished = finished.keep()?;
    fs::rename(&finished, path).inspect_err(|_| {
        let _ = fs::remove_file(&finished);
    })
}

#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    pub omarchy: Vec<PathBuf>,
}
impl Paths {
    pub fn new(root: PathBuf) -> Self {
        let mut omarchy = Vec::new();
        if cfg!(target_os = "linux")
            && let Some(home) = dirs::home_dir()
        {
            for prefix in [".local/state", ".config"] {
                omarchy.push(home.join(prefix).join("omarchy/current/theme/colors.toml"));
            }
        }
        Self { root, omarchy }
    }
    pub fn keys(&self) -> PathBuf {
        self.root.join("keys.json")
    }
    pub fn themes(&self) -> PathBuf {
        self.root.join("themes")
    }
    pub fn duplicate(&self, palette: Palette) -> io::Result<(String, PathBuf)> {
        fs::create_dir_all(self.themes())?;
        for i in 1..=1000 {
            let id = if i == 1 {
                "my-theme".into()
            } else {
                format!("my-theme-{i}")
            };
            let path = self.themes().join(format!("{id}.json"));
            match write_file(&path, &palette.export(), true) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                res => {
                    res?;
                    return Ok((id, path));
                }
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }
}

// An editor can rename a file over the old one. Omarchy replaces the theme
// directory and can switch between files with identical sizes and mtimes.
// Re-open by name off the UI thread and compare contents, not timestamps.
type Contents = Result<Vec<u8>, String>;
fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    const MAX: u64 = 128 * 1024;
    let metadata = match path.metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Cannot inspect file.".into()),
        Ok(m) => m,
    };
    if !metadata.is_file() || metadata.len() > MAX {
        return Err("Expected a file up to 128 KiB.".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(MAX + 1).read_to_end(&mut bytes))
        .map_err(|_| "Cannot read file.")?;
    if bytes.len() as u64 > MAX {
        return Err("File too large.".into());
    }
    Ok(Some(bytes))
}

#[derive(Default, PartialEq, Eq)]
pub struct Snapshot {
    keys: Option<Contents>,
    settings: Option<Contents>,
    themes: BTreeMap<String, Contents>,
    warning: Option<String>,
}
impl Snapshot {
    pub fn load(paths: &Paths) -> Self {
        let mut data = Self {
            keys: read(&paths.keys()).transpose(),
            settings: read(&paths.root.join("settings.json")).transpose(),
            ..Default::default()
        };
        match fs::read_dir(paths.themes()) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().is_none_or(|s| s != "json") {
                        continue;
                    }
                    let Some(name) = path.file_stem().and_then(|f| f.to_str()) else {
                        continue;
                    };
                    if name.is_empty()
                        || name.len() > 96
                        || name.chars().any(char::is_control)
                        || PRESETS.contains(&name)
                        || name == "omarchy"
                    {
                        data.warning = Some("Check for a reserved or invalid theme name.".into());
                        continue;
                    }
                    if data.themes.len() >= 128 {
                        data.warning = Some("The themes folder supports up to 128 files.".into());
                        break;
                    }
                    if let Some(bytes) = read(&path).transpose() {
                        data.themes.insert(name.into(), bytes);
                    }
                }
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                data.warning = Some("Cannot read the themes folder.".into())
            }
            _ => {}
        }
        if let Some(bytes) = paths.omarchy.iter().find_map(|path| read(path).transpose()) {
            data.themes.insert("omarchy".into(), bytes);
        }
        data
    }
    pub fn settings_changed(&self, old: &Self) -> bool {
        self.settings != old.settings
    }
    pub fn settings(&self) -> Result<crate::Settings, String> {
        match &self.settings {
            None => Ok(crate::Settings::default()),
            Some(Ok(bytes)) => crate::Settings::decode(bytes)
                .map_err(|_| "Check settings.json. Changes are temporary.".to_owned()),
            Some(Err(e)) => Err(format!("settings.json · {e}")),
        }
    }
    pub fn save_settings(&mut self, path: &Path, prefs: &crate::Settings) -> Result<(), String> {
        if self.settings != read(path).transpose() {
            return Err("settings.json changed on disk. Try again after reload.".into());
        }
        self.settings = Some(Ok(prefs
            .save(path)
            .map_err(|_| "Could not save settings. Check folder permissions.")?));
        Ok(())
    }
    pub fn keys(&self) -> Result<Keymap, String> {
        match &self.keys {
            None => Ok(Keymap::default()),
            Some(Ok(bytes)) => Keymap::parse(bytes),
            Some(Err(msg)) => Err(format!("keys.json · {msg}")),
        }
    }
    pub fn save_keys(&mut self, paths: &Paths, map: &Keymap) -> Result<(), String> {
        let path = paths.keys();
        if self.keys != read(&path).transpose() {
            return Err("keys.json changed on disk. Try again after reload.".into());
        }
        let bytes = map.bytes();
        write_file(&path, &bytes, self.keys.is_none()).map_err(|_| "Could not save keys.json.")?;
        self.keys = Some(Ok(bytes));
        Ok(())
    }
    pub fn missing_keys(&self) -> bool {
        self.keys.is_none()
    }
    pub fn themes(
        &self,
        active: &str,
        previous: &[(String, Palette)],
    ) -> (Vec<(String, Palette)>, Option<String>) {
        let mut choices: Vec<_> = PRESETS
            .iter()
            .map(|&id| (id.into(), Palette::preset(id)))
            .collect();
        let mut warning = self.warning.clone();
        for (name, bytes) in &self.themes {
            let result = bytes.as_ref().map_err(Clone::clone).and_then(|b| {
                if name == "omarchy" {
                    Palette::omarchy(b)
                } else {
                    Palette::parse(b)
                }
            });
            match result {
                Ok(palette) => choices.push((name.clone(), palette)),
                Err(reason) => {
                    if let Some(old) = previous.iter().find(|(id, _)| id == name) {
                        choices.push(old.clone());
                    }
                    if warning.is_none() || name == active {
                        warning = Some(format!("{name} · {reason}"));
                    }
                }
            }
        }
        if !choices.iter().any(|(id, _)| id == active) {
            if let Some(old) = previous.iter().find(|(id, _)| id == active) {
                choices.push(old.clone());
            }
            if !self.themes.contains_key(active) {
                warning = Some(format!(
                    "Theme “{active}” is missing. Choose another or restore its file."
                ));
            }
        }
        (choices, warning)
    }
}
