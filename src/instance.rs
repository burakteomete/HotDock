//! One HotDock at a time, and the named signals other processes use to talk to it.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, WPARAM,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, OpenMutexW, SetEvent, WaitForSingleObject,
    EVENT_MODIFY_STATE, INFINITE, SYNCHRONIZATION_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::wide;

const SINGLETON: &str = "Local\\HotDock.rs.Singleton";
/// Set by anyone who wants HotDock to close normally (the test station, `hotdock --quit`).
pub const EXIT_EVENT: &str = "Local\\HotDock.rs.Exit";
/// Set by a second start of the exe: the running HotDock opens its Home page.
pub const SHOW_HOME_EVENT: &str = "Local\\HotDock.rs.ShowHome";
/// The earlier, C# HotDock. Both would fight over the taskbar, so this one refuses to start beside it.
const OLD_HOTDOCK_SINGLETON: &str = "Local\\OpenTaskbar.Singleton";

/// Claims the single-instance mutex. `None` means another HotDock already runs.
/// The handle is kept for the life of the process on purpose.
pub fn claim() -> Option<HANDLE> {
    let name = wide(SINGLETON);
    unsafe {
        let handle = CreateMutexW(None, true, PCWSTR(name.as_ptr())).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(handle)
    }
}

/// Whether a HotDock dock runs in this session (it holds the single-instance mutex).
pub fn dock_runs() -> bool {
    mutex_exists(SINGLETON)
}

fn mutex_exists(name: &str) -> bool {
    let name = wide(name);
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) {
            Ok(handle) => {
                let _ = CloseHandle(handle);
                true
            }
            Err(_) => false,
        }
    }
}

pub fn old_hotdock_runs() -> bool {
    let name = wide(OLD_HOTDOCK_SINGLETON);
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) {
            Ok(handle) => {
                let _ = CloseHandle(handle);
                true
            }
            Err(_) => false,
        }
    }
}

/// Sets a named event that a running HotDock listens for. False if nobody listens.
pub fn signal(event: &str) -> bool {
    let name = wide(event);
    unsafe {
        match OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) {
            Ok(handle) => {
                let done = SetEvent(handle).is_ok();
                let _ = CloseHandle(handle);
                done
            }
            Err(_) => false,
        }
    }
}

/// Creates a named auto-reset event and posts `message` to `window` every time it is set.
pub fn listen(event: &str, window: HWND, message: u32) {
    let name = wide(event);
    let handle = match unsafe { CreateEventW(None, false, false, PCWSTR(name.as_ptr())) } {
        Ok(handle) => handle,
        Err(e) => {
            crate::log::warn(&format!("signal {event} is unavailable: {e}"));
            return;
        }
    };
    let (handle, window) = (handle.0 as isize, window.0 as isize);
    std::thread::spawn(move || loop {
        unsafe {
            WaitForSingleObject(HANDLE(handle as _), INFINITE);
            let _ = PostMessageW(Some(HWND(window as _)), message, WPARAM(0), LPARAM(0));
        }
    });
}
