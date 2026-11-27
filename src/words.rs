//! The few words the dock itself shows, in Turkish or English after the Windows display language.

use windows::Win32::Globalization::GetUserDefaultUILanguage;

fn turkish() -> bool {
    // The low ten bits are the language; 0x1F is Turkish.
    unsafe { GetUserDefaultUILanguage() & 0x3FF == 0x1F }
}

pub fn start() -> &'static str {
    if turkish() { "Başlat" } else { "Start" }
}

pub fn search() -> &'static str {
    if turkish() { "Ara" } else { "Search" }
}

pub fn open() -> &'static str {
    if turkish() { "Aç" } else { "Open" }
}

pub fn new_window() -> &'static str {
    if turkish() { "Yeni pencere" } else { "New window" }
}

pub fn pin() -> &'static str {
    if turkish() { "Dock'a sabitle" } else { "Pin to dock" }
}

pub fn unpin() -> &'static str {
    if turkish() { "Sabitlemeyi kaldır" } else { "Unpin from dock" }
}

pub fn close_window() -> &'static str {
    if turkish() { "Pencereyi kapat" } else { "Close window" }
}

pub fn close_all_windows() -> &'static str {
    if turkish() { "Tüm pencereleri kapat" } else { "Close all windows" }
}

pub fn task_manager() -> &'static str {
    if turkish() { "Görev Yöneticisi" } else { "Task Manager" }
}

pub fn quit() -> &'static str {
    if turkish() { "HotDock'u kapat" } else { "Quit HotDock" }
}
