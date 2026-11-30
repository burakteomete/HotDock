//! Taking the Windows taskbar out of the way, and putting it back.
//!
//! Taking over: remember the taskbar's state in the journal, switch it to auto-hide (so
//! Windows gives its strip of the screen back to applications) and hide its windows on
//! every monitor. Restoring: show the windows again and return the remembered state.
//! Restoring is safe to run any number of times, from any process.

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetPropW, GetWindowThreadProcessId, IsWindowVisible, ShowWindow,
    SW_HIDE, SW_SHOWNOACTIVATE,
};

use crate::journal::{self, Journal};

pub const STATE_AUTO_HIDE: u32 = 0x1;
pub const STATE_ALWAYS_ON_TOP: u32 = 0x2;

static SHOWN_AGAIN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// One taskbar window: the main one, or the one on another monitor.
#[derive(Clone, Copy)]
pub struct Tray {
    pub window: HWND,
    pub primary: bool,
}

/// `window` as a Windows taskbar, if it is one.
pub fn as_tray(window: HWND) -> Option<Tray> {
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(window, &mut name) } as usize;
    let class = String::from_utf16_lossy(&name[..length]);
    let primary = class == "Shell_TrayWnd";
    if !primary && class != "Shell_SecondaryTrayWnd" {
        return None;
    }
    // Only Explorer's own: a window of ours never counts as the Windows taskbar, nor does
    // the dock's stand-in for the notification area (seen from another process).
    let stand_in = unsafe { !GetPropW(window, crate::tray::MARK).is_invalid() };
    (owner_of(window) != std::process::id() && !stand_in).then_some(Tray { window, primary })
}

pub fn owner_of(window: HWND) -> u32 {
    let mut owner = 0u32;
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut owner));
    }
    owner
}

unsafe extern "system" fn collect(window: HWND, param: LPARAM) -> BOOL {
    let list = &mut *(param.0 as *mut Vec<Tray>);
    if let Some(tray) = as_tray(window) {
        list.push(tray);
    }
    BOOL(1)
}

/// Every Windows taskbar window that exists right now.
pub fn trays() -> Vec<Tray> {
    let mut list: Vec<Tray> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut list as *mut _ as isize));
    }
    list
}

pub fn primary() -> Option<HWND> {
    trays().into_iter().find(|t| t.primary).map(|t| t.window)
}

/// Whether the main Windows taskbar is on screen.
pub fn is_visible() -> bool {
    primary().map(|w| unsafe { IsWindowVisible(w).as_bool() }).unwrap_or(false)
}

/// How many taskbars (all monitors) are on screen, and how many exist.
pub fn visible_count() -> (usize, usize) {
    let all = trays();
    let visible = all.iter().filter(|t| unsafe { IsWindowVisible(t.window).as_bool() }).count();
    (visible, all.len())
}

fn bar_data(window: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: window,
        ..Default::default()
    }
}

/// The taskbar's auto-hide / always-on-top bits.
pub fn state() -> u32 {
    let mut data = bar_data(primary().unwrap_or_default());
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) as u32 }
}

fn set_state(state: u32) {
    let Some(window) = primary() else { return };
    let mut data = bar_data(window);
    data.lParam = LPARAM(state as isize);
    unsafe {
        SHAppBarMessage(ABM_SETSTATE, &mut data);
    }
}

fn hide_all() {
    for tray in trays() {
        unsafe {
            let _ = ShowWindow(tray.window, SW_HIDE);
        }
    }
}

fn show_all() {
    for tray in trays() {
        unsafe {
            let _ = ShowWindow(tray.window, SW_SHOWNOACTIVATE);
        }
    }
}

/// Takes the taskbar over. The journal is on disk before anything changes; if it cannot
/// be written, nothing is changed.
pub fn take_over() -> Result<(), String> {
    // A journal left by an earlier run already holds the true original state.
    let original = journal::read().map(|j| j.original_state).unwrap_or_else(state);
    journal::write(&Journal {
        original_state: original,
        pid: std::process::id(),
        written_unix: journal::now_unix(),
        session_ended: false,
    })
    .map_err(|e| format!("restore journal could not be written: {e}"))?;
    apply();
    Ok(())
}

/// Hides the taskbar again (after Explorer restarted, or when Windows showed it on its own).
pub fn apply() {
    if state() & STATE_AUTO_HIDE == 0 {
        set_state(STATE_AUTO_HIDE | STATE_ALWAYS_ON_TOP);
    }
    hide_all();
}

/// Windows shows its taskbar again now and then (always once, shortly after the switch to
/// auto-hide). The dock calls this the moment a taskbar window is shown, and on a slow
/// timer as a second line of defence.
pub fn hide_again(tray: Tray, noticed_by: &str) {
    unsafe {
        if !IsWindowVisible(tray.window).as_bool() {
            return;
        }
        let _ = ShowWindow(tray.window, SW_HIDE);
    }
    // Worth knowing while this is young: how often it happens, and who caught it.
    if SHOWN_AGAIN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 40 {
        crate::log::info(&format!(
            "Windows showed its taskbar again (primary: {}); hidden by the {noticed_by}.",
            tray.primary
        ));
    }
}

pub fn keep_hidden() {
    for tray in trays() {
        hide_again(tray, "timer");
    }
}

/// Puts the taskbar back from the journal. Returns whether there was anything to restore.
pub fn restore() -> bool {
    let Some(journal) = journal::read() else {
        return false;
    };
    show_all();
    set_state(journal.original_state);
    show_all();
    journal::clear();
    let (visible, all) = visible_count();
    crate::log::info(&format!("Taskbar restored: {visible} of {all} taskbar windows on screen."));
    true
}

/// Windows is ending the session (sign out, restart, shut down): the taskbar is put back
/// at once, before anything else the dock does on its way out. The journal stays, marked,
/// until the next sign-in: if Explorer did not keep the setting, it is put back again then.
pub fn put_back_at_session_end() {
    let Some(mut journal) = journal::read() else {
        return;
    };
    show_all();
    set_state(journal.original_state);
    show_all();
    journal.session_ended = true;
    let _ = journal::write(&journal);
    let (visible, all) = visible_count();
    crate::log::info(&format!(
        "Session ending: taskbar put back ({visible} of {all} taskbar windows on screen, auto-hide {}).",
        if state() & STATE_AUTO_HIDE != 0 { "on" } else { "off" }
    ));
}

/// `hotdock --after-sign-in`, run once by Windows when a session ended with the taskbar
/// still taken over. A dock that starts with Windows sees the journal itself; otherwise,
/// once Explorer's taskbar is there and no dock has come (`wait_seconds` after sign-in;
/// the test passes 0), the taskbar is put back here.
pub fn after_sign_in(wait_seconds: u64) {
    let started = std::time::Instant::now();
    loop {
        if crate::instance::dock_runs() {
            crate::log::info("Sign-in check: a HotDock is running and looks after the taskbar itself.");
            return;
        }
        if !journal::exists() {
            return;
        }
        let waited = started.elapsed().as_secs();
        if (waited >= wait_seconds && primary().is_some()) || waited >= wait_seconds.max(120) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    if restore() {
        crate::log::info("Sign-in check: no dock came, so the Windows taskbar was put back from the last session's journal.");
    }
}

/// Rescue (`hotdock --restore`): shows the taskbar no matter what the journal says.
pub fn force_restore() {
    if !restore() {
        // No journal: the auto-hide setting may be the user's own, so only show the windows.
        show_all();
    }
}
