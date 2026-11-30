//! The watchdog: the same exe started as `hotdock --watchdog <pid> <token>`.
//!
//! A process that dies cannot clean up after itself, so this second, tiny process waits
//! for the dock to end. A normal exit sets the "clean exit" event first and the watchdog
//! leaves quietly. Anything else (a crash, End task, taskkill) makes it put the Windows
//! taskbar back from the journal and then start HotDock again, at most
//! `MAX_RESTARTS` times within `RESTART_WINDOW_SECONDS` so a dock that keeps crashing
//! cannot loop forever.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateEventW, OpenEventW, OpenProcess, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
    INFINITE, PROCESS_SYNCHRONIZE, SYNCHRONIZATION_SYNCHRONIZE,
};

use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};

use crate::{journal, log, paths, process, taskbar, wide};

pub const MAX_RESTARTS: usize = 3;
pub const RESTART_WINDOW_SECONDS: u64 = 300;

fn clean_exit_name(pid: u32, token: &str) -> String {
    format!("Local\\HotDock.rs.Clean.{pid}.{token}")
}

/// Call on every orderly way out, after the taskbar has been restored: the watchdog
/// that got `clean_exit` from [`start`] then leaves without doing anything.
pub fn mark_clean_exit(clean_exit: isize) {
    if clean_exit != 0 {
        unsafe {
            let _ = SetEvent(HANDLE(clean_exit as _));
        }
    }
}

/// Starts the watchdog for this process. Returns the clean-exit event's handle.
pub fn start() -> Result<isize, String> {
    let pid = std::process::id();
    let token = format!("{:x}", journal::now_unix() ^ ((pid as u64) << 20));
    let name = wide(&clean_exit_name(pid, &token));
    let clean_exit = unsafe { CreateEventW(None, true, false, PCWSTR(name.as_ptr())) }
        .map_err(|e| format!("clean-exit event: {e}"))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (_, handle) = process::spawn(&exe, &["--watchdog", &pid.to_string(), &token])?;
    unsafe {
        let _ = CloseHandle(handle);
    }
    Ok(clean_exit.0 as isize)
}

/// The watchdog process itself.
pub fn run(arguments: &[String]) -> i32 {
    let (Some(pid), Some(token)) = (
        arguments.first().and_then(|a| a.parse::<u32>().ok()),
        arguments.get(1),
    ) else {
        return 2;
    };
    let name = wide(&clean_exit_name(pid, token));
    let clean_exit =
        unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) }.ok();
    let parent = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.ok();

    let clean = match (parent, clean_exit) {
        (Some(parent), Some(clean_exit)) => unsafe {
            let waited = WaitForMultipleObjects(&[parent, clean_exit], false, INFINITE);
            // The dock sets the event and then ends: look at the event once more.
            waited.0 == WAIT_OBJECT_0.0 + 1 || WaitForSingleObject(clean_exit, 0) == WAIT_OBJECT_0
        },
        (Some(parent), None) => unsafe {
            WaitForSingleObject(parent, INFINITE);
            false
        },
        // The dock is already gone. Its journal tells whether it left the taskbar taken over.
        (None, _) => !journal::exists(),
    };
    if clean {
        return 0;
    }

    log::warn(&format!("HotDock (process {pid}) ended without a clean exit."));
    // Windows is ending the session and ended the dock first: the taskbar goes back the
    // way the dock itself does it then, and nothing is started again.
    if unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0 {
        taskbar::put_back_at_session_end();
        log::info("Watchdog: the session is ending, so HotDock is not started again.");
        return 0;
    }
    if taskbar::restore() {
        log::info("Watchdog put the Windows taskbar back.");
    }
    if !restart_allowed() {
        log::warn("Watchdog: restart limit reached, HotDock stays closed.");
        return 0;
    }
    match std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| process::spawn(&exe, &[])) {
        Ok((new_pid, handle)) => {
            unsafe {
                let _ = CloseHandle(handle);
            }
            log::info(&format!("Watchdog started HotDock again (process {new_pid})."));
        }
        Err(e) => log::error(&format!("Watchdog could not start HotDock again: {e}")),
    }
    0
}

/// Records this restart and says whether it is within the limit.
fn restart_allowed() -> bool {
    let path = paths::restarts_file();
    let now = journal::now_unix();
    let mut times: Vec<u64> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    times.retain(|t| now.saturating_sub(*t) < RESTART_WINDOW_SECONDS);
    if times.len() >= MAX_RESTARTS {
        return false;
    }
    times.push(now);
    let _ = std::fs::write(&path, serde_json::to_string(&times).unwrap_or_default());
    true
}
