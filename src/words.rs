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
