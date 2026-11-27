//! The right-click menu: a list above the dock with an icon in front of each entry, close to
//! what the Windows taskbar shows. It takes the keyboard while it is up (arrows, Enter, Esc)
//! and goes away on a click anywhere else.
//!
//! Painted with GDI like the window previews; both get restyled together later.

use std::cell::RefCell;
use std::ffi::c_void;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::{
    AlphaBlend, BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection,
    CreateFontW, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect,
    GetMonitorInfoW, GetStockObject, InvalidateRect, MonitorFromPoint, PtInRect, RoundRect,
    SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, BLENDFUNCTION, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DIB_RGB_COLORS,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HBITMAP, HDC,
    HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST, NULL_PEN, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
};
use windows::Win32::UI::Shell::SHDefExtractIconW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DrawIconEx, GetClientRect, PostMessageW,
    RegisterClassExW, DI_NORMAL, HICON,
    SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_SHOWWINDOW, SW_HIDE,
    WA_INACTIVE, WM_ACTIVATE, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::icons;

const CLASS: PCWSTR = w!("HotDockMenu");
const WM_MOUSELEAVE: u32 = 0x02A3;

const BACKGROUND: COLORREF = COLORREF(0x002C_2C2C);
const HOT: COLORREF = COLORREF(0x003D_3D3D);
const LINE: COLORREF = COLORREF(0x0045_4545);
const TEXT: COLORREF = COLORREF(0x00FF_FFFF);
const QUIET_TEXT: COLORREF = COLORREF(0x00BE_BEBE);

/// Sizes at 100% scale.
const WIDTH: f32 = 296.0;
const ROW: f32 = 32.0;
const LINE_ROW: f32 = 9.0;
const EDGE: f32 = 4.0;
const ICON: f32 = 16.0;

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
    Line,
}

struct Placed {
    row: Row,
    rect: RECT,
    /// The entry's icon as a bitmap, or 0.
    picture: isize,
    picture_size: i32,
    /// The entry's icon as an icon handle, or 0.
    handle: isize,
}

#[derive(Default)]
struct State {
    popup: isize,
    dock: isize,
    chosen_message: u32,
    rows: Vec<Placed>,
    hot: Option<usize>,
    tracking: bool,
    scale: f32,
    text_font: isize,
    quiet_font: isize,
    sign_font: isize,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Creates the (hidden) menu window. `chosen_message` is posted to `dock` with the chosen
/// entry's id.
pub fn create(dock: HWND, chosen_message: u32) -> bool {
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
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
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
            state.chosen_message = chosen_message;
        });
        true
    }
}

pub fn is_shown() -> bool {
    STATE.with(|state| state.try_borrow().map(|state| !state.rows.is_empty()).unwrap_or(true))
}

fn font(height: f32, face: PCWSTR) -> isize {
    unsafe {
        CreateFontW(
            -(height.round() as i32),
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
            face,
        )
        .0 as isize
    }
}

/// Top-down premultiplied BGRA pixels as a bitmap GDI can blend.
fn bitmap(pixels: &[u8], size: i32) -> isize {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(handle) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) else { return 0 };
        if bits.is_null() || pixels.len() != (size * size * 4) as usize {
            let _ = DeleteObject(handle.into());
            return 0;
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
        handle.0 as isize
    }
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
        let px = move |units: f32| (units * scale).round() as i32;
        state.scale = scale;
        state.text_font = font(14.0 * scale, w!("Segoe UI"));
        state.quiet_font = font(12.0 * scale, w!("Segoe UI"));
        state.sign_font = font(15.0 * scale, w!("Segoe Fluent Icons"));

        let width = px(WIDTH);
        let mut top = px(EDGE);
        for row in rows {
            let height = if matches!(row, Row::Line) { px(LINE_ROW) } else { px(ROW) };
            let (mut picture, mut handle, picture_size) = (0, 0, px(ICON));
            match &row {
                Row::Entry { icon: Icon::Of(path), .. } => {
                    if let Some(pixels) = icons::load(path, picture_size as u32) {
                        picture = bitmap(&pixels, picture_size);
                    }
                }
                Row::Entry { icon: Icon::At(path, number), .. } => {
                    let file = crate::wide(path);
                    let mut small = HICON::default();
                    // The size asked for is two numbers in one: the large icon's and the small one's.
                    let sizes = ((picture_size as u32) << 16) | picture_size as u32;
                    let _ = unsafe { SHDefExtractIconW(PCWSTR(file.as_ptr()), *number, 0, None, Some(&mut small), sizes) };
                    handle = small.0 as isize;
                    // Not a file with icons inside: the icon Windows shows for the file itself.
                    if handle == 0 {
                        if let Some(pixels) = icons::load(path, picture_size as u32) {
                            picture = bitmap(&pixels, picture_size);
                        }
                    }
                }
                _ => {}
            }
            state.rows.push(Placed { row, rect: RECT { left: 0, top, right: width, bottom: top + height }, picture, picture_size, handle });
            top += height;
        }
        let height = top + px(EDGE);

        let mut screen = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let monitor = MonitorFromPoint(POINT { x: anchor_x, y: dock_top }, MONITOR_DEFAULTTONEAREST);
            let _ = GetMonitorInfoW(monitor, &mut screen);
        }
        let left = (anchor_x - width / 2)
            .min(screen.rcMonitor.right - width - px(8.0))
            .max(screen.rcMonitor.left + px(8.0));
        let popup = HWND(state.popup as _);
        unsafe {
            let top = (dock_top - height - px(8.0)).max(screen.rcMonitor.top + px(8.0));
            let _ = SetWindowPos(popup, Some(HWND_TOPMOST), left, top, width, height, SWP_SHOWWINDOW);
            let _ = InvalidateRect(Some(popup), None, false);
        }
        Some(popup)
    });
    // In front, so that the keyboard reaches it and a click elsewhere is noticed.
    if let Some(popup) = popup {
        unsafe {
            let _ = SetForegroundWindow(popup);
        }
    }
}

pub fn hide() {
    STATE.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut() {
            release(&mut state);
        }
    });
}

fn release(state: &mut State) {
    unsafe {
        for placed in state.rows.drain(..) {
            if placed.picture != 0 {
                let _ = DeleteObject(HBITMAP(placed.picture as _).into());
            }
            if placed.handle != 0 {
                let _ = DestroyIcon(HICON(placed.handle as _));
            }
        }
        for font in [&mut state.text_font, &mut state.quiet_font, &mut state.sign_font] {
            if *font != 0 {
                let _ = DeleteObject(HFONT(*font as _).into());
                *font = 0;
            }
        }
        if state.popup != 0 {
            let _ = ShowWindow(HWND(state.popup as _), SW_HIDE);
        }
    }
    state.hot = None;
    state.tracking = false;
}

fn is_entry(placed: &Placed) -> bool {
    matches!(placed.row, Row::Entry { .. })
}

/// The next entry from `from` going up or down, wrapping around.
fn step(state: &State, from: Option<usize>, down: bool) -> Option<usize> {
    let count = state.rows.len();
    let mut index = match (from, down) {
        (Some(index), _) => index,
        (None, true) => count - 1,
        (None, false) => 0,
    };
    for _ in 0..count {
        index = if down { (index + 1) % count } else { (index + count - 1) % count };
        if is_entry(&state.rows[index]) {
            return Some(index);
        }
    }
    None
}

fn draw(context: HDC, client: &RECT, state: &State) {
    unsafe {
        let px = |units: f32| (units * state.scale).round() as i32;
        let background = CreateSolidBrush(BACKGROUND);
        FillRect(context, client, background);
        let _ = DeleteObject(background.into());
        SetBkMode(context, TRANSPARENT);
        let old_pen = SelectObject(context, GetStockObject(NULL_PEN));
        let old_font = SelectObject(context, HFONT(state.text_font as _).into());
        for (index, placed) in state.rows.iter().enumerate() {
            let rect = placed.rect;
            match &placed.row {
                Row::Line => {
                    let middle = (rect.top + rect.bottom) / 2;
                    let brush = CreateSolidBrush(LINE);
                    FillRect(context, &RECT { left: rect.left, top: middle, right: rect.right, bottom: middle + px(1.0).max(1) }, brush);
                    let _ = DeleteObject(brush.into());
                }
                Row::Heading(text) => {
                    SelectObject(context, HFONT(state.quiet_font as _).into());
                    SetTextColor(context, QUIET_TEXT);
                    let mut area = RECT { left: rect.left + px(16.0), top: rect.top, right: rect.right - px(12.0), bottom: rect.bottom };
                    let mut text: Vec<u16> = text.encode_utf16().collect();
                    DrawTextW(context, &mut text, &mut area, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                }
                Row::Entry { text, icon, .. } => {
                    if state.hot == Some(index) {
                        let brush = CreateSolidBrush(HOT);
                        let old = SelectObject(context, brush.into());
                        let _ = RoundRect(context, rect.left + px(EDGE), rect.top + px(1.0), rect.right - px(EDGE) + 1, rect.bottom - px(1.0) + 1, px(8.0), px(8.0));
                        SelectObject(context, old);
                        let _ = DeleteObject(brush.into());
                    }
                    SetTextColor(context, TEXT);
                    let size = px(ICON);
                    let (icon_left, icon_top) = (rect.left + px(16.0), rect.top + (rect.bottom - rect.top - size) / 2);
                    match icon {
                        Icon::Sign(sign) => {
                            SelectObject(context, HFONT(state.sign_font as _).into());
                            let mut area = RECT { left: icon_left - px(2.0), top: rect.top, right: icon_left + size + px(2.0), bottom: rect.bottom };
                            let mut sign: Vec<u16> = sign.to_string().encode_utf16().collect();
                            DrawTextW(context, &mut sign, &mut area, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                        }
                        Icon::Of(_) | Icon::At(..) if placed.picture != 0 => {
                            let memory = CreateCompatibleDC(Some(context));
                            let old = SelectObject(memory, HBITMAP(placed.picture as _).into());
                            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                            let _ = AlphaBlend(context, icon_left, icon_top, size, size, memory, 0, 0, placed.picture_size, placed.picture_size, blend);
                            SelectObject(memory, old);
                            let _ = DeleteDC(memory);
                        }
                        Icon::At(..) if placed.handle != 0 => {
                            let _ = DrawIconEx(context, icon_left, icon_top, HICON(placed.handle as _), size, size, 0, None, DI_NORMAL);
                        }
                        _ => {}
                    }
                    SelectObject(context, HFONT(state.text_font as _).into());
                    let mut area = RECT { left: rect.left + px(44.0), top: rect.top, right: rect.right - px(12.0), bottom: rect.bottom };
                    let mut text: Vec<u16> = text.encode_utf16().collect();
                    DrawTextW(context, &mut text, &mut area, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                }
            }
        }
        SelectObject(context, old_font);
        SelectObject(context, old_pen);
    }
}

/// Draws into a bitmap first, so that a moving highlight does not flicker.
fn paint(popup: HWND, state: Option<&State>) {
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let context = BeginPaint(popup, &mut paint);
        if let Some(state) = state {
            let mut client = RECT::default();
            let _ = GetClientRect(popup, &mut client);
            let memory = CreateCompatibleDC(Some(context));
            let surface = CreateCompatibleBitmap(context, client.right.max(1), client.bottom.max(1));
            let old = SelectObject(memory, surface.into());
            draw(memory, &client, state);
            let _ = BitBlt(context, 0, 0, client.right, client.bottom, Some(memory), 0, 0, SRCCOPY);
            SelectObject(memory, old);
            let _ = DeleteObject(surface.into());
            let _ = DeleteDC(memory);
        }
        let _ = EndPaint(popup, &paint);
    }
}

/// Closes the menu and tells the dock which entry was taken.
fn choose(index: usize) {
    let chosen = STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return None };
        let id = match state.rows.get(index).map(|placed| &placed.row) {
            Some(Row::Entry { id, .. }) => *id,
            _ => return None,
        };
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

unsafe extern "system" fn window_proc(popup: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            STATE.with(|state| match state.try_borrow() {
                Ok(state) => paint(popup, Some(&state)),
                Err(_) => paint(popup, None),
            });
            LRESULT(0)
        }
        // Another window came to the front: a click elsewhere, Alt+Tab, anything.
        WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => {
            hide();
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
                    if state.rows.is_empty() {
                        return;
                    }
                    let next = step(&state, state.hot, key == VK_DOWN.0);
                    state.hot = next;
                    let _ = InvalidateRect(Some(popup), None, false);
                });
            }
            LRESULT(0)
        }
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
                let hot = state.rows.iter().position(|placed| is_entry(placed) && PtInRect(&placed.rect, point).as_bool());
                if hot != state.hot {
                    state.hot = hot;
                    let _ = InvalidateRect(Some(popup), None, false);
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else { return };
                state.tracking = false;
                state.hot = None;
                let _ = InvalidateRect(Some(popup), None, false);
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let point = POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 };
            let index = STATE.with(|state| {
                let state = state.try_borrow().ok()?;
                state.rows.iter().position(|placed| is_entry(placed) && PtInRect(&placed.rect, point).as_bool())
            });
            if let Some(index) = index {
                choose(index);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(popup, message, wparam, lparam),
    }
}
