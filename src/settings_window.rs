//! The settings window: HotDock's own pages (HTML, CSS and script built into the exe) in a
//! WebView2, in a window without a title bar. It only exists while it is open; closing it
//! lets the browser processes go, so the dock alone stays light.
//!
//! The page talks to us with `chrome.webview.postMessage(JSON text)`:
//! `ready`, `drag` (the header was pressed: move the window), `minimize`, `close`, and
//! `open` (one of HotDock's own web addresses, opened in the user's browser).

use std::cell::RefCell;
use std::time::Instant;

use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, IsIconic, LoadCursorW, RegisterClassExW, SendMessageW,
    SetForegroundWindow, SetWindowPos, ShowWindow, HTCAPTION, HTCLIENT, IDC_ARROW, SWP_NOACTIVATE, SWP_NOZORDER, SW_MINIMIZE,
    SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCLBUTTONDOWN,
    WM_SIZE, WNDCLASSEXW, WS_CAPTION, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};

use crate::webview::{self, ICoreWebView2, ICoreWebView2Controller, ICoreWebView2Controller2, ICoreWebView2Environment};
use crate::{log, wide};

/// The window's size in device-independent pixels, as drawn in the design.
const WIDTH: f32 = 1120.0;
const HEIGHT: f32 = 720.0;
/// The panel colour, also shown before the page has drawn (no white flash).
const BACKGROUND: (u8, u8, u8) = (0x1C, 0x1C, 0x20);
/// Our pages' made-up address. `.localhost` never leaves the machine.
const ORIGIN: &str = "https://hotdock.localhost/";

struct Host {
    window: HWND,
    environment: Option<ICoreWebView2Environment>,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    /// The page to show first (`home`, `dock`, …).
    page: String,
    opened: Instant,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

pub fn is_open() -> bool {
    HOST.with(|host| host.borrow().is_some())
}

/// Opens the settings window on `page`, or brings it forward (and to that page) if open.
pub fn open(page: &str) {
    let open_window = HOST.with(|host| host.borrow().as_ref().map(|host| (host.window, host.webview.clone())));
    if let Some((window, webview)) = open_window {
        unsafe {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
        if let Some(webview) = webview {
            webview::post(&webview, &serde_json::json!({ "kind": "page", "page": page }).to_string());
        }
        return;
    }
    if !webview::available() {
        log::warn("Settings: the WebView2 runtime is not installed.");
        return;
    }
    let Some(window) = create_window() else { return };
    HOST.with(|host| {
        *host.borrow_mut() = Some(Host { window, environment: None, controller: None, webview: None, page: page.to_string(), opened: Instant::now() })
    });
    log::info(&format!("Settings window opened on page {page}."));
    let folder = crate::paths::data_dir().join("WebView");
    let started = webview::create_environment(&folder, move |result| match result {
        Ok(environment) => environment_ready(window, environment),
        Err(e) => {
            log::warn(&format!("Settings: WebView2 did not start: {e}"));
            close();
        }
    });
    if let Err(e) = started {
        log::warn(&format!("Settings: WebView2 could not be started: {e}"));
        close();
    }
}

/// Closes the window and lets WebView2 go.
pub fn close() {
    let Some(host) = HOST.with(|host| host.borrow_mut().take()) else { return };
    if let Some(controller) = &host.controller {
        unsafe {
            let _ = controller.Close();
        }
    }
    let Host { window, environment, controller, webview, .. } = host;
    drop(webview);
    drop(controller);
    drop(environment);
    unsafe {
        let _ = DestroyWindow(window);
    }
    log::info("Settings window closed.");
}

fn environment_ready(window: HWND, environment: ICoreWebView2Environment) {
    // Closed meanwhile (or another window since): nothing to do.
    let ours = HOST.with(|host| host.borrow().as_ref().is_some_and(|host| host.window == window));
    if !ours {
        return;
    }
    HOST.with(|host| {
        if let Some(host) = host.borrow_mut().as_mut() {
            host.environment = Some(environment.clone());
        }
    });
    let made = webview::create_controller(&environment, window, move |result| match result {
        Ok(controller) => controller_ready(window, controller),
        Err(e) => {
            log::warn(&format!("Settings: the page view could not be made: {e}"));
            close();
        }
    });
    if let Err(e) = made {
        log::warn(&format!("Settings: the page view could not be asked for: {e}"));
        close();
    }
}

fn controller_ready(window: HWND, controller: ICoreWebView2Controller) {
    let found = HOST.with(|host| host.borrow().as_ref().filter(|host| host.window == window).map(|host| (host.environment.clone(), host.page.clone())));
    let Some((Some(environment), page)) = found else {
        unsafe {
            let _ = controller.Close();
        }
        return;
    };
    if let Err(e) = set_up(window, &environment, &controller, &page) {
        log::warn(&format!("Settings: the page could not be set up: {e}"));
        close();
    }
}

fn set_up(window: HWND, environment: &ICoreWebView2Environment, controller: &ICoreWebView2Controller, page: &str) -> windows::core::Result<()> {
    unsafe {
        if let Ok(second) = controller.cast::<ICoreWebView2Controller2>() {
            let (r, g, b) = BACKGROUND;
            let _ = second.SetDefaultBackgroundColor(webview::Colour { a: 255, r, g, b });
        }
        let mut client = RECT::default();
        let _ = GetClientRect(window, &mut client);
        controller.SetBounds(client).ok()?;
        controller.SetIsVisible(true.into()).ok()?;
    }
    let view = webview::webview_of(controller)?;
    let settings = webview::settings_of(&view)?;
    unsafe {
        let _ = settings.SetAreDefaultContextMenusEnabled(false.into());
        let _ = settings.SetIsStatusBarEnabled(false.into());
        let _ = settings.SetIsZoomControlEnabled(false.into());
        let _ = settings.SetAreDefaultScriptDialogsEnabled(false.into());
        let _ = settings.SetAreDevToolsEnabled(cfg!(debug_assertions).into());
    }
    webview::serve(environment, &view, ORIGIN, |uri| crate::settings_pages::find(&uri[ORIGIN.len().min(uri.len())..]))?;
    webview::on_message(&view, move |text| arrived(window, &text))?;
    let address = wide(&format!("{ORIGIN}index.html#{page}"));
    unsafe {
        view.Navigate(PCWSTR(address.as_ptr())).ok()?;
    }
    HOST.with(|host| {
        if let Some(host) = host.borrow_mut().as_mut() {
            host.controller = Some(controller.clone());
            host.webview = Some(view);
        }
    });
    Ok(())
}

/// A message from the page.
fn arrived(window: HWND, text: &str) {
    let Ok(message) = serde_json::from_str::<serde_json::Value>(text) else { return };
    match message["kind"].as_str().unwrap_or("") {
        "ready" => {
            let opened = HOST.with(|host| host.borrow().as_ref().map(|host| host.opened.elapsed().as_millis()));
            if let Some(ms) = opened {
                log::info(&format!("Settings page ready after {ms} ms."));
            }
        }
        "drag" => unsafe {
            let _ = ReleaseCapture();
            SendMessageW(window, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
        },
        "minimize" => unsafe {
            let _ = ShowWindow(window, SW_MINIMIZE);
        },
        "close" => close(),
        "open" => {
            // Only HotDock's own pages on GitHub; the page cannot send the user elsewhere.
            let url = message["url"].as_str().unwrap_or("");
            if url.starts_with("https://github.com/burakteomete/HotDock") {
                let target = wide(url);
                unsafe {
                    ShellExecuteW(None, w!("open"), PCWSTR(target.as_ptr()), None, None, SW_SHOWNORMAL);
                }
            }
        }
        _ => {}
    }
}

fn create_window() -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let (r, g, b) = BACKGROUND;
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: CreateSolidBrush(COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)),
            lpszClassName: w!("HotDockSettings"),
            ..Default::default()
        };
        // Registering twice fails harmlessly.
        RegisterClassExW(&class);

        // Centred on the main screen's work area, at that screen's scale.
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let scale = dpi_x as f32 / 96.0;
        let work = info.rcWork;
        let (width, height) = ((WIDTH * scale).round() as i32, (HEIGHT * scale).round() as i32);
        let width = width.min(work.right - work.left);
        let height = height.min(work.bottom - work.top);
        let x = work.left + (work.right - work.left - width) / 2;
        let y = work.top + (work.bottom - work.top - height) / 2;

        let title = wide(crate::words::settings_title());
        let window = CreateWindowExW(
            WS_EX_APPWINDOW,
            w!("HotDockSettings"),
            PCWSTR(title.as_ptr()),
            // A normal window to Windows (rounded corners, shadow, snapping, Alt+Tab) whose
            // frame we draw over entirely (see WM_NCCALCSIZE).
            WS_POPUP | WS_THICKFRAME | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const i32 as _, 4);
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
        // No coloured outline: the page draws its own edge.
        let no_border: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(window, DWMWA_BORDER_COLOR, &no_border as *const u32 as _, 4);
        let margins = MARGINS { cxLeftWidth: 1, cxRightWidth: 1, cyTopHeight: 1, cyBottomHeight: 1 };
        let _ = DwmExtendFrameIntoClientArea(window, &margins);
        // Make Windows ask WM_NCCALCSIZE again now that the frame is ours.
        let _ = SetWindowPos(window, None, 0, 0, 0, 0, windows::Win32::UI::WindowsAndMessaging::SWP_FRAMECHANGED | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        Some(window)
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        // The whole window is ours to draw: no title bar, no frame.
        WM_NCCALCSIZE if wparam.0 != 0 => LRESULT(0),
        // Not resizable; moving goes through the page's header ("drag").
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_SIZE => {
            let controller = HOST.with(|host| host.borrow().as_ref().filter(|host| host.window == window).and_then(|host| host.controller.clone()));
            if let Some(controller) = controller {
                let mut client = RECT::default();
                unsafe {
                    let _ = GetClientRect(window, &mut client);
                    let _ = controller.SetBounds(client);
                }
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            // Windows suggests the same window at the new screen's scale.
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            unsafe {
                let _ = SetWindowPos(window, None, suggested.left, suggested.top, suggested.right - suggested.left, suggested.bottom - suggested.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            close();
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
