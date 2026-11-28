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

pub fn recent() -> &'static str {
    if turkish() { "En Son" } else { "Recent" }
}

pub fn frequent() -> &'static str {
    if turkish() { "Sık Kullanılan" } else { "Frequent" }
}

pub fn tasks() -> &'static str {
    if turkish() { "Görevler" } else { "Tasks" }
}

pub fn pinned() -> &'static str {
    if turkish() { "Sabit" } else { "Pinned" }
}

pub fn show_hidden_icons() -> &'static str {
    if turkish() { "Gizli simgeleri göster" } else { "Show hidden icons" }
}

pub fn no_icons() -> &'static str {
    if turkish() { "Simge yok" } else { "No icons" }
}

pub fn not_connected() -> &'static str {
    if turkish() { "Bağlı değil" } else { "Not connected" }
}

pub fn no_internet() -> &'static str {
    if turkish() { "internet yok" } else { "no internet" }
}

pub fn no_speakers() -> &'static str {
    if turkish() { "Ses aygıtı yok" } else { "No audio device" }
}

pub fn muted() -> &'static str {
    if turkish() { "Ses kapalı" } else { "Muted" }
}

pub fn volume(percent: u32) -> String {
    if turkish() { format!("Ses %{percent}") } else { format!("Volume {percent}%") }
}

pub fn nothing_playing() -> &'static str {
    if turkish() { "Hiçbir şey çalmıyor" } else { "Nothing playing" }
}
