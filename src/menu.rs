//! The right-click menu: a glass panel above the bar, with an icon in front of each entry.
//! What it lists and in which order follows the Windows taskbar; how it looks follows the
//! bar. It takes the keyboard while it is up (arrows, Enter, Esc) and goes away on a click
//! anywhere else.

use std::cell::RefCell;

use windows::core::{w, Result, PCWSTR};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{ContainerVisual, ShapeVisual};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, PtInRect, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, PostMessageW, RegisterClassExW, SetForegroundWindow,
    SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_SHOWWINDOW, SW_HIDE, WA_INACTIVE, WM_ACTIVATE,
    WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::gfx::{self, color, v3, Gfx};
use crate::{icons, log};

const CLASS: PCWSTR = w!("HotDockMenu");
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Sizes at 100% scale.
const WIDTH: f32 = 280.0;
const ROW: f32 = 32.0;
const HEADING_ROW: f32 = 26.0;
const LINE_ROW: f32 = 9.0;
const EDGE: f32 = 6.0;
const INSET: f32 = 10.0;
const ICON: f32 = 16.0;
const CORNER: f32 = 16.0;
const ROW_CORNER: f32 = 10.0;

/// The picture in front of an entry.
pub enum Icon {
    None,
    /// A sign from the Windows icon font.
    Sign(char),
    /// The icon Windows shows for this file (or shell name).
    Of(String),
    /// One of the icons inside a file, by its number.
    At(String, i32),
}

pub enum Row {
    /// A quiet heading over a group of entries.
    Heading(String),
    Entry { id: usize, text: String, icon: Icon },
    /// An entry among others to choose from; the chosen one carries a check mark.
    Choice { id: usize, text: String, icon: Icon, chosen: bool },
    Line,
}

/// A row once it is on screen: where it is, and the number to report if it is an entry.
struct Placed {
    rect: RECT,
    entry: Option<usize>,
}

#[derive(Default)]
struct State {
    popup: isize,
    dock: isize,
    chosen_message: u32,
    gfx: Option<Gfx>,
    _target: Option<DesktopWindowTarget>,
    root: Option<ContainerVisual>,
    /// The plate under the entry the pointer (or the keyboard) is on.
    plate: Option<ShapeVisual>,
    rows: Vec<Placed>,
    hot: Option<usize>,
    tracking: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Creates the (hidden) menu window. `chosen_message` is posted to `dock` with the chosen
/// entry's id. `gfx` is what the dock draws with.
pub fn create(dock: HWND, chosen_message: u32, gfx: &Gfx) -> bool {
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
            state.dock = dock.0 as isize;
            state.chosen_message = chosen_message;
            state.gfx = Some(gfx.clone());
            state._target = Some(target);
            state.root = Some(root);
        });
        true
    }
}

pub fn is_shown() -> bool {
    STATE.with(|state| state.try_borrow().map(|state| !state.rows.is_empty()).unwrap_or(true))
}

/// Draws the rows into the panel and notes where each is. Returns the panel's height.
fn build(state: &mut State, rows: Vec<Row>, scale: f32) -> Result<i32> {
    let (Some(gfx), Some(root)) = (state.gfx.clone(), state.root.clone()) else { return Ok(0) };
    let px = move |units: f32| (units * scale).round();
    let width = px(WIDTH);
    let height: f32 = px(EDGE) * 2.0
        + rows
            .iter()
            .map(|row| match row {
                Row::Heading(_) => px(HEADING_ROW),
                Row::Entry { .. } | Row::Choice { .. } => px(ROW),
                Row::Line => px(LINE_ROW),
            })
            .sum::<f32>();
    gfx.panel(&root, width, height, px(CORNER))?;
    let children = root.Children()?;

    let plate = gfx.rounded_rect(width - 2.0 * px(EDGE), px(ROW), px(ROW_CORNER), gfx::PLATE)?;
    plate.SetOpacity(0.0)?;
    children.InsertAtTop(&plate)?;
    state.plate = Some(plate);

    let left = px(EDGE) + px(INSET);
    let text_left = left + px(ICON) + px(12.0);
    let mut top = px(EDGE);
    for row in rows {
        // A plain entry is drawn as a choice that is not chosen.
        let row = match row {
            Row::Entry { id, text, icon } => Row::Choice { id, text, icon, chosen: false },
            other => other,
        };
        match row {
            Row::Heading(text) => {
                let text = gfx.text_within(&text, gfx::UI_FONT, px(11.5), 600, gfx::QUIET_TEXT, Some(width - 2.0 * left))?;
                let label = gfx.label(&text)?;
                label.SetOffset(v3(left, top + px(HEADING_ROW) - px(5.0) - text.height))?;
                children.InsertAtTop(&label)?;
                state.rows.push(Placed { rect: RECT::default(), entry: None });
                top += px(HEADING_ROW);
            }
            Row::Line => {
                let line = gfx.rounded_rect(width - 2.0 * left, px(1.0).max(1.0), 0.0, color(0x1A, 0xFF, 0xFF, 0xFF))?;
                line.SetOffset(v3(left, top + (px(LINE_ROW) / 2.0).floor()))?;
                children.InsertAtTop(&line)?;
                state.rows.push(Placed { rect: RECT::default(), entry: None });
                top += px(LINE_ROW);
            }
            Row::Entry { .. } => {}
            Row::Choice { id, text, icon, chosen } => {
                let size = px(ICON);
                let icon_top = top + ((px(ROW) - size) / 2.0).round();
                let pixels = match &icon {
                    Icon::Of(path) => icons::load(path, size as u32),
                    Icon::At(path, number) => icons::at(path, *number, size as u32).or_else(|| icons::load(path, size as u32)),
                    _ => None,
                };
                if let Some(pixels) = pixels {
                    let picture = gfx.picture(&pixels, size as u32)?;
                    picture.SetOffset(v3(left, icon_top))?;
                    children.InsertAtTop(&picture)?;
                } else if let Icon::Sign(sign) = icon {
                    let sign = gfx.text(&sign.to_string(), "Segoe Fluent Icons", px(14.0), 400, gfx::TEXT)?;
                    let label = gfx.label(&sign)?;
                    label.SetOffset(v3(left + ((size - sign.width) / 2.0).round(), top + ((px(ROW) - sign.height) / 2.0).round()))?;
                    children.InsertAtTop(&label)?;
                }
                // The chosen one of a choice: a check mark at the end, kept clear of the words.
                let mark_room = if chosen { px(ICON) + px(8.0) } else { 0.0 };
                if chosen {
                    let sign = gfx.text("\u{E73E}", "Segoe Fluent Icons", px(12.0), 400, gfx::TEXT)?;
                    let label = gfx.label(&sign)?;
                    label.SetOffset(v3((width - left - sign.width).round(), top + ((px(ROW) - sign.height) / 2.0).round()))?;
                    children.InsertAtTop(&label)?;
                }
                let text = gfx.text_within(&text, gfx::UI_FONT, px(13.0), 400, gfx::TEXT, Some(width - text_left - left - mark_room))?;
                let label = gfx.label(&text)?;
                label.SetOffset(v3(text_left, top + ((px(ROW) - text.height) / 2.0).round()))?;
                children.InsertAtTop(&label)?;
                state.rows.push(Placed {
                    rect: RECT { left: px(EDGE) as i32, top: top as i32, right: (width - px(EDGE)) as i32, bottom: (top + px(ROW)) as i32 },
                    entry: Some(id),
                });
                top += px(ROW);
            }
        }
    }
    Ok(height as i32)
}

/// Shows the menu with its bottom edge just above `dock_top`, centred on `anchor_x` (screen).
pub fn show(rows: Vec<Row>, anchor_x: i32, dock_top: i32, dpi: u32) {
    let popup = STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return None };
        if state.popup == 0 || rows.is_empty() {
            return None;
        }
        release(&mut state);
        let scale = dpi as f32 / 96.0;
        let height = match build(&mut state, rows, scale) {
            Ok(height) if height > 0 => height,
            Ok(_) => return None,
            Err(error) => {
                log::error(&format!("The menu could not be drawn: {error}"));
                release(&mut state);
                return None;
            }
        };
        let px = move |units: f32| (units * scale).round() as i32;
        let width = px(WIDTH);
        let mut screen = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let monitor = MonitorFromPoint(POINT { x: anchor_x, y: dock_top }, MONITOR_DEFAULTTONEAREST);
            let _ = GetMonitorInfoW(monitor, &mut screen);
        }
        let left = (anchor_x - width / 2)
            .min(screen.rcMonitor.right - width - px(8.0))
            .max(screen.rcMonitor.left + px(8.0));
        let top = (dock_top - height - px(8.0)).max(screen.rcMonitor.top + px(8.0));
        let popup = HWND(state.popup as _);
        unsafe {
            let _ = SetWindowPos(popup, Some(HWND_TOPMOST), left, top, width, height, SWP_SHOWWINDOW);
        }
        crate::shadow::show(popup, RECT { left, top, right: left + width, bottom: top + height }, px(CORNER) as f32, scale, dock_top);
        Some(popup)
    });
    // In front, so that the keyboard reaches it and a click elsewhere is noticed.
    if let Some(popup) = popup {
        unsafe {
            let _ = SetForegroundWindow(popup);
        }
        crate::outside::watch_if_behind(popup);
    }
}

pub fn hide() {
    STATE.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut() {
            release(&mut state);
        }
    });
}

/// Posted to the dock (as the chosen entry) when the menu closes, however it closes.
pub const CLOSED: usize = usize::MAX;

fn release(state: &mut State) {
    let was_shown = !state.rows.is_empty();
    state.rows.clear();
    state.plate = None;
    state.hot = None;
    state.tracking = false;
    if let Some(root) = &state.root {
        let _ = root.Children().and_then(|children| children.RemoveAll());
    }
    if state.popup != 0 {
        crate::outside::stop(HWND(state.popup as _));
        crate::shadow::hide(HWND(state.popup as _));
        unsafe {
            let _ = ShowWindow(HWND(state.popup as _), SW_HIDE);
        }
    }
    if was_shown && state.dock != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(state.dock as _)), state.chosen_message, WPARAM(CLOSED), LPARAM(0));
        }
    }
}

/// Moves the plate to the entry that is now the hot one.
fn point_at(state: &mut State, hot: Option<usize>) {
    if hot == state.hot {
        return;
    }
    state.hot = hot;
    let Some(plate) = &state.plate else { return };
    match hot.and_then(|index| state.rows.get(index)) {
        Some(placed) => {
            let _ = plate.SetOffset(v3(placed.rect.left as f32, placed.rect.top as f32));
            let _ = plate.SetOpacity(1.0);
        }
        None => {
            let _ = plate.SetOpacity(0.0);
        }
    }
}

/// The next entry from `from` going up or down, wrapping around.
fn step(state: &State, from: Option<usize>, down: bool) -> Option<usize> {
    let count = state.rows.len();
    if count == 0 {
        return None;
    }
    let mut index = match (from, down) {
        (Some(index), _) => index,
        (None, true) => count - 1,
        (None, false) => 0,
    };
    for _ in 0..count {
        index = if down { (index + 1) % count } else { (index + count - 1) % count };
        if state.rows[index].entry.is_some() {
            return Some(index);
        }
    }
    None
}

fn entry_at(state: &State, point: POINT) -> Option<usize> {
    state.rows.iter().position(|placed| placed.entry.is_some() && unsafe { PtInRect(&placed.rect, point) }.as_bool())
}

/// Closes the menu and tells the dock which entry was taken.
fn choose(index: usize) {
    let chosen = STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return None };
        let id = state.rows.get(index).and_then(|placed| placed.entry)?;
        let told = (state.dock, state.chosen_message, id);
        release(&mut state);
        Some(told)
    });
    if let Some((dock, message, id)) = chosen {
        unsafe {
            let _ = PostMessageW(Some(HWND(dock as _)), message, WPARAM(id), LPARAM(0));
        }
    }
}

fn pointer(lparam: LPARAM) -> POINT {
    POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 }
}

unsafe extern "system" fn window_proc(popup: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    crate::log::button("menu", message, lparam);
    match message {
        // Another window came to the front: a click elsewhere, Alt+Tab, anything.
        WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => {
            hide();
            LRESULT(0)
        }
        // Not in front (see `crate::outside`): a click elsewhere closes it all the same.
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER if wparam.0 == crate::outside::TIMER => {
            if crate::outside::clicked_outside(popup) {
                hide();
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u16;
            if key == VK_ESCAPE.0 {
                hide();
            } else if key == VK_RETURN.0 {
                let hot = STATE.with(|state| state.try_borrow().ok().and_then(|state| state.hot));
                if let Some(index) = hot {
                    choose(index);
                }
            } else if key == VK_DOWN.0 || key == VK_UP.0 {
                STATE.with(|state| {
                    let Ok(mut state) = state.try_borrow_mut() else { return };
                    let next = step(&state, state.hot, key == VK_DOWN.0);
                    point_at(&mut state, next);
                });
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else { return };
                if !state.tracking {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: popup,
                        dwHoverTime: 0,
                    };
                    state.tracking = TrackMouseEvent(&mut track).is_ok();
                }
                let hot = entry_at(&state, pointer(lparam));
                point_at(&mut state, hot);
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else { return };
                state.tracking = false;
                point_at(&mut state, None);
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let index = STATE.with(|state| state.try_borrow().ok().and_then(|state| entry_at(&state, pointer(lparam))));
            if let Some(index) = index {
                choose(index);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(popup, message, wparam, lparam),
    }
}
