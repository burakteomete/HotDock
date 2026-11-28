//! The Windows Start menu, Search and the calendar: telling whether one of them is open,
//! and keeping them above the bar.
//!
//! On Windows 11 the window in front is Search's program in both cases (Start has a search
//! box), so the program in front cannot tell them apart. The Start menu's own window can:
//! it is hidden ("cloaked") except while Start is open.

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetForegroundWindow, GetWindowRect, IsWindow, IsWindowVisible, SetWindowPos,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
};

use crate::tracker;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Panel {
    Start = 1,
    Search = 2,
    /// The calendar with the notifications (Win+N).
    Calendar = 3,
    /// The quick settings: network, sound, brightness (Win+A). It comes from the same
    /// program as the calendar, so `open` reports either as `Calendar`.
    QuickSettings = 4,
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
    if program_is(front, SEARCH_PROGRAMS) {
        return Some(Panel::Search);
    }
    program_is(front, SHELL_PANELS).then_some(Panel::Calendar)
}

const SEARCH_PROGRAMS: &[&str] = &["\\searchhost.exe", "\\searchapp.exe"];
/// The programs that show the calendar, the notifications and the quick settings.
const SHELL_PANELS: &[&str] = &["\\shellexperiencehost.exe", "\\shellhost.exe"];

/// Panels that were moved, with where Windows had put them (left, top).
static MOVED: Mutex<Vec<(isize, i32, i32)>> = Mutex::new(Vec::new());

/// Windows opens Search where its own taskbar would be. With the search box shown on the
/// taskbar the panel reaches down to the edge of the screen, over the bar (and over the
/// button that opened it, which then cannot close it). This lifts an open Search panel so
/// that it sits on top of the bar. `bar` is the bar's place: left, top, right, bottom.
///
/// The calendar is placed the same way. Returns whether one of them is open.
pub fn keep_panels_above(bar: [i32; 4]) -> bool {
    unsafe {
        let front = GetForegroundWindow();
        if front.is_invalid() || !(program_is(front, SEARCH_PROGRAMS) || program_is(front, SHELL_PANELS)) {
            return false;
        }
        let mut place = RECT::default();
        if GetWindowRect(front, &mut place).is_err() {
            return true;
        }
        let over_bar = place.bottom > bar[1] && place.top < bar[3] && place.right > bar[0] && place.left < bar[2];
        if over_bar {
            if let Ok(mut moved) = MOVED.lock() {
                if !moved.iter().any(|(window, _, _)| *window == front.0 as isize) {
                    moved.push((front.0 as isize, place.left, place.top));
                }
            }
            let lift = place.bottom - bar[1];
            let _ = SetWindowPos(front, None, place.left, place.top - lift, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        true
    }
}

/// Puts moved panels back where Windows had them; they outlive the dock.
pub fn restore_moved() {
    let Ok(mut moved) = MOVED.lock() else { return };
    for (window, left, top) in moved.drain(..) {
        let window = HWND(window as _);
        unsafe {
            if IsWindow(Some(window)).as_bool() {
                let _ = SetWindowPos(window, None, left, top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
    }
}
