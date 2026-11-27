//! Window previews: resting the pointer on a running app shows its windows above the dock,
//! each with its title and a live picture, the way the Windows taskbar does. A click on
//! one brings that window to the front; the X in its corner closes it.
//!
//! The pictures are DWM thumbnails, which Windows draws straight into the popup and keeps
//! live. The popup itself is an ordinary window painted with GDI, close to how the Windows
//! one looks; it will be restyled together with the rest later.

use std::cell::RefCell;
use std::ffi::c_void;

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmSetWindowAttribute,
    DwmUnregisterThumbnail, DwmUpdateThumbnailProperties, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetMonitorInfoW, GetStockObject, InvalidateRect, LineTo, MonitorFromPoint, MoveToEx,
    PtInRect, RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST, NULL_PEN, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DrawIconEx, GetClassLongPtrW, GetClientRect, GetCursorPos,
    GetWindowPlacement, GetWindowRect, GetWindowTextW, IsIconic, IsWindow, IsWindowVisible, PostMessageW,
    RegisterClassExW, SendMessageTimeoutW, SetForegroundWindow, SetWindowPos, ShowWindow,
    DI_NORMAL, GCLP_HICONSM, HICON, HWND_TOPMOST, ICON_SMALL2, MA_NOACTIVATE, SC_CLOSE,
    SMTO_ABORTIFHUNG, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE, WM_ERASEBKGND,
    WINDOWPLACEMENT, WM_GETICON, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT, WM_SYSCOMMAND,
    WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const CLASS: PCWSTR = w!("HotDockPreview");
const WM_MOUSELEAVE: u32 = 0x02A3;

const BACKGROUND: COLORREF = COLORREF(0x002B_2B2B);
const HOT_CARD: COLORREF = COLORREF(0x0040_4040);
const HOT_CLOSE: COLORREF = COLORREF(0x001C_2BC4);
const TEXT: COLORREF = COLORREF(0x00FF_FFFF);

/// One window in the popup.
struct Item {
    window: isize,
    /// The DWM thumbnail's handle, or 0.
    thumbnail: isize,
    title: Vec<u16>,
    icon: isize,
    card: RECT,
    picture: RECT,
    close: RECT,
}

#[derive(Default)]
struct State {
    popup: isize,
    /// The dock's window, and the message it wants when the pointer leaves the popup.
    dock: isize,
    left_message: u32,
    items: Vec<Item>,
    hot: Option<usize>,
    hot_close: bool,
    tracking: bool,
    scale: f32,
    font: isize,
    /// Where the popup points at: the middle of the app's cell, and the dock's top edge.
    anchor: (i32, i32),
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Creates the (hidden) popup. `left_message` is posted to `dock` when the pointer leaves it.
pub fn create(dock: HWND, left_message: u32) -> bool {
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
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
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
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(popup, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as *const c_void, 4);
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.popup = popup.0 as isize;
            state.dock = dock.0 as isize;
            state.left_message = left_message;
        });
        true
    }
}

pub fn is_shown() -> bool {
    STATE.with(|state| state.try_borrow().map(|state| !state.items.is_empty()).unwrap_or(false))
}

/// Whether the pointer is over the popup right now.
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

/// Shows the popup for these windows, pointing at `anchor_x` (screen) above `dock_top`.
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
        state.font = unsafe {
            CreateFontW(
                -((12.0 * state.scale).round() as i32),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            )
            .0 as isize
        };
        for &window in windows {
            let handle = HWND(window as _);
            unsafe {
                if !IsWindow(Some(handle)).as_bool() || !IsWindowVisible(handle).as_bool() {
                    continue;
                }
                let mut title = [0u16; 256];
                let length = GetWindowTextW(handle, &mut title) as usize;
                state.items.push(Item {
                    window,
                    thumbnail: DwmRegisterThumbnail(popup, handle).unwrap_or(0),
                    title: title[..length].to_vec(),
                    icon: small_icon(handle),
                    card: RECT::default(),
                    picture: RECT::default(),
                    close: RECT::default(),
                });
            }
        }
        if state.items.is_empty() {
            release(&mut state);
            return;
        }
        lay_out(&mut state);
    });
}

pub fn hide() {
    STATE.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut() {
            release(&mut state);
        }
    });
}

/// Lets go of the thumbnails and hides the popup.
fn release(state: &mut State) {
    unsafe {
        for item in state.items.drain(..) {
            if item.thumbnail != 0 {
                let _ = DwmUnregisterThumbnail(item.thumbnail);
            }
        }
        if state.font != 0 {
            let _ = DeleteObject(HFONT(state.font as _).into());
            state.font = 0;
        }
        if state.popup != 0 {
            let _ = ShowWindow(HWND(state.popup as _), SW_HIDE);
        }
    }
    state.hot = None;
    state.hot_close = false;
    state.tracking = false;
}

/// The window's own small icon, as its title bar shows it.
unsafe fn small_icon(window: HWND) -> isize {
    let mut icon = 0usize;
    SendMessageTimeoutW(window, WM_GETICON, WPARAM(ICON_SMALL2 as usize), LPARAM(0), SMTO_ABORTIFHUNG, 40, Some(&mut icon));
    if icon == 0 {
        icon = GetClassLongPtrW(window, GCLP_HICONSM);
    }
    icon as isize
}

/// Sizes the popup, places each card and its picture, and shows it.
fn lay_out(state: &mut State) {
    let scale = state.scale;
    let px = move |units: f32| (units * scale).round() as i32;
    let (pad, gap, header, inset) = (px(6.0), px(4.0), px(32.0), px(8.0));
    let count = state.items.len() as i32;

    // The screen the dock is on decides how wide the popup may get.
    let mut screen = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: state.anchor.0, y: state.anchor.1 }, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut screen);
    }
    let room = (screen.rcMonitor.right - screen.rcMonitor.left) - 2 * pad - px(16.0);
    let card_width = px(216.0).min((room - (count - 1) * gap) / count).max(px(96.0));
    let picture_width = card_width - 2 * inset;
    let picture_height = picture_width * 9 / 16;
    let card_height = header + picture_height + inset;
    let width = 2 * pad + count * card_width + (count - 1) * gap;
    let height = 2 * pad + card_height;

    for (index, item) in state.items.iter_mut().enumerate() {
        let left = pad + index as i32 * (card_width + gap);
        item.card = RECT { left, top: pad, right: left + card_width, bottom: pad + card_height };
        let close = px(26.0);
        item.close = RECT {
            left: item.card.right - close - px(3.0),
            top: item.card.top + px(3.0),
            right: item.card.right - px(3.0),
            bottom: item.card.top + px(3.0) + close,
        };
        // The window's picture, as large as fits, in the middle of its area.
        let area = RECT {
            left: left + inset,
            top: pad + header,
            right: left + inset + picture_width,
            bottom: pad + header + picture_height,
        };
        // A minimized window reports the size of its little title bar; its picture is laid out
        // for the size the window has when it is open.
        let handle = HWND(item.window as _);
        let minimized = unsafe { IsIconic(handle) }.as_bool();
        let size = unsafe { DwmQueryThumbnailSourceSize(item.thumbnail) }.unwrap_or_default();
        let (mut source_width, mut source_height) = (size.cx.max(1), size.cy.max(1));
        if minimized {
            let mut placement = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if unsafe { GetWindowPlacement(handle, &mut placement) }.is_ok() {
                let normal = placement.rcNormalPosition;
                if normal.right > normal.left && normal.bottom > normal.top {
                    (source_width, source_height) = (normal.right - normal.left, normal.bottom - normal.top);
                }
            }
        }
        if std::env::var_os("HOTDOCK_DUMP").is_some() {
            let mut rect = RECT::default();
            unsafe {
                let _ = GetWindowRect(handle, &mut rect);
            }
            crate::log::info(&format!(
                "Preview of {:#x}: minimized {minimized}, picture source {}x{}, window {}x{}, laid out for {source_width}x{source_height}.",
                item.window, size.cx, size.cy, rect.right - rect.left, rect.bottom - rect.top
            ));
        }
        let fitted_width = picture_width.min(picture_height * source_width / source_height).max(1);
        let fitted_height = (fitted_width * source_height / source_width).min(picture_height).max(1);
        item.picture = RECT {
            left: area.left + (picture_width - fitted_width) / 2,
            top: area.top + (picture_height - fitted_height) / 2,
            right: area.left + (picture_width - fitted_width) / 2 + fitted_width,
            bottom: area.top + (picture_height - fitted_height) / 2 + fitted_height,
        };
        if item.thumbnail != 0 {
            let properties = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE,
                rcDestination: item.picture,
                fVisible: BOOL(1),
                ..Default::default()
            };
            unsafe {
                let _ = DwmUpdateThumbnailProperties(item.thumbnail, &properties);
            }
        }
    }

    let left = (state.anchor.0 - width / 2)
        .min(screen.rcMonitor.right - width - px(8.0))
        .max(screen.rcMonitor.left + px(8.0));
    unsafe {
        let popup = HWND(state.popup as _);
        let _ = SetWindowPos(
            popup,
            Some(HWND_TOPMOST),
            left,
            state.anchor.1 - height - px(8.0),
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(Some(popup), None, true);
    }
}

fn paint(popup: HWND, state: &State) {
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let context = BeginPaint(popup, &mut paint);
        let mut client = RECT::default();
        let _ = GetClientRect(popup, &mut client);
        let background = CreateSolidBrush(BACKGROUND);
        FillRect(context, &client, background);
        let _ = DeleteObject(background.into());

        let px = |units: f32| (units * state.scale).round() as i32;
        SetBkMode(context, TRANSPARENT);
        SetTextColor(context, TEXT);
        let old_font = SelectObject(context, HFONT(state.font as _).into());
        let old_pen = SelectObject(context, GetStockObject(NULL_PEN));
        for (index, item) in state.items.iter().enumerate() {
            let hot = state.hot == Some(index);
            if hot {
                let brush = CreateSolidBrush(HOT_CARD);
                let old = SelectObject(context, brush.into());
                let _ = RoundRect(context, item.card.left, item.card.top, item.card.right + 1, item.card.bottom + 1, px(8.0), px(8.0));
                SelectObject(context, old);
                let _ = DeleteObject(brush.into());
            }
            let icon = px(16.0);
            let top = item.card.top + (px(32.0) - icon) / 2;
            let mut text_left = item.card.left + px(8.0);
            if item.icon != 0 {
                let _ = DrawIconEx(context, text_left, top, HICON(item.icon as _), icon, icon, 0, None, DI_NORMAL);
                text_left += icon + px(8.0);
            }
            let mut title_box = RECT {
                left: text_left,
                top: item.card.top,
                right: item.close.left - px(4.0),
                bottom: item.card.top + px(32.0),
            };
            let mut title = item.title.clone();
            DrawTextW(context, &mut title, &mut title_box, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

            if hot {
                if state.hot_close {
                    let brush = CreateSolidBrush(HOT_CLOSE);
                    let old = SelectObject(context, brush.into());
                    let _ = RoundRect(context, item.close.left, item.close.top, item.close.right + 1, item.close.bottom + 1, px(6.0), px(6.0));
                    SelectObject(context, old);
                    let _ = DeleteObject(brush.into());
                }
                // The X.
                let pen = CreatePen(PS_SOLID, px(1.0).max(1), TEXT);
                let old = SelectObject(context, pen.into());
                let (centre_x, centre_y) = ((item.close.left + item.close.right) / 2, (item.close.top + item.close.bottom) / 2);
                let arm = px(4.5);
                let _ = MoveToEx(context, centre_x - arm, centre_y - arm, None);
                let _ = LineTo(context, centre_x + arm + 1, centre_y + arm + 1);
                let _ = MoveToEx(context, centre_x + arm, centre_y - arm, None);
                let _ = LineTo(context, centre_x - arm - 1, centre_y + arm + 1);
                SelectObject(context, old);
                let _ = DeleteObject(pen.into());
            }
        }
        SelectObject(context, old_pen);
        SelectObject(context, old_font);
        let _ = EndPaint(popup, &paint);
    }
}

/// What a click on the popup should do, decided while the state is borrowed and done after.
enum Click {
    Nothing,
    Activate(isize),
    Close(isize),
}

unsafe extern "system" fn window_proc(popup: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            STATE.with(|state| match state.try_borrow() {
                Ok(state) => paint(popup, &state),
                Err(_) => {
                    let mut paint = PAINTSTRUCT::default();
                    BeginPaint(popup, &mut paint);
                    let _ = EndPaint(popup, &paint);
                }
            });
            LRESULT(0)
        }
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
                if hot != state.hot || hot_close != state.hot_close {
                    state.hot = hot;
                    state.hot_close = hot_close;
                    let _ = InvalidateRect(Some(popup), None, false);
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let tell = STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else { return None };
                state.tracking = false;
                state.hot = None;
                state.hot_close = false;
                let _ = InvalidateRect(Some(popup), None, false);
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
                // Closing one window: it leaves the popup, the others stay.
                let item = state.items.remove(index);
                if item.thumbnail != 0 {
                    let _ = DwmUnregisterThumbnail(item.thumbnail);
                }
                state.hot = None;
                state.hot_close = false;
                if state.items.is_empty() {
                    release(&mut state);
                } else {
                    lay_out(&mut state);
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
