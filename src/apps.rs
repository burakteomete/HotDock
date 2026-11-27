//! What the dock shows: the apps pinned to it, and the apps that have windows open.

use std::path::Path;

use windows::core::{Interface, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::UI::Shell::{
    ILFree, IShellLinkW, SHGetNameFromIDList, ShellLink, SIGDN_DESKTOPABSOLUTEPARSING,
};

use crate::tracker::AppWindow;
use crate::wide;

/// An app pinned to the dock.
#[derive(Clone, Debug)]
pub struct Pin {
    pub name: String,
    /// What a click opens: a shortcut or an executable.
    pub launch: String,
    /// The executable behind it, if known: this is what its windows are matched by.
    pub exe: String,
}

/// One button on the dock.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub launch: String,
    /// The file whose icon is shown.
    pub icon: String,
    pub pinned: bool,
    /// Its open windows, front to back.
    pub windows: Vec<isize>,
}

/// Where a shortcut points.
fn shortcut_target(shortcut: &Path) -> Option<String> {
    let file_name = wide(&shortcut.to_string_lossy());
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(PCWSTR(file_name.as_ptr()), STGM_READ).ok()?;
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
        .map(|path| Pin {
            name: path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            exe: shortcut_target(&path).unwrap_or_default(),
            launch: path.to_string_lossy().into_owned(),
        })
        .collect();
    pins.sort_by_key(|pin| pin.name.to_lowercase());
    // The folder can hold leftovers ("App (2)") that point at the same program.
    let mut seen: Vec<String> = Vec::new();
    pins.retain(|pin| {
        let key = pin.exe.to_lowercase();
        if key.is_empty() {
            return true;
        }
        let first = !seen.contains(&key);
        seen.push(key);
        first
    });
    pins
}

/// The dock's buttons: every pin, with its windows if it runs, then the running apps
/// that are not pinned, in the order their windows were first seen.
pub fn entries(pins: &[Pin], windows: &[AppWindow]) -> Vec<Entry> {
    let mut entries: Vec<Entry> = pins
        .iter()
        .map(|pin| Entry {
            name: pin.name.clone(),
            launch: pin.launch.clone(),
            icon: if pin.exe.is_empty() { pin.launch.clone() } else { pin.exe.clone() },
            pinned: true,
            windows: Vec::new(),
        })
        .collect();
    let mut unpinned: Vec<(String, Entry)> = Vec::new();
    for window in windows {
        if let Some(index) = pins.iter().position(|pin| !pin.exe.is_empty() && pin.exe.eq_ignore_ascii_case(&window.exe)) {
            entries[index].windows.push(window.hwnd);
        } else if let Some((_, entry)) = unpinned.iter_mut().find(|(exe, _)| exe.eq_ignore_ascii_case(&window.exe)) {
            entry.windows.push(window.hwnd);
        } else {
            let name = Path::new(&window.exe)
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            unpinned.push((
                window.exe.clone(),
                Entry {
                    name,
                    launch: window.exe.clone(),
                    icon: window.exe.clone(),
                    pinned: false,
                    windows: vec![window.hwnd],
                },
            ));
        }
    }
    // Stable order for the unpinned ones: by name, not by which window is in front.
    unpinned.sort_by_key(|(exe, _)| exe.to_lowercase());
    entries.extend(unpinned.into_iter().map(|(_, entry)| entry));
    entries
}
