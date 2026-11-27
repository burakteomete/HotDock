//! Where HotDock keeps its files: `%LOCALAPPDATA%\HotDock`.

use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("HotDock");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn log_file() -> PathBuf {
    data_dir().join("log.txt")
}

/// Written before the taskbar is touched; says how to put it back.
pub fn journal_file() -> PathBuf {
    data_dir().join("restore.json")
}

/// Times of the watchdog's recent restarts, to cap them.
pub fn restarts_file() -> PathBuf {
    data_dir().join("restarts.json")
}
