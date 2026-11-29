//! What HotDock remembers between runs: `%LOCALAPPDATA%\HotDock\settings.json`.

use serde::{Deserialize, Serialize};

use crate::apps::Pin;

#[derive(Serialize, Deserialize, Default, Debug)]
pub struct Settings {
    /// Which version of the first-run import filled `pins`. While the dock has no way to
    /// rearrange pins yet, a newer import replaces them.
    #[serde(default)]
    pub import_version: u32,
    /// The pinned apps, left to right.
    #[serde(default)]
    pub pins: Vec<Pin>,
    /// Where the user dragged the apps, pinned or not, left to right (by `Entry::key`);
    /// apps not running keep their places here for when they come back.
    #[serde(default)]
    pub order: Vec<String>,
    /// The groups of pinned apps (their apps stay in `pins` too).
    #[serde(default)]
    pub groups: Vec<crate::apps::Group>,
    /// Whether the Claude usage tile is on (off unless the user turns it on).
    #[serde(default)]
    pub claude_usage: bool,
    /// What the settings window's pages set, by name (`behaviour.hide`, `themes.accent`, …).
    /// The dock reads the ones it uses; the rest wait here for the features they belong to.
    #[serde(default)]
    pub prefs: serde_json::Map<String, serde_json::Value>,
}

fn file() -> std::path::PathBuf {
    crate::paths::data_dir().join("settings.json")
}

pub fn load() -> Option<Settings> {
    let text = std::fs::read_to_string(file()).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn save(settings: &Settings) {
    let path = file();
    let temp = path.with_extension("tmp");
    let written = std::fs::write(&temp, serde_json::to_string_pretty(settings).unwrap_or_default())
        .and_then(|_| std::fs::rename(&temp, &path));
    if let Err(e) = written {
        crate::log::warn(&format!("settings could not be saved: {e}"));
    }
}
