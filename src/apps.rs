//! What the dock shows: the apps pinned to it, and the apps that have windows open.

use std::path::Path;

use serde::{Deserialize, Serialize};

use windows::core::{Interface, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::UI::Shell::{
    ILFree, IShellLinkW, SHGetNameFromIDList, ShellLink, SIGDN_DESKTOPABSOLUTEPARSING,
};

use crate::tracker::AppWindow;
use crate::{appid, wide};

/// An app pinned to the dock.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pin {
    pub name: String,
    /// What a click opens: a shortcut or an executable.
    pub launch: String,
    /// The executable behind it, if known.
    pub exe: String,
    /// Its application id, if the shortcut carries one. Windows are matched by this first.
    #[serde(default)]
    pub app_id: Option<String>,
}

/// A group of pinned apps, as the settings keep it: its number, its name and its apps
/// (by `Entry::key`) in their order. The first four are what its button shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: u32,
    pub name: String,
    pub apps: Vec<String>,
}

/// What a group's button holds: the group, and its apps as the dock knows them now (with
/// their windows).
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: u32,
    pub name: String,
    pub apps: Vec<Entry>,
}

/// One button on the dock.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub launch: String,
    /// The file (or shell name) whose icon is shown.
    pub icon: String,
    pub pinned: bool,
    /// Its place among the pins, if it is one.
    pub pin: Option<usize>,
    /// The program behind it and its application id, as far as known.
    pub exe: String,
    pub app_id: Option<String>,
    /// Its open windows, front to back. A group's: those of all its apps.
    pub windows: Vec<isize>,
    /// Set when the button is a group of apps rather than one app.
    pub group: Option<Folder>,
}

impl Entry {
    /// This app as a pin.
    /// What the dock remembers this app's place by: its application id, else its program.
    pub fn key(&self) -> String {
        match &self.group {
            Some(folder) => group_key(folder.id),
            None => self.app_id.clone().unwrap_or_else(|| self.exe.clone()).to_lowercase(),
        }
    }

    pub fn to_pin(&self) -> Pin {
        Pin { name: self.name.clone(), launch: self.launch.clone(), exe: self.exe.clone(), app_id: self.app_id.clone() }
    }
}

/// What the dock remembers a group's place by.
pub fn group_key(id: u32) -> String {
    format!("group:{id}")
}

/// Where a shortcut points, and the application id it carries.
fn read_shortcut(shortcut: &Path) -> (Option<String>, Option<String>) {
    let file_name = wide(&shortcut.to_string_lossy());
    unsafe {
        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else {
            return (None, None);
        };
        let loaded = link
            .cast::<IPersistFile>()
            .and_then(|file| file.Load(PCWSTR(file_name.as_ptr()), STGM_READ));
        if loaded.is_err() {
            return (None, None);
        }
        (target_of(&link), appid::of_shortcut(&link))
    }
}

unsafe fn target_of(link: &IShellLinkW) -> Option<String> {
    let mut target = [0u16; 1024];
    let _ = link.GetPath(&mut target, std::ptr::null_mut(), 0);
    let length = target.iter().position(|c| *c == 0).unwrap_or(0);
    if length > 0 {
        return Some(String::from_utf16_lossy(&target[..length]));
    }
    // No file behind it. A shortcut to a place in the shell ("File Explorer", "This PC")
    // is opened by Explorer, so its windows are Explorer's.
    let place = link.GetIDList().ok()?;
    let name = SHGetNameFromIDList(place, SIGDN_DESKTOPABSOLUTEPARSING).ok();
    ILFree(Some(place));
    let name = name?;
    let in_shell = name.to_string().is_ok_and(|text| text.starts_with("::{"));
    CoTaskMemFree(Some(name.0 as *const std::ffi::c_void));
    in_shell.then(explorer_path)
}

fn explorer_path() -> String {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    format!("{windows}\\explorer.exe")
}

/// The apps pinned to the Windows taskbar: the starting point for a new dock.
/// (Store apps are pinned there in a different way and are not found by this yet.)
pub fn windows_taskbar_pins() -> Vec<Pin> {
    let Some(roaming) = std::env::var_os("APPDATA") else {
        return Vec::new();
    };
    let folder = Path::new(&roaming)
        .join("Microsoft")
        .join("Internet Explorer")
        .join("Quick Launch")
        .join("User Pinned")
        .join("TaskBar");
    let Ok(files) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut pins: Vec<Pin> = files
        .filter_map(|file| file.ok())
        .map(|file| file.path())
        .filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
        .map(|path| {
            let (target, app_id) = read_shortcut(&path);
            Pin {
                name: path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                exe: target.unwrap_or_default(),
                launch: path.to_string_lossy().into_owned(),
                app_id,
            }
        })
        .collect();
    pins.sort_by_key(|pin| pin.name.to_lowercase());
    // The folder can hold leftovers ("App (2)") that point at the same program.
    let mut seen: Vec<String> = Vec::new();
    pins.retain(|pin| {
        if pin.exe.is_empty() {
            return true;
        }
        let key = format!("{}|{}", pin.exe, pin.app_id.as_deref().unwrap_or("")).to_lowercase();
        let first = !seen.contains(&key);
        seen.push(key);
        first
    });
    pins
}

/// Which pin a window belongs to. Like the Windows taskbar: the same application id, or,
/// when one of the two has no id, the same program. A window whose id differs from the
/// pin's is a different app even if the program is the same (a web app run by a browser).
fn pin_of(pins: &[Pin], window: &AppWindow) -> Option<usize> {
    if let Some(id) = &window.app_id {
        if let Some(index) = pins.iter().position(|pin| pin.app_id.as_ref().is_some_and(|p| p.eq_ignore_ascii_case(id))) {
            return Some(index);
        }
    }
    pins.iter().position(|pin| {
        !pin.exe.is_empty()
            && (pin.app_id.is_none() || window.app_id.is_none())
            && crate::import::program_key(&pin.exe) == crate::import::program_key(&window.exe)
    })
}

/// Where a pin's icon comes from: a Store app's from Windows' own list (its program's path
/// changes with every update), a program's from the program, anything else from the shortcut.
fn pin_icon(pin: &Pin) -> String {
    let packaged = crate::import::package_family(&pin.exe).is_some();
    match &pin.app_id {
        Some(id) if (packaged || pin.exe.is_empty()) && appid::display_name(id).is_some() => appid::shell_path(id),
        _ if !pin.exe.is_empty() && Path::new(&pin.exe).exists() => pin.exe.clone(),
        _ => pin.launch.clone(),
    }
}

/// A button for a running app that is not pinned.
fn running_entry(window: &AppWindow) -> Entry {
    // An app Windows lists by its id (Store apps above all) is named, drawn and opened through it.
    if let Some((id, name)) = window.app_id.as_ref().and_then(|id| Some((id, appid::display_name(id)?))) {
        let path = appid::shell_path(id);
        return Entry {
            name,
            launch: path.clone(),
            icon: path,
            pinned: false,
            pin: None,
            exe: window.exe.clone(),
            app_id: Some(id.clone()),
            windows: vec![window.hwnd],
            group: None,
        };
    }
    // The program's own description ("Steam"), as Windows shows it; else its file name.
    let name = crate::appid::program_name(&window.exe).unwrap_or_else(|| {
        Path::new(&window.exe)
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    Entry {
        name,
        launch: window.exe.clone(),
        icon: window.exe.clone(),
        pinned: false,
        pin: None,
        exe: window.exe.clone(),
        app_id: window.app_id.clone(),
        windows: vec![window.hwnd],
        group: None,
    }
}

/// Where an app comes onto the bar among the apps: `groups` says which of the apps there now
/// are groups, `at` is where it would go, `tiles` whether a tile sits right before and
/// right after the apps. Next to the tiles a row of groups at an end of the apps reads as
/// part of the widgets, so an app that would land in it, or between it and the tiles,
/// goes on its near side instead: before such a row at the right end, after it at the left.
pub fn edge_place(groups: &[bool], at: usize, tiles: (bool, bool)) -> usize {
    let len = groups.len();
    let at = at.min(len);
    // At the right end: only groups from here on, and a group just before.
    if tiles.1 && groups[at..].iter().all(|group| *group) && at > 0 && groups[at - 1] {
        let mut place = at;
        while place > 0 && groups[place - 1] {
            place -= 1;
        }
        // (All of them groups, with tiles on both sides: the left end decides below.)
        if place > 0 || !tiles.0 {
            return place;
        }
    }
    // At the left end: only groups before here, and a group just after.
    if tiles.0 && groups[..at].iter().all(|group| *group) && at < len && groups[at] {
        let mut place = at;
        while place < len && groups[place] {
            place += 1;
        }
        return place;
    }
    at
}

/// The dock's apps: the pins, then the running apps that are not pinned, with the apps of a
/// group gathered into one button for it; in the order the user dragged them into (`order`,
/// by `Entry::key`), apps it has no place for at the end (see `edge_place`; `tiles`: a tile
/// right before and right after the apps).
pub fn entries(pins: &[Pin], windows: &[AppWindow], order: &[String], groups: &[Group], tiles: (bool, bool)) -> Vec<Entry> {
    let mut entries: Vec<Entry> = pins
        .iter()
        .enumerate()
        .map(|(index, pin)| Entry {
            name: pin.name.clone(),
            launch: pin.launch.clone(),
            icon: pin_icon(pin),
            pinned: true,
            pin: Some(index),
            exe: pin.exe.clone(),
            app_id: pin.app_id.clone(),
            windows: Vec::new(),
            group: None,
        })
        .collect();
    // Unpinned apps, each under the key that makes its windows one app.
    let mut unpinned: Vec<(String, Entry)> = Vec::new();
    for window in windows {
        if let Some(index) = pin_of(pins, window) {
            entries[index].windows.push(window.hwnd);
            continue;
        }
        let key = window.app_id.clone().unwrap_or_else(|| window.exe.clone()).to_lowercase();
        match unpinned.iter_mut().find(|(known, _)| *known == key) {
            Some((_, entry)) => entry.windows.push(window.hwnd),
            None => unpinned.push((key, running_entry(window))),
        }
    }
    // A stable order: by name, not by which window happens to be in front.
    unpinned.sort_by_key(|(_, entry)| entry.name.to_lowercase());
    entries.extend(unpinned.into_iter().map(|(_, entry)| entry));
    // A group's apps leave the bar for their group's button, in the group's order.
    for group in groups {
        let mut apps = Vec::new();
        for key in &group.apps {
            if let Some(at) = entries.iter().position(|entry| entry.group.is_none() && entry.key() == *key) {
                apps.push(entries.remove(at));
            }
        }
        if apps.is_empty() {
            continue;
        }
        let windows = apps.iter().flat_map(|app| app.windows.iter().copied()).collect();
        entries.push(Entry {
            name: group.name.clone(),
            launch: String::new(),
            icon: String::new(),
            pinned: true,
            pin: None,
            exe: String::new(),
            app_id: None,
            windows,
            group: Some(Folder { id: group.id, name: group.name.clone(), apps }),
        });
    }
    // Where the user put them, as the Windows taskbar remembers it, pinned or not.
    if !order.is_empty() {
        let known = |entry: &Entry| order.iter().any(|key| *key == entry.key());
        entries.sort_by_key(|entry| order.iter().position(|key| *key == entry.key()).unwrap_or(usize::MAX));
        // Apps not placed yet come at the end, but before any groups that close the row:
        // next to the tiles that follow, the eye counts those groups with the widgets, and
        // a new app has no business between them.
        let placed = entries.iter().take_while(|entry| known(entry)).count();
        let kinds: Vec<bool> = entries[..placed].iter().map(|entry| entry.group.is_some()).collect();
        let before_groups = edge_place(&kinds, placed, (false, tiles.1));
        if before_groups < placed && placed < entries.len() {
            let mut newcomers: Vec<Entry> = entries.drain(placed..).collect();
            let groups_at_end: Vec<Entry> = entries.drain(before_groups..).collect();
            entries.append(&mut newcomers);
            entries.extend(groups_at_end);
        }
    }
    entries
}
