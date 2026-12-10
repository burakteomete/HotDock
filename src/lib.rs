//! HotDock: a dock for Windows that takes the place of the taskbar.
//!
//! This crate is the whole application. `main.rs` is the dock itself (and, with
//! `--watchdog`, the small guard process that brings the Windows taskbar back if the
//! dock dies). The library side is public so that tests on a real desktop can start,
//! kill and inspect the dock.

pub mod appid;
pub mod claude;
pub mod clock;
pub mod apps;
pub mod battery;
pub mod dock;
pub mod gfx;
pub mod github;
pub mod icons;
pub mod import;
pub mod install;
pub mod instance;
pub mod journal;
pub mod jumplist;
pub mod log;
pub mod media;
pub mod menu;
pub mod outside;
pub mod panels;
pub mod paths;
pub mod preview;
pub mod probe;
pub mod process;
pub mod settings;
pub mod settings_pages;
pub mod settings_window;
pub mod shadow;
pub mod startup;
pub mod status;
pub mod system;
pub mod taskbar;
pub mod tracker;
pub mod tray;
pub mod traypanel;
pub mod ui;
pub mod watchdog;
pub mod webview;
pub mod words;

/// Null-terminated UTF-16 copy of `text` for Win32 calls.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
