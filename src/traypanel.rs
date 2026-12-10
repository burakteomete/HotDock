//! The panel that opens above the bar's arrow tile with the notification area's icons, in
//! a grid on glass like the menu. A click on an icon reaches its app as a click on the
//! Windows taskbar's would; resting on one shows its tip.

use std::cell::RefCell;

use windows::core::{w, Result, PCWSTR};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{ContainerVisual, ShapeVisual};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, PtInRect, ScreenToClient, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, GetForegroundWindow, KillTimer, RegisterClassExW, SetForegroundWindow,
    SetTimer, SetWindowPos, ShowWindow, CS_DBLCLKS, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SW_HIDE, WA_INACTIVE, WM_ACTIVATE, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::gfx::{self, v3, Gfx};
use crate::tray::{Press, Shown};
use crate::{log, words};

const CLASS: PCWSTR = w!("HotDockTrayPanel");
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIP_TIMER: usize = 1;
const TIP_DELAY_MS: u32 = 400;
/// While an icon's own menu may be open: how often the panel looks whether it is gone.
const MENU_TIMER: usize = 2;
const MENU_CHECK_MS: u32 = 100;

/// Sizes at 100% scale. Cells as far apart as in the Windows taskbar's own panel (50
/// pixels at 125%), five to a row as there.
const EDGE: f32 = 8.0;
const CELL: f32 = 40.0;
const ICON: f32 = 16.0;
const CORNER: f32 = 16.0;
const CELL_CORNER: f32 = 10.0;
const COLUMNS: usize = 5;

/// Shows a tip (its text, the middle of what it is about and the top edge it sits above,
/// on the screen) or, with `None`, takes it down. The dock's own tip label does this.
pub type ShowTip = fn(Option<(&str, i32, i32)>);

/// Told when the panel opens (`true`) or closes (`false`), however it closes.
pub type Opened = fn(bool);

/// An icon once it is on the panel.
struct Placed {
    rect: RECT,
    serial: u64,
    tip: String,
}

#[derive(Default)]
struct State {
    popup: isize,
    gfx: Option<Gfx>,
    _target: Option<DesktopWindowTarget>,
    root: Option<ContainerVisual>,
    plate: Option<ShapeVisual>,
    cells: Vec<Placed>,
    hot: Option<usize>,
    tracking: bool,
    shown: bool,
    /// Where the panel is on the screen, and what it was placed against.
    place: RECT,
    anchor_x: i32,
    dock_top: i32,
    dpi: u32,
    show_tip: Option<ShowTip>,
    opened: Option<Opened>,
    /// An icon was right-clicked: its app's menu may be up (the process behind it). The
    /// panel stays open while it is, as the Windows taskbar's does.
    menu: Option<u32>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// How large icons are drawn on the panel, in pixels.
pub fn icon_size(dpi: u32) -> u32 {
    (ICON * dpi as f32 / 96.0).round() as u32
}

/// Creates the (hidden) panel window. `gfx` is what the dock draws with.
pub fn create(gfx: &Gfx, show_tip: ShowTip, opened: Opened) -> bool {
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return false };
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            // Some apps answer only a double click on their icon.
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
        let Ok(popup) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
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
        gfx::allow_glass(popup);
        let Ok((target, root)) = gfx.attach(popup) else { return false };
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.popup = popup.0 as isize;
            state.gfx = Some(gfx.clone());
            state._target = Some(target);
            state.root = Some(root);
            state.show_tip = Some(show_tip);
            state.opened = Some(opened);
        });
        true
    }
}

pub fn is_shown() -> bool {
    STATE.with(|state| state.try_borrow().map(|state| state.shown).unwrap_or(true))
}

/// Each icon's number and place on the screen, while the panel is up (for the test program).
pub fn cells() -> Vec<(u64, [i32; 4])> {
    STATE.with(|state| {
        let Ok(state) = state.try_borrow() else { return Vec::new() };
        if !state.shown {
            return Vec::new();
        }
        let (left, top) = (state.place.left, state.place.top);
        state
            .cells
            .iter()
            .map(|cell| (cell.serial, [left + cell.rect.left, top + cell.rect.top, left + cell.rect.right, top + cell.rect.bottom]))
            .collect()
    })
}

/// Draws the icons into the panel. Returns its width and height.
fn build(state: &mut State, icons: Vec<Shown>, scale: f32) -> Result<(i32, i32)> {
    let (Some(gfx), Some(root)) = (state.gfx.clone(), state.root.clone()) else { return Ok((0, 0)) };
    let _ = root.Children().and_then(|children| children.RemoveAll());
    state.cells.clear();
    state.plate = None;
    let px = move |units: f32| (units * scale).round();
    let (edge, cell) = (px(EDGE), px(CELL));

    if icons.is_empty() {
        let text = gfx.text(words::no_icons(), gfx::UI_FONT, px(13.0), 400, gfx::QUIET_TEXT)?;
        let (width, height) = ((text.width + 2.0 * px(18.0)).ceil(), 2.0 * edge + cell);
        gfx.panel(&root, width, height, px(CORNER))?;
        let label = gfx.label(&text)?;
        label.SetOffset(v3(((width - text.width) / 2.0).round(), ((height - text.height) / 2.0).round()))?;
        root.Children()?.InsertAtTop(&label)?;
        return Ok((width as i32, height as i32));
    }

    let columns = icons.len().min(COLUMNS);
    let rows = icons.len().div_ceil(columns);
    let (width, height) = (2.0 * edge + columns as f32 * cell, 2.0 * edge + rows as f32 * cell);
    gfx.panel(&root, width, height, px(CORNER))?;
    let children = root.Children()?;
    let plate = gfx.rounded_rect(cell, cell, px(CELL_CORNER), gfx::PLATE)?;
    plate.SetOpacity(0.0)?;
    children.InsertAtTop(&plate)?;
    state.plate = Some(plate);

    let size = (ICON * scale).round();
    for (index, icon) in icons.into_iter().enumerate() {
        let (left, top) = (edge + (index % columns) as f32 * cell, edge + (index / columns) as f32 * cell);
        if let Some(pixels) = &icon.pixels {
            let picture = gfx.picture(pixels, size as u32)?;
            let margin = ((cell - size) / 2.0).round();
            picture.SetOffset(v3(left + margin, top + margin))?;
            children.InsertAtTop(&picture)?;
        }
        state.cells.push(Placed {
            rect: RECT { left: left as i32, top: top as i32, right: (left + cell) as i32, bottom: (top + cell) as i32 },
            serial: icon.serial,
            tip: icon.tip,
        });
    }
    Ok((width as i32, height as i32))
}

/// Draws the panel and puts it above the bar, centred on `anchor_x`. Says whether it is up.
fn lay_out(state: &mut State, icons: Vec<Shown>) -> bool {
    let scale = state.dpi as f32 / 96.0;
    let (width, height) = match build(state, icons, scale) {
        Ok((width, height)) if width > 0 => (width, height),
        Ok(_) => return false,
        Err(error) => {
            log::error(&format!("The notification area's panel could not be drawn: {error}"));
            return false;
        }
    };
    let px = move |units: f32| (units * scale).round() as i32;
    let mut screen = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: state.anchor_x, y: state.dock_top }, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut screen);
    }
    let left = (state.anchor_x - width / 2)
        .min(screen.rcMonitor.right - width - px(8.0))
        .max(screen.rcMonitor.left + px(8.0));
    let top = (state.dock_top - height - px(8.0)).max(screen.rcMonitor.top + px(8.0));
    state.place = RECT { left, top, right: left + width, bottom: top + height };
    let popup = HWND(state.popup as _);
    unsafe {
        let _ = SetWindowPos(popup, Some(HWND_TOPMOST), left, top, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    crate::shadow::show(popup, state.place, px(CORNER) as f32, scale, state.dock_top);
    state.shown = true;
    true
}

/// Opens the panel with these icons, its bottom edge just above `dock_top`.
pub fn show(icons: Vec<Shown>, anchor_x: i32, dock_top: i32, dpi: u32) {
    let popup = STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return None };
        if state.popup == 0 {
            return None;
        }
        let was_shown = state.shown;
        state.hot = None;
        state.tracking = false;
        state.anchor_x = anchor_x;
        state.dock_top = dock_top;
        state.dpi = dpi;
        lay_out(&mut state, icons).then(|| (HWND(state.popup as _), (!was_shown).then_some(state.opened).flatten()))
    });
    if let Some((popup, opened)) = popup {
        if let Some(opened) = opened {
            opened(true);
        }
        // In front, so that Esc reaches it and a click elsewhere closes it.
        unsafe {
            let _ = SetForegroundWindow(popup);
        }
        crate::outside::watch_if_behind(popup);
    }
}

/// The icons changed while the panel is up: draws them again in place.
pub fn refresh(icons: Vec<Shown>) {
    let mut closed = None;
    let tip_down = STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return None };
        if !state.shown {
            return None;
        }
        let before = state.hot.and_then(|index| state.cells.get(index)).map(|cell| cell.serial);
        state.hot = None;
        if !lay_out(&mut state, icons) {
            release(&mut state);
            closed = state.opened;
            return state.show_tip;
        }
        // The plate stays under the pointer.
        let mut pointer = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pointer);
            let _ = ScreenToClient(HWND(state.popup as _), &mut pointer);
        }
        let hot = cell_at(&state, pointer);
        point_at(&mut state, hot);
        let after = hot.and_then(|index| state.cells.get(index)).map(|cell| cell.serial);
        (before != after).then_some(state.show_tip).flatten()
    });
    if let Some(show_tip) = tip_down {
        show_tip(None);
    }
    if let Some(closed) = closed {
        closed(false);
    }
}

pub fn hide() {
    let told = STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return None };
        let was_shown = state.shown;
        release(&mut state);
        was_shown.then_some((state.show_tip, state.opened))
    });
    if let Some((show_tip, opened)) = told {
        if let Some(show_tip) = show_tip {
            show_tip(None);
        }
        if let Some(opened) = opened {
            opened(false);
        }
    }
}

fn release(state: &mut State) {
    state.cells.clear();
    state.plate = None;
    state.hot = None;
    state.tracking = false;
    state.shown = false;
    state.menu = None;
    if let Some(root) = &state.root {
        let _ = root.Children().and_then(|children| children.RemoveAll());
    }
    if state.popup != 0 {
        let popup = HWND(state.popup as _);
        crate::outside::stop(popup);
        crate::shadow::hide(popup);
        unsafe {
            let _ = KillTimer(Some(popup), TIP_TIMER);
            let _ = KillTimer(Some(popup), MENU_TIMER);
            let _ = ShowWindow(popup, SW_HIDE);
        }
    }
}

fn point_at(state: &mut State, hot: Option<usize>) {
    state.hot = hot;
    let Some(plate) = &state.plate else { return };
    match hot.and_then(|index| state.cells.get(index)) {
        Some(cell) => {
            let _ = plate.SetOffset(v3(cell.rect.left as f32, cell.rect.top as f32));
            let _ = plate.SetOpacity(1.0);
        }
        None => {
            let _ = plate.SetOpacity(0.0);
        }
    }
}

fn cell_at(state: &State, point: POINT) -> Option<usize> {
    state.cells.iter().position(|cell| unsafe { PtInRect(&cell.rect, point) }.as_bool())
}

fn pointer(lparam: LPARAM) -> POINT {
    POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 }
}

/// The icon under a point of the panel, and that point on the screen.
fn icon_at(point: POINT) -> Option<(u64, POINT)> {
    STATE.with(|state| {
        let state = state.try_borrow().ok()?;
        let cell = state.cells.get(cell_at(&state, point)?)?;
        Some((cell.serial, POINT { x: state.place.left + point.x, y: state.place.top + point.y }))
    })
}

/// Whether an icon's menu still has the front: a menu window is up, or the front window is
/// the app's own hidden one (apps bring one forward for their menu), or a borderless popup
/// of the app (a menu of its own making). A real window of the app, or any other program's,
/// means the menu is done with.
fn menu_up(front: HWND, owner: u32) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetClassNameW, GetWindowLongW, GetWindowThreadProcessId, IsWindowVisible, GWL_STYLE, WS_CAPTION};
    unsafe {
        if FindWindowW(w!("#32768"), None).is_ok_and(|menu| IsWindowVisible(menu).as_bool()) {
            return true;
        }
        if front.0.is_null() {
            return true;
        }
        let mut name = [0u16; 16];
        let length = GetClassNameW(front, &mut name).max(0) as usize;
        if String::from_utf16_lossy(&name[..length]) == "#32768" {
            return true;
        }
        let mut process = 0u32;
        GetWindowThreadProcessId(front, Some(&mut process));
        if process != owner {
            return false;
        }
        let style = GetWindowLongW(front, GWL_STYLE) as u32;
        !IsWindowVisible(front).as_bool() || (style & WS_POPUP.0 != 0 && style & WS_CAPTION.0 != WS_CAPTION.0)
    }
}

unsafe extern "system" fn window_proc(popup: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        // Not in front (see `crate::outside`): a click elsewhere closes it all the same.
        WM_TIMER if wparam.0 == crate::outside::TIMER => {
            if crate::outside::clicked_outside(popup) {
                hide();
            }
            LRESULT(0)
        }
        // Another window came to the front: a click elsewhere closes the panel; an icon's
        // own menu does not (it is watched until it goes).
        WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => {
            if STATE.with(|state| state.try_borrow().is_ok_and(|state| state.menu.is_some())) {
                SetTimer(Some(popup), MENU_TIMER, MENU_CHECK_MS, None);
            } else {
                hide();
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            // In front again: no menu to wait for.
            STATE.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut() {
                    state.menu = None;
                }
            });
            let _ = KillTimer(Some(popup), MENU_TIMER);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == MENU_TIMER => {
            let owner = STATE.with(|state| state.try_borrow().ok().and_then(|state| state.menu));
            let front = GetForegroundWindow();
            if front == popup {
                let _ = KillTimer(Some(popup), MENU_TIMER);
            } else if owner.is_none() || !menu_up(front, owner.unwrap_or(0)) {
                hide();
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            hide();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let point = pointer(lparam);
            let moved = STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else { return None };
                if !state.tracking {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: popup,
                        dwHoverTime: 0,
                    };
                    state.tracking = TrackMouseEvent(&mut track).is_ok();
                }
                let hot = cell_at(&state, point);
                if hot == state.hot {
                    return None;
                }
                point_at(&mut state, hot);
                Some((hot.and_then(|index| state.cells.get(index)).map(|cell| cell.serial), state.show_tip, state.place))
            });
            if let Some((serial, show_tip, place)) = moved {
                if let Some(show_tip) = show_tip {
                    show_tip(None);
                }
                let _ = KillTimer(Some(popup), TIP_TIMER);
                if let Some(serial) = serial {
                    SetTimer(Some(popup), TIP_TIMER, TIP_DELAY_MS, None);
                    crate::tray::hover(serial, POINT { x: place.left + point.x, y: place.top + point.y });
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIP_TIMER => {
            let _ = KillTimer(Some(popup), TIP_TIMER);
            let tip = STATE.with(|state| {
                let state = state.try_borrow().ok()?;
                let cell = state.cells.get(state.hot?)?;
                let show_tip = state.show_tip?;
                let centre = state.place.left + (cell.rect.left + cell.rect.right) / 2;
                (!cell.tip.trim().is_empty()).then(|| (cell.tip.clone(), centre, state.place.top, show_tip))
            });
            if let Some((text, centre, top, show_tip)) = tip {
                show_tip(Some((&text, centre, top)));
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let show_tip = STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else { return None };
                state.tracking = false;
                point_at(&mut state, None);
                state.show_tip
            });
            let _ = KillTimer(Some(popup), TIP_TIMER);
            if let Some(show_tip) = show_tip {
                show_tip(None);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONUP => {
            if let Some((serial, at)) = icon_at(pointer(lparam)) {
                let press = match message {
                    WM_LBUTTONUP => Press::Left,
                    WM_LBUTTONDBLCLK => Press::Double,
                    _ => Press::Right,
                };
                if press == Press::Right {
                    STATE.with(|state| {
                        if let Ok(mut state) = state.try_borrow_mut() {
                            state.menu = crate::tray::process_of(serial);
                        }
                    });
                }
                crate::tray::press(serial, press, at);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(popup, message, wparam, lparam),
    }
}
