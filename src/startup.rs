//! "Start with Windows": a value under the user's own Run key, the way Windows itself
//! lists programs that start when you sign in (Task Manager's Startup apps shows it).
//! Nothing is written until the user turns the switch on in Settings.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyValueW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, REG_SAM_FLAGS, REG_SZ, RRF_RT_REG_SZ,
};

use crate::wide;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager keeps which startup apps were turned off there.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const NAME: &str = "HotDock";

/// This program's path, as the Run value holds it (quoted, since it may have spaces).
fn command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\"", exe.display()))
}

/// Whether HotDock starts when the user signs in: our value is there, it starts this very
/// program, and it was not turned off in Task Manager.
pub fn enabled() -> bool {
    let (Some(saved), Some(ours)) = (text(HKEY_CURRENT_USER, RUN, NAME), command()) else {
        return false;
    };
    saved.trim().eq_ignore_ascii_case(&ours) && !turned_off_in_task_manager()
}

/// What our Run value starts, if there is one (for the station test).
pub fn saved_command() -> Option<String> {
    text(HKEY_CURRENT_USER, RUN, NAME)
}

/// Turns starting with Windows on (for this program, wherever it is now) or off.
pub fn set(on: bool) -> bool {
    let (key, name) = (wide(RUN), wide(NAME));
    if on {
        let Some(ours) = command() else {
            return false;
        };
        let data = wide(&ours);
        let written = unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), REG_SZ.0, Some(data.as_ptr().cast()), (data.len() * 2) as u32)
        };
        if written.is_err() {
            crate::log::warn(&format!("Start with Windows could not be turned on ({written:?})."));
            return false;
        }
        // Turned off in Task Manager earlier: the user has now asked for it again. Without
        // a mark there, Windows starts it.
        if turned_off_in_task_manager() {
            let approved = wide(APPROVED);
            let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(approved.as_ptr()), PCWSTR(name.as_ptr())) };
        }
        crate::log::info("Start with Windows: on.");
    } else {
        let removed = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr())) };
        if removed.is_err() && removed != ERROR_FILE_NOT_FOUND {
            crate::log::warn(&format!("Start with Windows could not be turned off ({removed:?})."));
            return false;
        }
        crate::log::info("Start with Windows: off.");
    }
    true
}

/// Task Manager writes 12 bytes for each startup app it has seen; an odd first byte means
/// it was turned off there.
fn turned_off_in_task_manager() -> bool {
    let (key, name) = (wide(APPROVED), wide(NAME));
    let mut data = [0u8; 12];
    let mut size = data.len() as u32;
    let flags = windows::Win32::System::Registry::RRF_RT_REG_BINARY;
    let result = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), flags, None, Some(data.as_mut_ptr().cast()), Some(&mut size))
    };
    result.is_ok() && size >= 1 && data[0] & 1 == 1
}

fn text(root: HKEY, key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    let mut buffer = vec![0u16; 2048];
    let mut size = (buffer.len() * 2) as u32;
    let result = unsafe {
        RegGetValueW(root, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_SZ, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size))
    };
    if result.is_err() {
        return None;
    }
    let length = (size as usize / 2).saturating_sub(1).min(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..length]).trim_end_matches('\0').to_string())
}

/// Every Run value (the user's, the machine's, the machine's 32-bit ones) whose name or
/// command mentions HotDock or the dock it grew out of: where, name, command. For the
/// station test, to see what else starts a dock when Windows starts.
pub fn related_entries() -> Vec<(String, String, String)> {
    let places: [(&str, HKEY, REG_SAM_FLAGS); 3] = [
        ("user", HKEY_CURRENT_USER, KEY_READ),
        ("machine", HKEY_LOCAL_MACHINE, KEY_READ),
        ("machine 32-bit", HKEY_LOCAL_MACHINE, REG_SAM_FLAGS(KEY_READ.0 | KEY_WOW64_32KEY.0)),
    ];
    let mut found = Vec::new();
    for (place, root, access) in places {
        let key = wide(RUN);
        let mut opened = HKEY::default();
        if unsafe { RegOpenKeyExW(root, PCWSTR(key.as_ptr()), None, access, &mut opened) }.is_err() {
            continue;
        }
        for index in 0.. {
            let mut name = vec![0u16; 512];
            let mut name_length = name.len() as u32;
            let mut data = vec![0u8; 4096];
            let mut data_length = data.len() as u32;
            let mut kind = 0u32;
            let result = unsafe {
                RegEnumValueW(
                    opened,
                    index,
                    Some(windows::core::PWSTR(name.as_mut_ptr())),
                    &mut name_length,
                    None,
                    Some(&mut kind),
                    Some(data.as_mut_ptr()),
                    Some(&mut data_length),
                )
            };
            if result == ERROR_NO_MORE_ITEMS {
                break;
            }
            if result.is_err() {
                continue;
            }
            let name = String::from_utf16_lossy(&name[..name_length as usize]);
            let units: Vec<u16> = data[..data_length as usize].chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
            let command = String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
            let both = format!("{name} {command}").to_lowercase();
            if both.contains("hotdock") || both.contains("opentaskbar") {
                found.push((place.to_string(), name, command));
            }
        }
        unsafe {
            let _ = RegCloseKey(opened);
        }
    }
    found
}
