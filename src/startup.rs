//! Where HotDock can be started from: "Start with Windows" (a value under the user's own
//! Run key, the way Windows itself lists programs that start when you sign in; Task
//! Manager's Startup apps shows it), and shortcuts on the desktop and in the Start menu.
//! Nothing is written there until the user asks for it in Settings.
//!
//! One more value, under RunOnce, is HotDock's own safety net: it is there only while the
//! dock has the Windows taskbar taken over, and taken away the moment the taskbar is put
//! back. If a session ends without that (the power goes, Windows ends the dock before it
//! is done), Windows runs it once at the next sign-in and the taskbar is put back.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyValueW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, REG_SAM_FLAGS, REG_SZ, RRF_RT_REG_SZ,
};

use std::path::{Path, PathBuf};

use crate::wide;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager keeps which startup apps were turned off there.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const RUN_ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
const NAME: &str = "HotDock";
const RESCUE_NAME: &str = "HotDock.Rescue";
/// What Windows passes when it starts HotDock at sign-in, so the log can say so.
pub const AUTOSTART: &str = "--autostart";
/// The safety net's command: put the taskbar back if no dock does it.
pub const AFTER_SIGN_IN: &str = "--after-sign-in";

/// A path without "." steps ("C:\a\.\b" is "C:\a\b"), so the same program always reads
/// the same.
fn normalized(path: &Path) -> PathBuf {
    path.components().collect()
}

/// This program, wherever it is now.
fn program() -> Option<PathBuf> {
    std::env::current_exe().ok().map(|exe| normalized(&exe))
}

/// The program a command starts: the quoted part, or everything up to the first space.
fn program_of(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let path = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => command.split(' ').next()?,
    };
    (!path.is_empty()).then(|| normalized(Path::new(path)))
}

fn same_program(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// What the Run value holds for this program (quoted, since the path may have spaces).
fn command() -> Option<String> {
    Some(format!("\"{}\" {AUTOSTART}", program()?.display()))
}

/// Whether `command` starts the program `exe`, in whatever form it was written.
pub fn starts(command: &str, exe: &Path) -> bool {
    program_of(command).is_some_and(|program| same_program(&program, &normalized(exe)))
}

/// Whether the Run value starts this very program.
fn ours(saved: &str) -> bool {
    program().is_some_and(|exe| starts(saved, &exe))
}

/// Whether HotDock starts when the user signs in: our value is there, it starts this very
/// program, and it was not turned off in Task Manager.
pub fn enabled() -> bool {
    text(HKEY_CURRENT_USER, RUN, NAME).is_some_and(|saved| ours(&saved)) && !turned_off_in_task_manager()
}

/// A Run value that starts this program but was written in an older form (without the
/// sign-in mark, or with "." in its path) is written again in today's form. What the
/// user chose does not change, nor does a "turned off" in Task Manager.
pub fn tidy() {
    let (Some(saved), Some(wanted)) = (text(HKEY_CURRENT_USER, RUN, NAME), command()) else {
        return;
    };
    if saved.trim() == wanted || !ours(&saved) {
        return;
    }
    if write_text(RUN, NAME, &wanted) {
        crate::log::info("Start with Windows: its entry was written again in the current form.");
    }
}

/// How Windows treats our Run value at sign-in, in words (for the log and the test):
/// whether it is there, whether it starts this program, whether that program is on disk,
/// and whether it was turned off in Task Manager.
pub fn describe() -> String {
    program().map(|exe| describe_for(&exe)).unwrap_or_default()
}

/// The same, for the program `exe` (the test asks about the dock next to it).
pub fn describe_for(exe: &Path) -> String {
    let Some(saved) = text(HKEY_CURRENT_USER, RUN, NAME) else {
        return "off (no entry)".into();
    };
    let program = program_of(&saved);
    let found = program.as_ref().is_some_and(|path| path.is_file());
    let this = starts(&saved, exe);
    let approved = match approved_byte(NAME) {
        None => "never touched in Task Manager",
        Some(byte) if byte & 1 == 1 => "TURNED OFF in Task Manager",
        Some(_) => "on in Task Manager",
    };
    format!(
        "{} ({}; {}; {approved})",
        if this && found && approved_byte(NAME).is_none_or(|byte| byte & 1 == 0) { "on" } else { "off" },
        if this { "starts this HotDock" } else { "starts another program" },
        if found { "program found" } else { "PROGRAM MISSING" },
    )
}

/// Whether the program a command starts is on disk (for the test).
pub fn program_found(command: &str) -> bool {
    program_of(command).is_some_and(|path| path.is_file())
}

/// Puts the safety net in place (the dock has just taken the taskbar over).
pub fn arm_rescue() {
    if let Some(exe) = program() {
        let _ = write_text(RUN_ONCE, RESCUE_NAME, &format!("\"{}\" {AFTER_SIGN_IN}", exe.display()));
    }
}

/// Takes the safety net away (the taskbar has been put back).
pub fn disarm_rescue() {
    let (key, name) = (wide(RUN_ONCE), wide(RESCUE_NAME));
    let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr())) };
}

/// Whether the safety net is in place (for the test).
pub fn rescue_armed() -> bool {
    text(HKEY_CURRENT_USER, RUN_ONCE, RESCUE_NAME).is_some()
}

fn write_text(key: &str, name: &str, value: &str) -> bool {
    let (key, name, data) = (wide(key), wide(name), wide(value));
    let written = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), REG_SZ.0, Some(data.as_ptr().cast()), (data.len() * 2) as u32)
    };
    written.is_ok()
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
        if !write_text(RUN, NAME, &ours) {
            crate::log::warn("Start with Windows could not be turned on.");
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
    approved_byte(NAME).is_some_and(|byte| byte & 1 == 1)
}

/// The first of Task Manager's bytes for a Run value of the user's, if it wrote any.
pub fn approved_byte(name: &str) -> Option<u8> {
    let (key, name) = (wide(APPROVED), wide(name));
    let mut data = [0u8; 12];
    let mut size = data.len() as u32;
    let flags = windows::Win32::System::Registry::RRF_RT_REG_BINARY;
    let result = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), flags, None, Some(data.as_mut_ptr().cast()), Some(&mut size))
    };
    (result.is_ok() && size >= 1).then_some(data[0])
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

/// Where a shortcut to HotDock can go.
#[derive(Clone, Copy, Debug)]
pub enum Place {
    Desktop,
    StartMenu,
}

/// The shortcut's file: "HotDock.lnk" on the desktop or among the Start menu's programs.
pub fn shortcut_path(place: Place) -> Option<std::path::PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, FOLDERID_Desktop, FOLDERID_Programs, KF_FLAG_DEFAULT};
    let folder = match place {
        Place::Desktop => FOLDERID_Desktop,
        Place::StartMenu => FOLDERID_Programs,
    };
    unsafe {
        let found = SHGetKnownFolderPath(&folder, KF_FLAG_DEFAULT, None).ok()?;
        let path = found.to_string().ok();
        CoTaskMemFree(Some(found.0 as *const _));
        Some(std::path::PathBuf::from(path?).join("HotDock.lnk"))
    }
}

pub fn has_shortcut(place: Place) -> bool {
    shortcut_path(place).is_some_and(|path| path.is_file())
}

/// Makes the shortcut (to this program, wherever it is now) or takes it away.
pub fn set_shortcut(place: Place, on: bool) -> bool {
    let Some(path) = shortcut_path(place) else {
        return false;
    };
    if !on {
        let removed = !path.exists() || std::fs::remove_file(&path).is_ok();
        crate::log::info(&format!("Shortcut ({place:?}) {}.", if removed { "removed" } else { "could not be removed" }));
        return removed;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    make_shortcut(&path, &exe)
}

/// Makes (or makes again) a shortcut at `path` to the program `exe`.
pub fn make_shortcut(path: &Path, exe: &Path) -> bool {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let exe = normalized(exe);
    let made = unsafe {
        (|| -> windows::core::Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(exe.as_os_str()))?;
            if let Some(folder) = exe.parent() {
                link.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))?;
            }
            link.SetDescription(&HSTRING::from("HotDock"))?;
            link.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0)?;
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(path.as_os_str()), true)
        })()
    };
    match &made {
        Ok(()) => crate::log::info(&format!("Shortcut made: {}.", path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default())),
        Err(e) => crate::log::warn(&format!("Shortcut could not be made: {e}")),
    }
    made.is_ok()
}

/// Points "Start with Windows" at `exe` (the installed copy), keeping whether it is on.
pub fn point_to(exe: &Path) {
    if text(HKEY_CURRENT_USER, RUN, NAME).is_some() && write_text(RUN, NAME, &format!("\"{}\" {AUTOSTART}", normalized(exe).display())) {
        crate::log::info("Start with Windows: now starts the installed copy.");
    }
}
