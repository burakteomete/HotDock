//! The settings window: HotDock's own pages (HTML, CSS and script built into the exe) in a
//! WebView2, in a window without a title bar. It only exists while it is open; closing it
//! lets the browser processes go, so the dock alone stays light.
//!
//! The WebView draws into a composition visual of the window ("visual hosting"), not into a
//! child window, so the window can have the design's corners: the visual is clipped to a
//! rounded rectangle and the corners outside it stay see-through. A second window, behind
//! and owning it, carries the shadow and lets every click through. In this mode WebView2
//! gets the mouse from us (we pass every mouse message on) and tells us which cursor to show.
//!
//! The page talks to us with `chrome.webview.postMessage(JSON text)`:
//! `ready`, `drag` (the header was pressed: move the window), `minimize`, `close`, and
//! `open` (one of HotDock's own web addresses, opened in the user's browser).

use std::cell::{Cell, RefCell};
use std::time::Instant;

use windows::core::{w, Interface, IUnknown, PCWSTR};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::ContainerVisual;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, ScreenToClient, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic, LoadCursorW,
    PostMessageW, RegisterClassExW,
    SendMessageW, SetCursor, SetForegroundWindow, SetWindowPos, ShowWindow, HTCAPTION, HTCLIENT, HTTRANSPARENT, IDC_ARROW,
    SIZE_MINIMIZED, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWNA, SW_SHOWNORMAL,
    WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_DPICHANGED, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_NCLBUTTONDOWN,
    WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SIZE, WM_WINDOWPOSCHANGED, WM_XBUTTONDBLCLK, WM_XBUTTONDOWN,
    WM_XBUTTONUP, WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
};

use crate::gfx::{color, Gfx};
use crate::webview::{self, ICoreWebView2, ICoreWebView2CompositionController, ICoreWebView2Controller, ICoreWebView2Controller2, ICoreWebView2Environment};
use crate::{log, wide};

/// The window's size in device-independent pixels, as drawn in the design.
const WIDTH: f32 = 1120.0;
const HEIGHT: f32 = 720.0;
/// The window's corners, as in the design (DIP).
const RADIUS: f32 = 24.0;
/// The shadow (DIP): how far it reaches past the window, how much lower it lies, how dark.
const SHADOW_REACH: f32 = 28.0;
const SHADOW_DROP: f32 = 8.0;
const SHADOW_DARKNESS: f32 = 0.34;
/// Sent when the mouse leaves a window that asked for it (not in our `windows` crate).
const WM_MOUSELEAVE: u32 = 0x02A3;
/// The panel colour, shown until the page has drawn (no white flash).
const BACKGROUND: (u8, u8, u8) = (0x1C, 0x1C, 0x20);
/// Our pages' made-up address. `.localhost` never leaves the machine.
const ORIGIN: &str = "https://hotdock.localhost/";

struct Host {
    window: HWND,
    shadow: HWND,
    /// The composition tree of the window and of the shadow; kept alive while open.
    _targets: (DesktopWindowTarget, DesktopWindowTarget),
    root: ContainerVisual,
    shadow_root: ContainerVisual,
    /// Where the WebView puts its visual.
    web: ContainerVisual,
    environment: Option<ICoreWebView2Environment>,
    composition: Option<ICoreWebView2CompositionController>,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    /// The page to show first (`home`, `dock`, …), and the page shown now.
    page: String,
    shown: String,
    opened: Instant,
}

thread_local! {
    static GFX: RefCell<Option<Gfx>> = const { RefCell::new(None) };
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    /// Whether we asked Windows to tell us when the mouse leaves the window.
    static TRACKING: Cell<bool> = const { Cell::new(false) };
}

/// Hands over what the dock draws with; the window's shadow and corners use it.
pub fn init(gfx: &Gfx) {
    GFX.with(|slot| *slot.borrow_mut() = Some(gfx.clone()));
}

pub fn is_open() -> bool {
    HOST.with(|host| host.borrow().is_some())
}

/// Sends the page what it shows afresh (something it shows changed in the dock), if open.
pub fn refresh() {
    let webview = HOST.with(|host| host.borrow().as_ref().and_then(|host| host.webview.clone()));
    if let Some(webview) = webview {
        let state = serde_json::json!({ "kind": "state", "prefs": crate::dock::prefs(), "facts": facts() });
        webview::post(&webview, &state.to_string());
    }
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
    let Some(gfx) = GFX.with(|slot| slot.borrow().clone()) else {
        log::warn("Settings: drawing is not set up.");
        return;
    };
    if !webview::available() {
        log::warn("Settings: the WebView2 runtime is not installed.");
        return;
    }
    let host = match create_windows(&gfx, page) {
        Ok(host) => host,
        Err(e) => {
            log::warn(&format!("Settings: the window could not be made: {e}"));
            return;
        }
    };
    let window = host.window;
    HOST.with(|slot| *slot.borrow_mut() = Some(host));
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
    let (window, shadow) = (host.window, host.shadow);
    drop(host);
    TRACKING.with(|tracking| tracking.set(false));
    unsafe {
        let _ = DestroyWindow(window);
        let _ = DestroyWindow(shadow);
    }
    log::info("Settings window closed.");
    crate::dock::editing_changed();
}

/// Whether the dock is being edited: the window is open (not minimized) on the Gallery or
/// on the Widgets page, and in front (it, or something else of HotDock's, such as the dock's
/// menu, is the foreground window: with another program in front, the user is elsewhere).
pub fn editing_page() -> bool {
    let in_front = unsafe {
        let mut owner = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut owner));
        owner == std::process::id()
    };
    in_front
        && HOST.with(|host| {
            host.try_borrow().ok().is_some_and(|host| {
                host.as_ref().is_some_and(|host| {
                    matches!(host.shown.as_str(), "widgets-dock" | "widgets-gallery") && unsafe { !IsIconic(host.window).as_bool() }
                })
            })
        })
}

/// A widget was clicked on the dock while it is being edited: the Widgets page shows it.
pub fn select_widget(id: &str) {
    let webview = HOST.with(|host| host.try_borrow().ok().and_then(|host| host.as_ref().and_then(|host| host.webview.clone())));
    if let Some(webview) = webview {
        webview::post(&webview, &serde_json::json!({ "kind": "select", "widget": id }).to_string());
    }
}

/// The user closed the window (its ×, Esc, Alt+F4). With HotDock turned off on the Home
/// page, that ends HotDock: the window was all that was left of it.
fn closed_by_user() {
    close();
    if crate::dock::stepped_aside() {
        log::info("Settings closed while HotDock stood aside: HotDock ends.");
        crate::dock::quit();
    }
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
    let made = webview::create_composition_controller(&environment, window, move |result| match result {
        Ok(composition) => controller_ready(window, composition),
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

fn controller_ready(window: HWND, composition: ICoreWebView2CompositionController) {
    let found = HOST.with(|host| {
        host.borrow().as_ref().filter(|host| host.window == window).map(|host| (host.environment.clone(), host.page.clone(), host.web.clone()))
    });
    let Some((Some(environment), page, web)) = found else {
        if let Ok(controller) = composition.cast::<ICoreWebView2Controller>() {
            unsafe {
                let _ = controller.Close();
            }
        }
        return;
    };
    if let Err(e) = set_up(window, &environment, &composition, &web, &page) {
        log::warn(&format!("Settings: the page could not be set up: {e}"));
        close();
    }
}

fn set_up(window: HWND, environment: &ICoreWebView2Environment, composition: &ICoreWebView2CompositionController, web: &ContainerVisual, page: &str) -> windows::core::Result<()> {
    let controller: ICoreWebView2Controller = composition.cast()?;
    unsafe {
        let target: IUnknown = web.cast()?;
        composition.SetRootVisualTarget(target.as_raw()).ok()?;
        if let Ok(second) = controller.cast::<ICoreWebView2Controller2>() {
            let (r, g, b) = BACKGROUND;
            let _ = second.SetDefaultBackgroundColor(webview::Colour { a: 255, r, g, b });
        }
        let mut client = RECT::default();
        let _ = GetClientRect(window, &mut client);
        controller.SetBounds(client).ok()?;
        controller.SetIsVisible(true.into()).ok()?;
    }
    let view = webview::webview_of(&controller)?;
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
        // Keys go to the page from the start.
        let _ = controller.MoveFocus(0);
    }
    HOST.with(|host| {
        if let Some(host) = host.borrow_mut().as_mut() {
            host.composition = Some(composition.clone());
            host.controller = Some(controller);
            host.webview = Some(view);
        }
    });
    Ok(())
}

const MESSAGE_EXPORT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 20;
const MESSAGE_IMPORT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 21;

/// Asks where to save, or which file to open: a settings file (.json).
fn pick_file(owner: HWND, save: bool) -> Option<std::path::PathBuf> {
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, FOS_FORCEFILESYSTEM, SIGDN_FILESYSPATH};
    unsafe {
        let dialog: IFileDialog = if save {
            CoCreateInstance::<_, IFileSaveDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?.cast().ok()?
        } else {
            CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?.cast().ok()?
        };
        let kinds = [COMDLG_FILTERSPEC { pszName: w!("HotDock ayarları"), pszSpec: w!("*.json") }];
        dialog.SetFileTypes(&kinds).ok()?;
        dialog.SetDefaultExtension(w!("json")).ok()?;
        if save {
            dialog.SetFileName(w!("HotDock-ayarlar.json")).ok()?;
        }
        let options = dialog.GetOptions().ok()?;
        dialog.SetOptions(options | FOS_FORCEFILESYSTEM).ok()?;
        // Cancelled: an error, and nothing to do.
        dialog.Show(Some(owner)).ok()?;
        let name = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(std::path::PathBuf::from)
    }
}

/// Tells the page how a file action went.
fn report(what: &str, ok: bool) {
    let webview = HOST.with(|host| host.borrow().as_ref().and_then(|host| host.webview.clone()));
    if let Some(webview) = webview {
        webview::post(&webview, &serde_json::json!({ "kind": "file", "what": what, "ok": ok }).to_string());
    }
}

/// "Dışa aktar": every setting into one file (not the pins, which are this computer's
/// programs, and never the GitHub key, which is not a setting).
fn export(window: HWND) {
    let Some(path) = pick_file(window, true) else { return };
    let content = serde_json::json!({ "app": "HotDock", "version": env!("CARGO_PKG_VERSION"), "prefs": crate::dock::prefs() });
    let written = std::fs::write(&path, serde_json::to_string_pretty(&content).unwrap_or_default());
    match &written {
        Ok(()) => log::info("Settings exported to a file."),
        Err(e) => log::warn(&format!("settings could not be exported: {e}")),
    }
    report("export", written.is_ok());
}

/// "İçe aktar": the settings from such a file, each applied as if set on its page.
fn import(window: HWND) {
    let Some(path) = pick_file(window, false) else { return };
    let read = std::fs::read_to_string(&path).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')).ok());
    let prefs = read.as_ref().and_then(|value| value.get("prefs").unwrap_or(value).as_object().cloned());
    let Some(prefs) = prefs else {
        log::warn("settings file could not be read.");
        report("import", false);
        return;
    };
    // The Home page's switches are about this computer, not settings to carry over.
    let mut count = 0;
    for (key, value) in prefs.into_iter().filter(|(key, _)| !key.starts_with("home.")) {
        crate::dock::set_pref(&key, value);
        count += 1;
    }
    log::info(&format!("Settings imported from a file ({count})."));
    refresh();
    report("import", true);
}

/// A message from the page.
fn arrived(window: HWND, text: &str) {
    let Ok(message) = serde_json::from_str::<serde_json::Value>(text) else { return };
    match message["kind"].as_str().unwrap_or("") {
        "ready" => {
            let found = HOST.with(|host| host.borrow().as_ref().map(|host| (host.opened.elapsed().as_millis(), host.webview.clone())));
            if let Some((ms, webview)) = found {
                log::info(&format!("Settings page ready after {ms} ms."));
                if let Some(webview) = webview {
                    let state = serde_json::json!({ "kind": "state", "prefs": crate::dock::prefs(), "facts": facts() });
                    webview::post(&webview, &state.to_string());
                }
            }
        }
        "set" => {
            if let Some(key) = message["key"].as_str() {
                // The name only: what was set is in the settings file.
                crate::log::info(&format!("Setting from the page: {key}."));
                crate::dock::set_pref(key, message["value"].clone());
            }
        }
        // The GitHub key the user pasted: kept encrypted, never logged, never in the
        // settings. Or forgotten.
        "github" => {
            if message["forget"].as_bool() == Some(true) {
                crate::github::forget_key();
            } else if let Some(key) = message["key"].as_str() {
                let mut key = key.to_owned();
                if let Err(why) = crate::github::save_key(&mut key) {
                    log::warn(&format!("GitHub key not saved: {why}."));
                }
            }
            refresh();
        }
        // The Preferences page's file and troubleshooting buttons. The file dialogs open
        // from the window's own message loop, not from inside the page's message.
        "export" => unsafe {
            let _ = PostMessageW(Some(window), MESSAGE_EXPORT, WPARAM(0), LPARAM(0));
        },
        "import" => unsafe {
            let _ = PostMessageW(Some(window), MESSAGE_IMPORT, WPARAM(0), LPARAM(0));
        },
        "logs" => {
            let folder = wide(&crate::paths::data_dir().to_string_lossy());
            unsafe {
                ShellExecuteW(None, w!("open"), PCWSTR(folder.as_ptr()), None, None, SW_SHOWNORMAL);
            }
        }
        // The Home page's "Kur" and "Kaldır".
        "install" => crate::dock::install_now(),
        "uninstall" => crate::dock::uninstall_now(message["keep"].as_bool().unwrap_or(true)),
        "reset" => {
            crate::dock::reset_prefs();
            refresh();
        }
        "shown" => {
            let page = message["page"].as_str().unwrap_or("?").to_string();
            log::info(&format!("Settings page shown: {page}."));
            HOST.with(|host| {
                if let Ok(mut host) = host.try_borrow_mut() {
                    if let Some(host) = host.as_mut() {
                        host.shown = page;
                    }
                }
            });
            crate::dock::editing_changed();
        }
        "drag" => unsafe {
            let _ = ReleaseCapture();
            SendMessageW(window, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
        },
        "minimize" => unsafe {
            let _ = ShowWindow(window, SW_MINIMIZE);
        },
        "close" => closed_by_user(),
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

/// What the pages show but do not keep in the settings file: HotDock's version, the
/// screens, the pinned apps, the widgets' states, whether it starts with Windows.
fn facts() -> serde_json::Value {
    let apps: Vec<serde_json::Value> = crate::dock::pinned_apps()
        .into_iter()
        .map(|(name, exe)| {
            let program = std::path::Path::new(&exe).file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
            serde_json::json!({ "name": name, "exe": program })
        })
        .collect();
    let gpu = crate::system::reading().map(|reading| reading.gpu_name).unwrap_or_default();
    let claude = match crate::claude::state() {
        crate::claude::State::Shown(_) => "connected",
        crate::claude::State::Expired | crate::claude::State::SignedOut => "signedOut",
        crate::claude::State::Failed(_) => "failed",
        _ => "waiting",
    };
    let (github, login) = match crate::github::state() {
        crate::github::State::Shown(activity) => ("connected", activity.login),
        crate::github::State::NoKey => ("none", String::new()),
        crate::github::State::Rejected => ("rejected", String::new()),
        crate::github::State::Failed(_) => ("failed", String::new()),
        crate::github::State::Waiting => (if crate::github::has_key() { "waiting" } else { "none" }, String::new()),
    };
    let power = crate::battery::read();
    let battery = serde_json::json!({ "percent": power.percent, "charging": power.charging, "plugged": power.plugged, "saver": power.saver });
    serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"), "screens": screens(), "apps": apps, "gpu": gpu, "claude": claude,
        "github": { "state": github, "login": login, "key": crate::github::has_key() },
        "startup": crate::startup::enabled(),
        "battery": battery,
        "enabled": !crate::dock::stepped_aside(),
        "shortcuts": {
            "desktop": crate::startup::has_shortcut(crate::startup::Place::Desktop),
            "start": crate::startup::has_shortcut(crate::startup::Place::StartMenu)
        },
        "install": {
            "state": match crate::install::state() {
                crate::install::State::None => "none",
                crate::install::State::Here => "here",
                crate::install::State::Elsewhere => "elsewhere",
            },
            "version": crate::install::installed_version(),
            "folder": crate::install::folder().display().to_string()
        }
    })
}

/// "Kur" did not work: the Home page says why.
pub fn install_failed(why: &str) {
    let webview = HOST.with(|host| host.try_borrow().ok().and_then(|host| host.as_ref().and_then(|host| host.webview.clone())));
    if let Some(webview) = webview {
        webview::post(&webview, &serde_json::json!({ "kind": "install", "ok": false, "error": why }).to_string());
    }
}

/// Every screen: place and size in pixels, scale in percent, refresh rate, whether main.
fn screens() -> Vec<serde_json::Value> {
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS, HDC, HMONITOR, MONITORINFOEXW};
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, found: LPARAM) -> windows::core::BOOL {
        let found = unsafe { &mut *(found.0 as *mut Vec<serde_json::Value>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !unsafe { GetMonitorInfoW(monitor, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) }.as_bool() {
            return true.into();
        }
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
        let mut mode = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
        let hz = if unsafe { EnumDisplaySettingsW(PCWSTR(info.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool() { mode.dmDisplayFrequency } else { 0 };
        let r = info.monitorInfo.rcMonitor;
        found.push(serde_json::json!({
            "x": r.left, "y": r.top, "width": r.right - r.left, "height": r.bottom - r.top,
            "scale": (dpi_x * 100 + 48) / 96, "hz": hz, "primary": info.monitorInfo.dwFlags & 1 == 1,
        }));
        true.into()
    }
    let mut found: Vec<serde_json::Value> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut found as *mut Vec<serde_json::Value> as isize));
    }
    found
}

/// The scale of the main screen and its work area.
fn main_screen() -> (f32, RECT) {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        (dpi_x as f32 / 96.0, info.rcWork)
    }
}

fn create_windows(gfx: &Gfx, page: &str) -> windows::core::Result<Host> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let arrow = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        // Registering twice fails harmlessly.
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: arrow,
            // The exe's own icon (resource 1, see build.rs): in Alt+Tab and on the dock.
            hIcon: windows::Win32::UI::WindowsAndMessaging::LoadIconW(Some(instance.into()), PCWSTR(1 as *const u16)).unwrap_or_default(),
            lpszClassName: w!("HotDockSettings"),
            ..Default::default()
        });
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(shadow_proc),
            hInstance: instance.into(),
            lpszClassName: w!("HotDockSettingsShadow"),
            ..Default::default()
        });

        // Centred on the main screen's work area, at that screen's scale.
        let (scale, work) = main_screen();
        let width = ((WIDTH * scale).round() as i32).min(work.right - work.left);
        let height = ((HEIGHT * scale).round() as i32).min(work.bottom - work.top);
        let x = work.left + (work.right - work.left - width) / 2;
        let y = work.top + (work.bottom - work.top - height) / 2;

        // The shadow's window first: it owns the settings window, which keeps the settings
        // window above it whatever happens to the order of windows.
        let shadow = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            w!("HotDockSettingsShadow"),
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
        )?;
        let title = wide(crate::words::settings_title());
        let window = CreateWindowExW(
            WS_EX_APPWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            w!("HotDockSettings"),
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX,
            x,
            y,
            width,
            height,
            Some(shadow),
            None,
            Some(instance.into()),
            None,
        )?;
        // Our own corners; Windows must not round the window on top of them.
        let corner = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);

        let (window_target, root) = gfx.attach(window)?;
        let (shadow_target, shadow_root) = gfx.attach(shadow)?;
        let web = gfx.compositor.CreateContainerVisual()?;
        let host = Host {
            window,
            shadow,
            _targets: (window_target, shadow_target),
            root,
            shadow_root,
            web,
            environment: None,
            composition: None,
            controller: None,
            webview: None,
            page: page.to_string(),
            shown: page.to_string(),
            opened: Instant::now(),
        };
        draw(gfx, &host, width as f32, height as f32, scale)?;
        place_shadow(&host, scale);
        let _ = ShowWindow(shadow, SW_SHOWNA);
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        Ok(host)
    }
}

/// The window's picture: the panel colour, the WebView's visual and a faint edge, all
/// clipped to the rounded rectangle; and the shadow, drawn in its own window.
fn draw(gfx: &Gfx, host: &Host, width: f32, height: f32, scale: f32) -> windows::core::Result<()> {
    let radius = RADIUS * scale;
    let compositor = &gfx.compositor;
    let children = host.root.Children()?;
    children.RemoveAll()?;
    let clip = compositor.CreateGeometricClipWithGeometry(&gfx.rounded_geometry(width, height, radius)?)?;
    host.root.SetClip(&clip)?;
    let (r, g, b) = BACKGROUND;
    children.InsertAtTop(&gfx.rounded_rect(width, height, radius, color(0xFF, r, g, b))?)?;
    host.web.SetSize(crate::gfx::v2(width, height))?;
    children.InsertAtTop(&host.web)?;
    children.InsertAtTop(&warm_edge(gfx, width, height, radius, scale)?)?;

    let margin = (SHADOW_REACH * scale).round();
    let shadow_children = host.shadow_root.Children()?;
    shadow_children.RemoveAll()?;
    shadow_children.InsertAtTop(&gfx.shadow(width, height, radius, margin, (SHADOW_DROP * scale).round(), SHADOW_DARKNESS)?)?;
    Ok(())
}

/// The window's rim, like the dock's liquid glass edge but warm: a light orange line where
/// light falls on it from above, deepening to HotDock's orange down the sides and along the
/// bottom, and a faint white line just inside it on the upper part.
fn warm_edge(gfx: &Gfx, width: f32, height: f32, radius: f32, scale: f32) -> windows::core::Result<windows::UI::Composition::ShapeVisual> {
    use windows::UI::Composition::CompositionMappingMode;
    let compositor = &gfx.compositor;
    let visual = compositor.CreateShapeVisual()?;
    visual.SetSize(crate::gfx::v2(width, height))?;
    let shapes = visual.Shapes()?;
    let line = |inset: f32, thickness: f32, stops: &[(f32, windows::UI::Color)]| -> windows::core::Result<()> {
        let geometry = gfx.rounded_geometry(width - 2.0 * inset, height - 2.0 * inset, (radius - inset).max(0.0))?;
        geometry.SetOffset(crate::gfx::v2(inset, inset))?;
        let shape = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
        let brush = compositor.CreateLinearGradientBrush()?;
        brush.SetMappingMode(CompositionMappingMode::Absolute)?;
        brush.SetStartPoint(crate::gfx::v2(0.0, 0.0))?;
        brush.SetEndPoint(crate::gfx::v2(0.0, height))?;
        let list = brush.ColorStops()?;
        for (place, colour) in stops {
            list.Append(&compositor.CreateColorGradientStopWithOffsetAndColor(*place, *colour)?)?;
        }
        shape.SetStrokeBrush(&brush)?;
        shape.SetStrokeThickness(thickness)?;
        shapes.Append(&shape)?;
        Ok(())
    };
    let thickness = (1.25 * scale).round().max(1.0);
    line(thickness / 2.0, thickness, &[
        (0.0, color(0xA6, 0xFF, 0xC9, 0x96)),
        (0.12, color(0x66, 0xF5, 0xA0, 0x5A)),
        (0.55, color(0x40, 0xF0, 0x8C, 0x40)),
        (1.0, color(0xB3, 0xF2, 0x81, 0x1D)),
    ])?;
    line(thickness + 0.5, 1.0, &[(0.0, color(0x24, 0xFF, 0xFF, 0xFF)), (0.3, color(0x08, 0xFF, 0xFF, 0xFF)), (1.0, color(0x00, 0xFF, 0xFF, 0xFF))])?;
    Ok(visual)
}

/// Puts the shadow's window around the settings window (right behind it).
fn place_shadow(host: &Host, scale: f32) {
    let margin = (SHADOW_REACH * scale).round() as i32;
    let mut rect = RECT::default();
    unsafe {
        let _ = GetWindowRect(host.window, &mut rect);
        let _ = SetWindowPos(
            host.shadow,
            None,
            rect.left - margin,
            rect.top - margin,
            rect.right - rect.left + 2 * margin,
            rect.bottom - rect.top + 2 * margin,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn window_scale(window: HWND) -> f32 {
    unsafe { GetDpiForWindow(window) as f32 / 96.0 }
}

unsafe extern "system" fn shadow_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// Passes a mouse message on to the WebView. `point` is in the window's client area.
fn pass_mouse(window: HWND, kind: u32, wparam: WPARAM, point: POINT) {
    let composition = HOST.with(|host| host.borrow().as_ref().filter(|host| host.window == window).and_then(|host| host.composition.clone()));
    let Some(composition) = composition else { return };
    let keys = (wparam.0 & 0xFFFF) as i32;
    let data = match kind {
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK => ((wparam.0 >> 16) & 0xFFFF) as i16 as i32 as u32,
        _ => 0,
    };
    let kind = if kind == WM_MOUSELEAVE { webview::MOUSE_LEAVE } else { kind as i32 };
    unsafe {
        let _ = composition.SendMouseInput(kind, keys, data, point);
    }
}

fn client_point(lparam: LPARAM) -> POINT {
    POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_MOUSEMOVE => {
            if !TRACKING.with(|tracking| tracking.replace(true)) {
                let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
                unsafe {
                    let _ = TrackMouseEvent(&mut track);
                }
            }
            pass_mouse(window, message, wparam, client_point(lparam));
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK | WM_XBUTTONDBLCLK => {
            // Keep getting the mouse while a button is held, even outside the window.
            unsafe {
                SetCapture(window);
            }
            pass_mouse(window, message, wparam, client_point(lparam));
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => {
            pass_mouse(window, message, wparam, client_point(lparam));
            // MK_LBUTTON | MK_RBUTTON | MK_MBUTTON | MK_XBUTTON1 | MK_XBUTTON2
            if wparam.0 & 0x73 == 0 {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            // The wheel comes with a point on the screen.
            let mut point = client_point(lparam);
            unsafe {
                let _ = ScreenToClient(window, &mut point);
            }
            pass_mouse(window, message, wparam, point);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            TRACKING.with(|tracking| tracking.set(false));
            pass_mouse(window, message, wparam, POINT::default());
            LRESULT(0)
        }
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
            let composition = HOST.with(|host| host.borrow().as_ref().and_then(|host| host.composition.clone()));
            let mut cursor = windows::Win32::UI::WindowsAndMessaging::HCURSOR::default();
            let shown = composition.is_some_and(|composition| unsafe { composition.Cursor(&mut cursor) }.is_ok());
            unsafe {
                SetCursor(Some(if shown { cursor } else { LoadCursorW(None, IDC_ARROW).unwrap_or_default() }));
            }
            LRESULT(1)
        }
        WM_ACTIVATE => {
            // Back to the window: keys go to the page again.
            if (wparam.0 & 0xFFFF) as u32 != WA_INACTIVE {
                let controller = HOST.with(|host| host.borrow().as_ref().and_then(|host| host.controller.clone()));
                if let Some(controller) = controller {
                    unsafe {
                        let _ = controller.MoveFocus(0);
                    }
                }
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let shadow = HOST.with(|host| host.borrow().as_ref().map(|host| host.shadow));
            if let Some(shadow) = shadow {
                unsafe {
                    let _ = ShowWindow(shadow, if wparam.0 as u32 == SIZE_MINIMIZED { SW_HIDE } else { SW_SHOWNA });
                }
            }
            // Minimized, the dock is no longer being edited (and again once it is back).
            crate::dock::editing_changed();
            LRESULT(0)
        }
        WM_WINDOWPOSCHANGED => {
            // Moved (by its header): the shadow follows.
            HOST.with(|host| {
                if let Ok(host) = host.try_borrow() {
                    if let Some(host) = host.as_ref().filter(|host| host.window == window) {
                        place_shadow(host, window_scale(window));
                    }
                }
            });
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_DPICHANGED => {
            // Another screen's scale: the same window, redrawn at the new size.
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            unsafe {
                let _ = SetWindowPos(window, None, suggested.left, suggested.top, suggested.right - suggested.left, suggested.bottom - suggested.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            let scale = window_scale(window);
            let gfx = GFX.with(|slot| slot.borrow().clone());
            HOST.with(|host| {
                if let Ok(host) = host.try_borrow() {
                    if let (Some(host), Some(gfx)) = (host.as_ref(), gfx) {
                        let (w, h) = ((suggested.right - suggested.left) as f32, (suggested.bottom - suggested.top) as f32);
                        let _ = draw(&gfx, host, w, h, scale);
                        if let Some(controller) = &host.controller {
                            let mut client = RECT::default();
                            unsafe {
                                let _ = GetClientRect(window, &mut client);
                                let _ = controller.SetBounds(client);
                            }
                        }
                        place_shadow(host, scale);
                    }
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            closed_by_user();
            LRESULT(0)
        }
        MESSAGE_EXPORT => {
            export(window);
            LRESULT(0)
        }
        MESSAGE_IMPORT => {
            import(window);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
