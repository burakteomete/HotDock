//! The line between a window that fills the screen and the dock. Some apps stop a pixel or
//! two short of the work area (Steam's window ends one pixel above it), and the wallpaper
//! shows through there as a bright line over the app colours. A thin window of the strip's
//! colour covers it; clicks go through it.

use super::*;

use windows::Win32::Graphics::Gdi::{BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect, PAINTSTRUCT};
use windows::Win32::UI::WindowsAndMessaging::{SetLayeredWindowAttributes, LWA_ALPHA, SW_HIDE, WM_ERASEBKGND, WM_PAINT};

const CLASS: PCWSTR = w!("HotDockGap");
/// Shown once the strip behind the dock has spread from the middle (220 ms), so the line
/// does not run ahead of it.
const SHOW_TIMER: usize = 1;
const SHOW_AFTER_MS: u32 = 230;

thread_local! {
    static GAP: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    /// Where the line is and its colour, while it is wanted.
    static WANTED: std::cell::Cell<Option<(RECT, (u8, u8, u8))>> = const { std::cell::Cell::new(None) };
}

fn window() -> Option<HWND> {
    let known = GAP.with(|gap| gap.get());
    if known != 0 {
        return Some(HWND(known as _));
    }
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
        let created = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            CLASS,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        let _ = SetLayeredWindowAttributes(created, Default::default(), 255, LWA_ALPHA);
        GAP.with(|gap| gap.set(created.0 as isize));
        Some(created)
    }
}

/// The line wanted now (where, and the strip's colour), or none. `fresh`: the colours just
/// came, so the line waits for the strip to spread.
pub(super) fn set(wanted: Option<(RECT, (u8, u8, u8))>, fresh: bool) {
    let before = WANTED.with(|kept| kept.replace(wanted));
    match wanted {
        None => {
            if before.is_some() {
                if let Some(gap) = window() {
                    unsafe {
                        let _ = KillTimer(Some(gap), SHOW_TIMER);
                        let _ = ShowWindow(gap, SW_HIDE);
                    }
                    log::info("The line under a window that stops short of the dock is covered no more.");
                }
            }
        }
        Some((place, _)) => {
            let Some(gap) = window() else { return };
            if before == wanted && !fresh {
                return;
            }
            unsafe {
                if fresh || before.is_none() {
                    let _ = ShowWindow(gap, SW_HIDE);
                    SetTimer(Some(gap), SHOW_TIMER, SHOW_AFTER_MS, None);
                } else {
                    place_and_show(gap);
                }
            }
            if before.map(|(old, _)| old) != Some(place) {
                log::info(&format!("A window stops {} pixel(s) short of the dock; the line is covered.", place.bottom - place.top));
            }
        }
    }
}

unsafe fn place_and_show(gap: HWND) {
    let Some((place, _)) = WANTED.with(|kept| kept.get()) else { return };
    let _ = SetWindowPos(gap, Some(HWND_TOPMOST), place.left, place.top, place.right - place.left, place.bottom - place.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    let _ = InvalidateRect(Some(gap), None, true);
}

unsafe extern "system" fn window_proc(gap: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_TIMER if wparam.0 == SHOW_TIMER => {
            let _ = KillTimer(Some(gap), SHOW_TIMER);
            place_and_show(gap);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let device = BeginPaint(gap, &mut paint);
            if let Some((_, (r, g, b))) = WANTED.with(|kept| kept.get()) {
                let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16));
                FillRect(device, &paint.rcPaint, brush);
                let _ = DeleteObject(brush.into());
            }
            let _ = EndPaint(gap, &paint);
            LRESULT(0)
        }
        _ => DefWindowProcW(gap, message, wparam, lparam),
    }
}
