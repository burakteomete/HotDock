//! A small local log file. Nothing here leaves the machine, and nothing personal is written.

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::Mutex;

use windows::Win32::System::SystemInformation::GetLocalTime;

const MAX_BYTES: u64 = 2 * 1024 * 1024;
static LOCK: Mutex<()> = Mutex::new(());

pub fn info(message: &str) {
    write("INFO", message);
}

/// For the test program (HOTDOCK_DUMP set): which window a mouse button or an activating
/// click reached, and where.
pub fn button(window: &str, message: u32, lparam: windows::Win32::Foundation::LPARAM) {
    const NAMES: [(u32, &str); 5] = [(0x0201, "left down"), (0x0202, "left up"), (0x0204, "right down"), (0x0205, "right up"), (0x0021, "an activating click")];
    let Some((_, name)) = NAMES.iter().find(|(id, _)| *id == message) else { return };
    if std::env::var_os("HOTDOCK_DUMP").is_none() {
        return;
    }
    let (x, y) = ((lparam.0 & 0xFFFF) as i16, ((lparam.0 >> 16) & 0xFFFF) as i16);
    let place = if message == 0x0021 { String::new() } else { format!(" at {x}, {y}") };
    write("INFO", &format!("Mouse: {name} reached the {window}{place}."));
}

pub fn warn(message: &str) {
    write("WARN", message);
}

pub fn error(message: &str) {
    write("ERROR", message);
}

fn write(level: &str, message: &str) {
    let _guard = LOCK.lock();
    let path = crate::paths::log_file();
    if std::fs::metadata(&path).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = std::fs::rename(&path, path.with_extension("old.txt"));
    }
    let now = unsafe { GetLocalTime() };
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(
            file,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} [{}] {} {}",
            now.wYear,
            now.wMonth,
            now.wDay,
            now.wHour,
            now.wMinute,
            now.wSecond,
            now.wMilliseconds,
            std::process::id(),
            level,
            message
        );
    }
}
