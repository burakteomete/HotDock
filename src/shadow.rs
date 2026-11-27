//! The shadow under a panel that opens above the bar (the menu, the window previews).
//!
//! It lives in a window of its own, placed right behind the panel and reaching out past
//! its edges. That window lets every click through, so the shadow never gets in the way
//! of what it falls on.

use std::cell::RefCell;

use windows::core::{w, Result, PCWSTR};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::ContainerVisual;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, RegisterClassExW, SetWindowPos, ShowWindow, HTTRANSPARENT,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WM_NCHITTEST, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::gfx::Gfx;
use crate::log;

const CLASS: PCWSTR = w!("HotDockShadow");

/// At 100% scale: how far the shadow reaches past the panel, how much lower than the
/// panel it lies, and how dark it is where it is darkest.
const REACH: f32 = 44.0;
const DROP: f32 = 12.0;
const DARKNESS: f32 = 0.42;

#[derive(Default)]
struct State {
    window: isize,
    gfx: Option<Gfx>,
    _target: Option<DesktopWindowTarget>,
    root: Option<ContainerVisual>,
    /// The panel the shadow is under right now.
    under: isize,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => DefWindowProcW(window, message, wparam, lparam),
    }
}

/// Creates the (hidden) shadow window. `gfx` is what the dock draws with.
pub fn create(gfx: &Gfx) -> bool {
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return false };
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT,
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
        ) else {
            return false;
        };
        let Ok((target, root)) = gfx.attach(window) else { return false };
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.window = window.0 as isize;
            state.gfx = Some(gfx.clone());
            state._target = Some(target);
            state.root = Some(root);
        });
        true
    }
}

fn draw(state: &State, width: f32, height: f32, radius: f32, scale: f32) -> Result<f32> {
    let (Some(gfx), Some(root)) = (&state.gfx, &state.root) else { return Ok(0.0) };
    let margin = (REACH * scale).round();
    let children = root.Children()?;
    children.RemoveAll()?;
    children.InsertAtTop(&gfx.shadow(width, height, radius, margin, (DROP * scale).round(), DARKNESS)?)?;
    Ok(margin)
}

/// Puts the shadow under `panel`, which is at `place` on the screen and has corners of
/// `radius` pixels. The shadow ends at the height `floor` (the bar's top edge): it falls
/// on what is behind the panel, not on the bar below it.
pub fn show(panel: HWND, place: RECT, radius: f32, scale: f32, floor: i32) {
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return };
        if state.window == 0 {
            return;
        }
        let (width, height) = ((place.right - place.left) as f32, (place.bottom - place.top) as f32);
        let margin = match draw(&state, width, height, radius, scale) {
            Ok(margin) => margin as i32,
            Err(error) => {
                log::error(&format!("The shadow could not be drawn: {error}"));
                return;
            }
        };
        state.under = panel.0 as isize;
        unsafe {
            // Right behind the panel.
            let _ = SetWindowPos(
                HWND(state.window as _),
                Some(panel),
                place.left - margin,
                place.top - margin,
                place.right - place.left + 2 * margin,
                ((place.bottom + margin).min(floor) - (place.top - margin)).max(1),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    });
}

/// Takes the shadow away, if it is `panel`'s.
pub fn hide(panel: HWND) {
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return };
        if state.window == 0 || state.under != panel.0 as isize {
            return;
        }
        state.under = 0;
        unsafe {
            let _ = ShowWindow(HWND(state.window as _), SW_HIDE);
        }
        if let Some(root) = &state.root {
            let _ = root.Children().and_then(|children| children.RemoveAll());
        }
    });
}
