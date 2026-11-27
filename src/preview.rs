//! Window previews: resting the pointer on a running app shows its windows above the bar,
//! each with its title and a live picture. A click on one brings that window to the front;
//! the X in its corner closes it.
//!
//! The panel is glass like the bar and built from the same kind of visuals. The pictures
//! are DWM thumbnails, which Windows draws into the panel itself and keeps live.

use std::cell::RefCell;

use windows::core::{w, BOOL, Result, PCWSTR};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{ContainerVisual, ShapeVisual, SpriteVisual};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, PtInRect, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetClassLongPtrW, GetCursorPos, GetWindowPlacement,
    GetWindowRect, GetWindowTextW, IsIconic, IsWindow, IsWindowVisible, PostMessageW,
    RegisterClassExW, SendMessageTimeoutW, SetForegroundWindow, SetWindowPos, ShowWindow,
    GCLP_HICONSM, HICON, HWND_TOPMOST, ICON_SMALL2, MA_NOACTIVATE, SC_CLOSE, SMTO_ABORTIFHUNG,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE, WINDOWPLACEMENT, WM_GETICON, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_SYSCOMMAND, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::gfx::{self, color, v3, Gfx};
use crate::{icons, log};

const CLASS: PCWSTR = w!("HotDockPreview");
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Sizes at 100% scale.
const EDGE: f32 = 8.0;
const GAP: f32 = 4.0;
/// The room a window's picture gets at most. Wide windows fill its width, tall ones its
/// height, and a card is only as wide as its picture, down to `NARROWEST`.
const WIDEST: f32 = 192.0;
const TALLEST: f32 = 108.0;
const NARROWEST: f32 = 112.0;
const INSET: f32 = 8.0;
const HEADER: f32 = 24.0;
const ICON: f32 = 16.0;
const CORNER: f32 = 20.0;
const CARD_CORNER: f32 = 14.0;
const CLOSE: f32 = 24.0;

/// One window in the panel.
struct Item {
    window: isize,
    /// The DWM thumbnail's handle, or 0.
    thumbnail: isize,
    card: RECT,
    close: RECT,
    /// The plate under the card and the X in its corner, shown while the pointer is on it.
    plate: Option<ShapeVisual>,
    cross: Option<SpriteVisual>,
}

#[derive(Default)]
struct State {
    popup: isize,
    /// The dock's window, and the message it wants when the pointer leaves the panel.
    dock: isize,
    left_message: u32,
    gfx: Option<Gfx>,
    _target: Option<DesktopWindowTarget>,
    root: Option<ContainerVisual>,
    /// The plate under the X while the pointer is on it.
    close_plate: Option<ShapeVisual>,
    items: Vec<Item>,
    hot: Option<usize>,
    hot_close: bool,
    tracking: bool,
    scale: f32,
    /// Where the panel points at: the middle of the app's cell, and the bar's top edge.
    anchor: (i32, i32),
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Creates the (hidden) panel. `left_message` is posted to `dock` when the pointer leaves
/// it. `gfx` is what the dock draws with.
pub fn create(dock: HWND, left_message: u32, gfx: &Gfx) -> bool {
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
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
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
            state.left_message = left_message;
            state.gfx = Some(gfx.clone());
            state._target = Some(target);
            state.root = Some(root);
        });
        true
    }
}

pub fn is_shown() -> bool {
    STATE.with(|state| state.try_borrow().map(|state| !state.items.is_empty()).unwrap_or(false))
}

/// Whether the pointer is over the panel right now.
pub fn pointer_inside() -> bool {
    STATE.with(|state| {
        let Ok(state) = state.try_borrow() else { return false };
        if state.items.is_empty() {
            return false;
        }
        let (mut pointer, mut rect) = (POINT::default(), RECT::default());
        unsafe {
            let _ = GetCursorPos(&mut pointer);
            let _ = GetWindowRect(HWND(state.popup as _), &mut rect);
            PtInRect(&rect, pointer).as_bool()
        }
    })
}

/// Shows the panel for these windows, pointing at `anchor_x` (screen) above `dock_top`.
pub fn show(windows: &[isize], anchor_x: i32, dock_top: i32, dpi: u32) {
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return };
        if state.popup == 0 {
            return;
        }
        if state.items.iter().map(|item| item.window).eq(windows.iter().copied()) {
            return;
        }
        release(&mut state);
        let popup = HWND(state.popup as _);
        state.scale = dpi as f32 / 96.0;
        state.anchor = (anchor_x, dock_top);
        for &window in windows {
            let handle = HWND(window as _);
            unsafe {
                if !IsWindow(Some(handle)).as_bool() || !IsWindowVisible(handle).as_bool() {
                    continue;
                }
                state.items.push(Item {
                    window,
                    thumbnail: DwmRegisterThumbnail(popup, handle).unwrap_or(0),
                    card: RECT::default(),
                    close: RECT::default(),
                    plate: None,
                    cross: None,
                });
            }
        }
        if state.items.is_empty() {
            release(&mut state);
            return;
        }
        if let Err(error) = lay_out(&mut state) {
            log::error(&format!("The window previews could not be drawn: {error}"));
            release(&mut state);
        }
    });
}

pub fn hide() {
    STATE.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut() {
            release(&mut state);
        }
    });
}

/// Lets go of the thumbnails and hides the panel.
fn release(state: &mut State) {
    unsafe {
        for item in state.items.drain(..) {
            if item.thumbnail != 0 {
                let _ = DwmUnregisterThumbnail(item.thumbnail);
            }
        }
        if state.popup != 0 {
            crate::shadow::hide(HWND(state.popup as _));
            let _ = ShowWindow(HWND(state.popup as _), SW_HIDE);
        }
    }
    if let Some(root) = &state.root {
        let _ = root.Children().and_then(|children| children.RemoveAll());
    }
    state.close_plate = None;
    state.hot = None;
    state.hot_close = false;
    state.tracking = false;
}

/// The window's own small icon, as its title bar shows it.
unsafe fn small_icon(window: HWND) -> HICON {
    let mut icon = 0usize;
    SendMessageTimeoutW(window, WM_GETICON, WPARAM(ICON_SMALL2 as usize), LPARAM(0), SMTO_ABORTIFHUNG, 40, Some(&mut icon));
    if icon == 0 {
        icon = GetClassLongPtrW(window, GCLP_HICONSM);
    }
    HICON(icon as _)
}

/// The size a window's picture is laid out for: its own, or for a minimized window (which
/// reports its little title bar) the size it has when it is open.
unsafe fn pictured_size(window: HWND, thumbnail: isize) -> (i32, i32) {
    let size = DwmQueryThumbnailSourceSize(thumbnail).unwrap_or_default();
    let (mut width, mut height) = (size.cx.max(1), size.cy.max(1));
    if IsIconic(window).as_bool() {
        let mut placement = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        if GetWindowPlacement(window, &mut placement).is_ok() {
            let normal = placement.rcNormalPosition;
            if normal.right > normal.left && normal.bottom > normal.top {
                (width, height) = (normal.right - normal.left, normal.bottom - normal.top);
            }
        }
    }
    (width, height)
}

/// Sizes the panel, draws each card and places its picture, and shows the panel.
fn lay_out(state: &mut State) -> Result<()> {
    let (Some(gfx), Some(root)) = (state.gfx.clone(), state.root.clone()) else { return Ok(()) };
    let scale = state.scale;
    let px = move |units: f32| (units * scale).round();
    let count = state.items.len() as f32;

    // The screen the bar is on decides how wide the panel may get.
    let mut screen = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: state.anchor.0, y: state.anchor.1 }, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut screen);
    }
    let room = (screen.rcMonitor.right - screen.rcMonitor.left) as f32 - 2.0 * px(EDGE) - px(16.0);

    // Each window's picture keeps the window's shape and is never drawn larger than the
    // window is: as on the Windows taskbar, a narrow window gets a narrow card. If the cards
    // do not fit side by side, all of them shrink together.
    let sources: Vec<(f32, f32)> = state
        .items
        .iter()
        .map(|item| {
            let (width, height) = unsafe { pictured_size(HWND(item.window as _), item.thumbnail) };
            (width as f32, height as f32)
        })
        .collect();
    let sized = |shrink: f32| -> Vec<(f32, f32, f32)> {
        sources
            .iter()
            .map(|(width, height)| {
                let fit = (px(WIDEST) * shrink / width).min(px(TALLEST) * shrink / height).min(1.0);
                let (drawn_width, drawn_height) = ((width * fit).floor().max(1.0), (height * fit).floor().max(1.0));
                (drawn_width, drawn_height, drawn_width.max((px(NARROWEST) * shrink).floor()))
            })
            .collect()
    };
    let total = |pictures: &[(f32, f32, f32)]| {
        pictures.iter().map(|(_, _, area)| area + 2.0 * px(INSET)).sum::<f32>() + (count - 1.0) * px(GAP)
    };
    let mut pictures = sized(1.0);
    if total(pictures.as_slice()) > room {
        pictures = sized((room / total(pictures.as_slice())).clamp(0.3, 1.0));
    }
    let picture_height = pictures.iter().map(|(_, drawn_height, _)| *drawn_height).fold(1.0, f32::max);
    let header_top = px(6.0);
    let picture_top = header_top + px(HEADER) + px(6.0);
    let card_height = picture_top + picture_height + px(INSET);
    let width = 2.0 * px(EDGE) + total(pictures.as_slice());
    let height = 2.0 * px(EDGE) + card_height;

    gfx.panel(&root, width, height, px(CORNER))?;
    let children = root.Children()?;
    // The plates lie under everything else on the cards.
    for (item, (_, _, area)) in state.items.iter_mut().zip(&pictures) {
        let plate = gfx.rounded_rect(area + 2.0 * px(INSET), card_height, px(CARD_CORNER), gfx::PLATE)?;
        plate.SetOpacity(0.0)?;
        children.InsertAtTop(&plate)?;
        item.plate = Some(plate);
    }
    let close_plate = gfx.rounded_rect(px(CLOSE), px(CLOSE), px(8.0), color(0x29, 0xFF, 0xFF, 0xFF))?;
    close_plate.SetOpacity(0.0)?;
    children.InsertAtTop(&close_plate)?;
    state.close_plate = Some(close_plate);

    let dump = std::env::var_os("HOTDOCK_DUMP").is_some();
    let mut left = px(EDGE);
    for (item, (drawn_width, drawn_height, area)) in state.items.iter_mut().zip(&pictures) {
        let handle = HWND(item.window as _);
        let card_width = area + 2.0 * px(INSET);
        let top = px(EDGE);
        if let Some(plate) = &item.plate {
            plate.SetOffset(v3(left, top))?;
        }
        item.card = RECT { left: left as i32, top: top as i32, right: (left + card_width) as i32, bottom: (top + card_height) as i32 };
        let close_left = left + card_width - px(INSET) - px(CLOSE) + px(2.0);
        item.close = RECT {
            left: close_left as i32,
            top: (top + header_top) as i32,
            right: (close_left + px(CLOSE)) as i32,
            bottom: (top + header_top + px(CLOSE)) as i32,
        };

        // Its icon and title, as the window's own title bar has them.
        let mut text_left = left + px(INSET);
        let icon_size = px(ICON);
        if let Some(pixels) = icons::of_handle(unsafe { small_icon(handle) }, icon_size as u32) {
            let picture = gfx.picture(&pixels, icon_size as u32)?;
            picture.SetOffset(v3(text_left, top + header_top + ((px(HEADER) - icon_size) / 2.0).round()))?;
            children.InsertAtTop(&picture)?;
            text_left += icon_size + px(8.0);
        }
        let mut title = [0u16; 256];
        let length = unsafe { GetWindowTextW(handle, &mut title) } as usize;
        let title = String::from_utf16_lossy(&title[..length]);
        if !title.is_empty() {
            let room = close_left - px(4.0) - text_left;
            let text = gfx.text_within(&title, gfx::UI_FONT, px(12.5), 500, gfx::TEXT, Some(room))?;
            let label = gfx.label(&text)?;
            label.SetOffset(v3(text_left, top + header_top + ((px(HEADER) - text.height) / 2.0).round()))?;
            children.InsertAtTop(&label)?;
        }
        let cross = gfx.text("\u{E8BB}", "Segoe Fluent Icons", px(10.0), 400, gfx::TEXT)?;
        let cross_visual = gfx.label(&cross)?;
        cross_visual.SetOffset(v3(
            close_left + ((px(CLOSE) - cross.width) / 2.0).round(),
            top + header_top + ((px(CLOSE) - cross.height) / 2.0).round(),
        ))?;
        cross_visual.SetOpacity(0.0)?;
        children.InsertAtTop(&cross_visual)?;
        item.cross = Some(cross_visual);

        // The window's picture, in the middle of its area.
        let picture_left = left + px(INSET) + ((area - drawn_width) / 2.0).floor();
        let fitted_top = top + picture_top + ((picture_height - drawn_height) / 2.0).floor();
        let picture = RECT {
            left: picture_left as i32,
            top: fitted_top as i32,
            right: (picture_left + drawn_width) as i32,
            bottom: (fitted_top + drawn_height) as i32,
        };
        if dump {
            log::info(&format!(
                "Preview of {:#x}: thumbnail {}, drawn at {}x{} on a card {card_width} wide.",
                item.window,
                if item.thumbnail != 0 { "registered" } else { "refused" },
                picture.right - picture.left,
                picture.bottom - picture.top
            ));
        }
        if item.thumbnail != 0 {
            let properties = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE,
                rcDestination: picture,
                fVisible: BOOL(1),
                ..Default::default()
            };
            unsafe {
                let _ = DwmUpdateThumbnailProperties(item.thumbnail, &properties);
            }
        }
        left += card_width + px(GAP);
    }

    let (width, height) = (width as i32, height as i32);
    let margin = px(8.0) as i32;
    let left = (state.anchor.0 - width / 2)
        .min(screen.rcMonitor.right - width - margin)
        .max(screen.rcMonitor.left + margin);
    let top = state.anchor.1 - height - margin;
    let popup = HWND(state.popup as _);
    unsafe {
        let _ = SetWindowPos(popup, Some(HWND_TOPMOST), left, top, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    crate::shadow::show(popup, RECT { left, top, right: left + width, bottom: top + height }, px(CORNER), scale, state.anchor.1);
    Ok(())
}

/// Shows the plate (and the X, and the plate under the X) for where the pointer is now.
fn point_at(state: &mut State, hot: Option<usize>, hot_close: bool) {
    if hot == state.hot && hot_close == state.hot_close {
        return;
    }
    let shown = |item: Option<&Item>, opacity: f32| {
        let Some(item) = item else { return };
        if let Some(plate) = &item.plate {
            let _ = plate.SetOpacity(opacity);
        }
        if let Some(cross) = &item.cross {
            let _ = cross.SetOpacity(opacity);
        }
    };
    if hot != state.hot {
        shown(state.hot.and_then(|index| state.items.get(index)), 0.0);
        shown(hot.and_then(|index| state.items.get(index)), 1.0);
    }
    state.hot = hot;
    state.hot_close = hot_close;
    if let Some(close_plate) = &state.close_plate {
        match hot.and_then(|index| state.items.get(index)).filter(|_| hot_close) {
            Some(item) => {
                let _ = close_plate.SetOffset(v3(item.close.left as f32, item.close.top as f32));
                let _ = close_plate.SetOpacity(1.0);
            }
            None => {
                let _ = close_plate.SetOpacity(0.0);
            }
        }
    }
}

/// What a click on the panel should do, decided while the state is borrowed and done after.
enum Click {
    Nothing,
    Activate(isize),
    Close(isize),
}

unsafe extern "system" fn window_proc(popup: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let point = POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 };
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
                let hot = state.items.iter().position(|item| PtInRect(&item.card, point).as_bool());
                let hot_close = hot.is_some_and(|index| PtInRect(&state.items[index].close, point).as_bool());
                point_at(&mut state, hot, hot_close);
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let tell = STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else { return None };
                state.tracking = false;
                point_at(&mut state, None, false);
                Some((state.dock, state.left_message))
            });
            if let Some((dock, message)) = tell {
                let _ = PostMessageW(Some(HWND(dock as _)), message, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let click = STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else { return Click::Nothing };
                let Some(index) = state.hot.filter(|index| *index < state.items.len()) else {
                    return Click::Nothing;
                };
                if !state.hot_close {
                    return Click::Activate(state.items[index].window);
                }
                // Closing one window: it leaves the panel, the others stay.
                let item = state.items.remove(index);
                if item.thumbnail != 0 {
                    let _ = DwmUnregisterThumbnail(item.thumbnail);
                }
                state.hot = None;
                state.hot_close = false;
                if state.items.is_empty() {
                    release(&mut state);
                } else if lay_out(&mut state).is_err() {
                    release(&mut state);
                }
                Click::Close(item.window)
            });
            match click {
                Click::Activate(window) => {
                    hide();
                    let window = HWND(window as _);
                    if IsIconic(window).as_bool() {
                        let _ = ShowWindow(window, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(window);
                }
                Click::Close(window) => {
                    let _ = PostMessageW(Some(HWND(window as _)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
                }
                Click::Nothing => {}
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(popup, message, wparam, lparam),
    }
}
