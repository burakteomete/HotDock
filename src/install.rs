//! Installing HotDock for this user (no administrator needed), and taking it away again.
//!
//! "Kur" on the Home page copies the running program to `%LOCALAPPDATA%\Programs\HotDock`,
//! puts a shortcut in the Start menu and lists HotDock among Windows' installed apps
//! (Settings → Apps), whose "Uninstall" runs `hotdock.exe --uninstall`. The installed copy
//! then takes over from the one that installed it. A newer download installed the same
//! way takes the installed copy's place.
//!
//! "Kaldır" gives the taskbar back, stops HotDock starting with Windows, takes the
//! shortcuts and the listing away and deletes the folder; HotDock's settings too, if asked.
//!
//! For the test program, `HOTDOCK_INSTALL_TEST=<folder>` installs into that folder under
//! another name, leaves starting with Windows and the desktop alone, and never deletes
//! the settings.

use std::path::{Path, PathBuf};

use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
    REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
};

use crate::{log, startup, wide};

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const SOURCE: &str = "https://github.com/burakteomete/HotDock";

/// Where an installation goes, and the names it is known by.
struct Places {
    folder: PathBuf,
    /// The key under `UNINSTALL` that lists it among the installed apps.
    key: String,
    /// The Start menu shortcut's file name.
    shortcut: String,
    /// The test program's installation: nothing outside its folder is touched but the
    /// listing and its own shortcut.
    test: bool,
}

fn places() -> Places {
    if let Some(folder) = std::env::var_os("HOTDOCK_INSTALL_TEST") {
        return Places { folder: PathBuf::from(folder), key: "HotDock.InstallTest".into(), shortcut: "HotDock install test.lnk".into(), test: true };
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    Places { folder: base.join("Programs").join("HotDock"), key: "HotDock".into(), shortcut: "HotDock.lnk".into(), test: false }
}

/// The folder HotDock is installed into.
pub fn folder() -> PathBuf {
    places().folder
}

/// The installed program (whether or not it is there).
pub fn installed_exe() -> PathBuf {
    places().folder.join("hotdock.exe")
}

/// A path without "." steps, for comparing.
fn normalized(path: &Path) -> String {
    path.components().collect::<PathBuf>().to_string_lossy().to_lowercase()
}

/// Whether this very program is the installed copy.
pub fn running_installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| normalized(&exe) == normalized(&installed_exe()))
}

/// The installed copy's version, if HotDock is installed (listed, and its program there).
pub fn installed_version() -> Option<String> {
    let places = places();
    if !places.folder.join("hotdock.exe").is_file() {
        return None;
    }
    read_text(&format!("{UNINSTALL}\\{}", places.key), "DisplayVersion")
}

/// How things stand, for the Home page.
pub enum State {
    /// Not installed: this copy runs from wherever it was downloaded or built.
    None,
    /// This is the installed copy.
    Here,
    /// Installed, and this is another copy (a newer download, or a build).
    Elsewhere,
}

pub fn state() -> State {
    match (installed_version().is_some(), running_installed()) {
        (false, _) => State::None,
        (true, true) => State::Here,
        (true, false) => State::Elsewhere,
    }
}

/// Installs this program: copies it into the folder (over an earlier copy), makes the
/// Start menu shortcut and the listing, and points "Start with Windows" and a desktop
/// shortcut, if there are such, at the installed copy. Returns the installed program.
pub fn install() -> Result<PathBuf, String> {
    let places = places();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let target = places.folder.join("hotdock.exe");
    std::fs::create_dir_all(&places.folder).map_err(|e| format!("the folder could not be made: {e}"))?;
    if normalized(&exe) != normalized(&target) {
        // Copied beside it first, then put in its place in one step.
        let fresh = places.folder.join("hotdock.exe.new");
        std::fs::copy(&exe, &fresh).map_err(|e| format!("the program could not be copied: {e}"))?;
        std::fs::rename(&fresh, &target).map_err(|e| {
            let _ = std::fs::remove_file(&fresh);
            format!("the installed copy could not be replaced (is it running?): {e}")
        })?;
    }
    // The Start menu shortcut.
    if let Some(link) = start_menu_link(&places) {
        if !startup::make_shortcut(&link, &target) {
            log::warn("Install: the Start menu shortcut could not be made.");
        }
    }
    if !places.test {
        // What pointed at this copy points at the installed one now.
        if startup::saved_command().is_some_and(|command| startup::starts(&command, &exe)) {
            startup::point_to(&target);
        }
        if let Some(desktop) = startup::shortcut_path(startup::Place::Desktop).filter(|link| link.is_file()) {
            startup::make_shortcut(&desktop, &target);
        }
    }
    list(&places, &target)?;
    log::info(&format!("Installed into {} (version {}).", places.folder.display(), env!("CARGO_PKG_VERSION")));
    Ok(target)
}

/// The Start menu shortcut's place.
fn start_menu_link(places: &Places) -> Option<PathBuf> {
    startup::shortcut_path(startup::Place::StartMenu).map(|path| path.with_file_name(&places.shortcut))
}

/// Lists the installed copy among Windows' installed apps.
fn list(places: &Places, target: &Path) -> Result<(), String> {
    let key = wide(&format!("{UNINSTALL}\\{}", places.key));
    let mut opened = HKEY::default();
    let created = unsafe {
        RegCreateKeyExW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut opened, None)
    };
    if created.is_err() {
        return Err(format!("Windows' list of installed apps refused HotDock ({created:?})"));
    }
    let exe = target.display().to_string();
    let today = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let size = std::fs::metadata(target).map(|meta| (meta.len() / 1024) as u32).unwrap_or(0);
    let texts = [
        ("DisplayName", if places.test { "HotDock (install test)".to_string() } else { "HotDock".to_string() }),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").to_string()),
        ("Publisher", "Burak".to_string()),
        ("DisplayIcon", format!("{exe},0")),
        ("InstallLocation", places.folder.display().to_string()),
        ("UninstallString", format!("\"{exe}\" --uninstall")),
        ("QuietUninstallString", format!("\"{exe}\" --uninstall --quiet")),
        ("URLInfoAbout", SOURCE.to_string()),
        ("InstallDate", format!("{:04}{:02}{:02}", today.wYear, today.wMonth, today.wDay)),
    ];
    let mut ok = true;
    for (name, value) in texts {
        let name = wide(name);
        let data: Vec<u8> = wide(&value).iter().flat_map(|unit| unit.to_le_bytes()).collect();
        ok &= unsafe { RegSetValueExW(opened, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&data)) }.is_ok();
    }
    for (name, value) in [("NoModify", 1u32), ("NoRepair", 1u32), ("EstimatedSize", size)] {
        let name = wide(name);
        ok &= unsafe { RegSetValueExW(opened, PCWSTR(name.as_ptr()), None, REG_DWORD, Some(&value.to_le_bytes())) }.is_ok();
    }
    unsafe {
        let _ = RegCloseKey(opened);
    }
    ok.then_some(()).ok_or_else(|| "some of the listing could not be written".into())
}

/// Takes the installation away: starting with Windows, the shortcuts, the listing, and
/// (once this program has ended) the folder; with `keep_settings` false, HotDock's settings
/// and log too. The taskbar is the caller's to give back first.
pub fn uninstall(keep_settings: bool) {
    let places = places();
    if !places.test {
        startup::set(false);
        if let Some(desktop) = startup::shortcut_path(startup::Place::Desktop).filter(|link| link.is_file()) {
            let _ = std::fs::remove_file(desktop);
        }
    }
    if let Some(link) = start_menu_link(&places).filter(|link| link.exists()) {
        let _ = std::fs::remove_file(link);
    }
    let key = wide(&format!("{UNINSTALL}\\{}", places.key));
    let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr())) };
    let mut folders = vec![places.folder.clone()];
    if !keep_settings && !places.test {
        folders.push(crate::paths::data_dir());
    }
    remove_later(&folders);
    log::info(&format!("Uninstalled{}.", if keep_settings || places.test { " (settings kept)" } else { ", settings too" }));
}

/// Deletes folders once this program (which may be running from one of them) has ended:
/// Windows' own command interpreter tries a few times over some seconds.
fn remove_later(folders: &[PathBuf]) {
    use std::os::windows::process::CommandExt;
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let mut script = String::from("/d /c");
    for round in 0..3 {
        script.push_str(if round == 0 { " ping -n 3 127.0.0.1" } else { " & ping -n 3 127.0.0.1" });
        for folder in folders {
            script.push_str(&format!(" & rmdir /s /q \"{}\"", folder.display()));
        }
    }
    // A console of its own that is never shown (CREATE_NO_WINDOW), which `ping` shares; with
    // no console at all (DETACHED_PROCESS) every `ping` opened a terminal window. Out of any
    // job this program is in, where that is allowed, so that it outlives it. It must not stand
    // in one of the folders itself (a process's current folder cannot be deleted): it starts
    // in Windows'.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    let mut failure = None;
    for flags in [CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW] {
        let started = std::process::Command::new(format!("{system}\\System32\\cmd.exe"))
            .raw_arg(&script)
            .current_dir(&system)
            .creation_flags(flags)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match started {
            Ok(_) => return,
            Err(e) => failure = Some(e),
        }
    }
    if let Some(e) = failure {
        log::warn(&format!("Uninstall: the folders could not be set to go ({e})."));
    }
}

/// `hotdock.exe --uninstall`, from Windows' list of installed apps: asks first (unless
/// `--quiet`), ends a running HotDock (the taskbar comes back), then uninstalls.
pub fn uninstall_from_windows(quiet: bool, keep_settings: bool) -> i32 {
    com();
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO};
    let ask = |text: &str, style| unsafe {
        let (text, title) = (wide(text), wide("HotDock"));
        MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), style)
    };
    let words = crate::words::uninstall_questions();
    let mut keep = keep_settings;
    if !quiet {
        if ask(words.0, MB_YESNO | MB_ICONQUESTION) != IDYES {
            return 1;
        }
        keep = ask(words.1, MB_YESNO | MB_ICONQUESTION) != IDYES;
    }
    // A running dock ends normally, giving the taskbar back (not for the test program's
    // installation: the dock running is not that one).
    if !places().test && crate::instance::dock_runs() {
        crate::instance::signal(crate::instance::EXIT_EVENT);
        let started = std::time::Instant::now();
        while crate::instance::dock_runs() && started.elapsed() < std::time::Duration::from_secs(10) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    if !places().test {
        crate::taskbar::force_restore();
    }
    uninstall(keep);
    if !quiet {
        ask(words.2, MB_OK | MB_ICONINFORMATION);
    }
    0
}

/// Started while another HotDock runs: if that one is the installed copy and this is
/// another (a newer download, a build), offers to take its place. Yes: the installed one
/// ends, this program is installed over it, and the installed copy starts (showing its
/// Home page). Returns whether this happened.
pub fn offer_update(running: &Path) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONQUESTION, MB_YESNO};
    if normalized(running) != normalized(&installed_exe()) || running_installed() {
        return false;
    }
    let installed = installed_version().unwrap_or_else(|| "?".into());
    let (text, title) = (wide(&crate::words::update_question(env!("CARGO_PKG_VERSION"), &installed)), wide("HotDock"));
    if unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), MB_YESNO | MB_ICONQUESTION) } != IDYES {
        return false;
    }
    crate::instance::signal(crate::instance::EXIT_EVENT);
    let started = std::time::Instant::now();
    while crate::instance::dock_runs() && started.elapsed() < std::time::Duration::from_secs(10) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    match install() {
        Ok(target) => match crate::process::spawn(&target, &["--show-home"]) {
            Ok((_, handle)) => unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(handle);
            },
            Err(e) => log::warn(&format!("Update: the installed copy could not be started: {e}")),
        },
        Err(e) => log::warn(&format!("Update failed: {e}")),
    }
    true
}

/// `hotdock.exe --install`: installs without asking, and without starting the installed
/// copy (for scripts and the test program).
pub fn install_quietly() -> i32 {
    com();
    match install() {
        Ok(_) => 0,
        Err(e) => {
            log::warn(&format!("Install failed: {e}"));
            1
        }
    }
}

/// Shortcuts are made through COM: a program started only to install or uninstall sets it
/// up first (the dock has it set up already).
fn com() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

/// Waits (up to ten seconds) for process `pid` to end: the copy that just installed this
/// one, or an older HotDock this one replaces.
pub fn wait_for(pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(process, 10_000);
            let _ = CloseHandle(process);
        }
    }
}

/// Whether the test's installation is listed (for the test program).
pub fn listed() -> bool {
    read_text(&format!("{UNINSTALL}\\{}", places().key), "DisplayName").is_some()
}

fn read_text(key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    let mut buffer = vec![0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    let result = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_SZ, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size))
    };
    if result.is_err() {
        return None;
    }
    let length = (size as usize / 2).saturating_sub(1).min(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..length]).trim_end_matches('\0').to_string())
}
