//! The Windows Start menu and Search: telling whether one of them is open.
//!
//! On Windows 11 the window in front is Search's program in both cases (Start has a search
//! box), so the program in front cannot tell them apart. The Start menu's own window can:
//! it is hidden ("cloaked") except while Start is open.

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetForegroundWindow, IsWindow, IsWindowVisible};

use crate::tracker;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Panel {
    Start = 1,
    Search = 2,
}

static START_WINDOW: AtomicIsize = AtomicIsize::new(0);

fn program_is(window: HWND, names: &[&str]) -> bool {
    tracker::program_of(window).is_some_and(|program| {
        let program = program.to_ascii_lowercase();
        names.iter().any(|name| program.ends_with(name))
    })
}

/// The Start menu's window. It exists all the time; found once and remembered.
fn start_window() -> Option<HWND> {
    let known = HWND(START_WINDOW.load(Ordering::SeqCst) as _);
    unsafe {
        if !known.is_invalid() && IsWindow(Some(known)).as_bool() {
            return Some(known);
        }
        let mut window = HWND::default();
        loop {
            window = FindWindowExW(None, Some(window), w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()).ok()?;
            if window.is_invalid() {
                return None;
            }
            if program_is(window, &["\\startmenuexperiencehost.exe"]) {
                START_WINDOW.store(window.0 as isize, Ordering::SeqCst);
                return Some(window);
            }
        }
    }
}

fn shown(window: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4);
        cloaked == 0 && IsWindowVisible(window).as_bool()
    }
}

/// Which panel is open right now, if any.
pub fn open() -> Option<Panel> {
    if start_window().is_some_and(shown) {
        return Some(Panel::Start);
    }
    let front = unsafe { GetForegroundWindow() };
    program_is(front, &["\\searchhost.exe", "\\searchapp.exe"]).then_some(Panel::Search)
}
