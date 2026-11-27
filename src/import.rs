//! The first run: where the dock's pins come from before the user has arranged anything.
//!
//! Two sources: the shortcuts pinned to the Windows taskbar, and, if the earlier HotDock
//! was used on this machine, the pins and the left-to-right order saved in its settings
//! file (read as data; nothing of it is kept besides the pins).

use std::path::Path;

use serde_json::Value;

use crate::apps::{self, Pin};
use crate::appid;

/// Bump when this import changes, so it runs again (see [`crate::settings::Settings`]).
pub const VERSION: u32 = 1;

/// A key that is the same for two paths of the same program. A packaged (Store) app lives
/// in a folder named after its version, so for those the key is the package family alone.
pub fn program_key(path: &str) -> String {
    let lower = path.to_lowercase();
    match package_family(&lower) {
        Some(family) => format!("package:{family}"),
        None => lower,
    }
}

/// `...\WindowsApps\Name_1.2.3.0_x64__publisher\app.exe` -> `Name_publisher`.
pub fn package_family(path: &str) -> Option<String> {
    let lower = path.to_ascii_lowercase();
    let start = lower.find("\\windowsapps\\")? + "\\windowsapps\\".len();
    let folder = path.get(start..)?.split('\\').next()?;
    let mut parts = folder.split('_');
    let name = parts.next()?;
    let publisher = parts.last()?;
    (!name.is_empty() && !publisher.is_empty()).then(|| format!("{name}_{publisher}"))
}

/// The earlier HotDock's lists: pinned program paths, and everything on its dock in order.
fn earlier_hotdock() -> (Vec<String>, Vec<String>) {
    let read = || -> Option<(Vec<String>, Vec<String>)> {
        let folder = std::env::var_os("LOCALAPPDATA")?;
        let text = std::fs::read_to_string(Path::new(&folder).join("OpenTaskbar").join("settings.json")).ok()?;
        let settings: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        let list = |key: &str| -> Vec<String> {
            settings
                .get(key)
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default()
        };
        // Entries look like `C:\path\app.exe`, sometimes followed by `|arguments`; on the
        // dock list, apps carry an `app:` prefix among other kinds of items.
        let path_of = |entry: &str| entry.split('|').next().unwrap_or("").to_owned();
        let pinned = list("PinOrder").iter().map(|entry| path_of(entry)).collect();
        let order = list("DockItemOrder")
            .iter()
            .filter_map(|entry| entry.strip_prefix("app:"))
            .map(path_of)
            .collect();
        Some((pinned, order))
    };
    read().unwrap_or_default()
}

/// A pin for a program path.
fn pin_for(path: &str) -> Option<Pin> {
    let stem = || Path::new(path).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(family) = package_family(path) {
        // A Store app is known by its id; the path changes with every update.
        let id = appid::in_family(&family)?;
        return Some(Pin {
            name: appid::display_name(&id).unwrap_or_else(stem),
            launch: appid::shell_path(&id),
            exe: path.to_owned(),
            app_id: Some(id),
        });
    }
    Path::new(path).exists().then(|| Pin {
        name: stem(),
        launch: path.to_owned(),
        exe: path.to_owned(),
        app_id: None,
    })
}

pub fn first_pins() -> Vec<Pin> {
    let mut pins = apps::windows_taskbar_pins();
    let (pinned, order) = earlier_hotdock();
    for path in &pinned {
        let key = program_key(path);
        if pins.iter().any(|pin| program_key(&pin.exe) == key) {
            continue;
        }
        if let Some(pin) = pin_for(path) {
            let same_app = pins.iter().any(|known| known.app_id.is_some() && known.app_id == pin.app_id);
            if !same_app {
                pins.push(pin);
            }
        }
    }
    // The order they had on the earlier dock; anything it did not know goes last.
    let order: Vec<String> = order.iter().map(|path| program_key(path)).collect();
    pins.sort_by_key(|pin| {
        let key = program_key(&pin.exe);
        order.iter().position(|known| *known == key).unwrap_or(usize::MAX)
    });
    pins
}
