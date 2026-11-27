//! Starting and ending processes without sharing handles with them.

use std::path::Path;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    CreateProcessW, GetCurrentProcess, OpenProcess, TerminateProcess, CREATE_BREAKAWAY_FROM_JOB,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_TERMINATE, STARTUPINFOW,
};

use crate::wide;

/// Starts `exe` with plain arguments (no spaces or quotes inside them). The new process
/// inherits no handles, and leaves the caller's job if the job allows it, so it outlives
/// whoever started it. Returns its id and a handle the caller must close.
pub fn spawn(exe: &Path, arguments: &[&str]) -> Result<(u32, HANDLE), String> {
    let application = wide(&exe.to_string_lossy());
    let directory = exe.parent().map(|p| wide(&p.to_string_lossy()));
    let mut line = format!("\"{}\"", exe.display());
    for argument in arguments {
        line.push(' ');
        line.push_str(argument);
    }
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut last_error = String::new();
    for flags in [CREATE_BREAKAWAY_FROM_JOB, PROCESS_CREATION_FLAGS(0)] {
        let mut command = wide(&line);
        let mut created = PROCESS_INFORMATION::default();
        let result = unsafe {
            CreateProcessW(
                PCWSTR(application.as_ptr()),
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                false,
                flags,
                None,
                directory.as_ref().map(|d| PCWSTR(d.as_ptr())).unwrap_or(PCWSTR::null()),
                &startup,
                &mut created,
            )
        };
        match result {
            Ok(()) => {
                unsafe {
                    let _ = CloseHandle(created.hThread);
                }
                return Ok((created.dwProcessId, created.hProcess));
            }
            Err(e) => last_error = e.to_string(),
        }
    }
    Err(last_error)
}

/// Ends this process at once. For the dock's normal exit, after everything that matters
/// is done: unloading the graphics libraries the polite way can take seconds.
pub fn leave(code: u32) -> ! {
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), code);
    }
    std::process::exit(code as i32)
}

/// Ends a process abruptly, the way Task Manager's "End task" does.
pub fn kill(pid: u32) -> bool {
    unsafe {
        match OpenProcess(PROCESS_TERMINATE, false, pid) {
            Ok(handle) => {
                let done = TerminateProcess(handle, 1).is_ok();
                let _ = CloseHandle(handle);
                done
            }
            Err(_) => false,
        }
    }
}
