//! A click outside a popup (the dock's menu, the group panel, the notification area's panel)
//! for a popup Windows did not let come to the front, for one right after its Start menu or
//! Search closed. A popup in front hears that another window was clicked (it is
//! deactivated); one that is not never does, and would stay up. Such a popup looks for the
//! click itself, twenty times a second, until it closes.

use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId, KillTimer, SetTimer, WindowFromPoint, GA_ROOT,
};

/// The timer the popup's own window gets for it.
pub const TIMER: usize = 0x0D0C;
const EVERY_MS: u32 = 50;

thread_local! {
    /// For each popup watched: whether a button was down at the last look.
    static DOWN: RefCell<HashMap<isize, bool>> = RefCell::new(HashMap::new());
}

/// Just after `popup` was shown and asked to come forward: if Windows did not let it, it
/// starts looking for a click outside itself.
pub fn watch_if_behind(popup: HWND) {
    if unsafe { GetForegroundWindow() } == popup {
        return;
    }
    crate::log::info("A popup could not come to the front; it closes on a click elsewhere by itself.");
    DOWN.with(|down| down.borrow_mut().insert(popup.0 as isize, buttons_down()));
    unsafe {
        SetTimer(Some(popup), TIMER, EVERY_MS, None);
    }
}

/// The popup closed: it stops looking.
pub fn stop(popup: HWND) {
    if DOWN.with(|down| down.borrow_mut().remove(&(popup.0 as isize))).is_some() {
        unsafe {
            let _ = KillTimer(Some(popup), TIMER);
        }
    }
}

/// On the popup's timer: whether a mouse button went down since the last look, over a
/// window that is not HotDock's own (the dock and its popups see their own clicks).
pub fn clicked_outside(popup: HWND) -> bool {
    let now = buttons_down();
    let before = DOWN.with(|down| down.borrow_mut().insert(popup.0 as isize, now)).unwrap_or(now);
    if !now || before {
        return false;
    }
    unsafe {
        let mut at = POINT::default();
        if GetCursorPos(&mut at).is_err() {
            return false;
        }
        let under = GetAncestor(WindowFromPoint(at), GA_ROOT);
        let mut process = 0u32;
        GetWindowThreadProcessId(under, Some(&mut process));
        process != GetCurrentProcessId()
    }
}

fn buttons_down() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|button| unsafe { GetAsyncKeyState(i32::from(button.0)) } as u16 & 0x8000 != 0)
}
