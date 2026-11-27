//! The dock process: its window, the screen space it reserves, and every way out.
//!
//! This is the foundation stage: the bar is a plain placeholder strip. What matters here
//! is that the Windows taskbar always comes back, whichever way HotDock ends.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DrawTextW, EndPaint, FillRect, GetMonitorInfoW,
    MonitorFromPoint, SetBkMode, SetTextColor, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HMONITOR,
    MONITORINFO, MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, ABN_FULLSCREENAPP,
    ABN_POSCHANGED, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, EVENT_OBJECT_SHOW, WINEVENT_OUTOFCONTEXT, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    KillTimer, LoadCursorW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetTimer,
    SetWindowPos, TranslateMessage, HWND_BOTTOM, HWND_TOPMOST, IDC_ARROW, MSG, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, WM_APP, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_ENDSESSION, WM_PAINT, WM_QUERYENDSESSION, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::{instance, journal, log, taskbar, watchdog, wide};

pub const WINDOW_CLASS: PCWSTR = w!("HotDockBar");

/// Bar height at 100% scale ("Medium" in the design: 54).
const BAR_HEIGHT_DIP: i32 = 54;
const KEEP_HIDDEN_TIMER: usize = 1;
/// A fast timer that runs for a few seconds whenever the taskbar is unsettled.
const UNSETTLED_TIMER: usize = 2;
const UNSETTLED_MS: u64 = 3000;

const MESSAGE_APPBAR: u32 = WM_APP + 1;
const MESSAGE_EXIT: u32 = WM_APP + 2;
const MESSAGE_SHOW_HOME: u32 = WM_APP + 3;

/// "TaskbarCreated": Explorer broadcasts it when it (re)starts.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static CLEAN_EXIT_EVENT: AtomicIsize = AtomicIsize::new(0);
static APPBAR_REGISTERED: AtomicBool = AtomicBool::new(false);
static CLEANED_UP: AtomicBool = AtomicBool::new(false);
static POSITIONING: AtomicBool = AtomicBool::new(false);
static SHOW_HOOK: AtomicIsize = AtomicIsize::new(0);
static DOCK_WINDOW: AtomicIsize = AtomicIsize::new(0);
static UNSETTLED_UNTIL: AtomicU64 = AtomicU64::new(0);

/// After the switch to auto-hide (at start, after Explorer restarts) Windows shows its
/// taskbars again a few times within the first second, not always with an event. For a
/// few seconds from now, look often enough that none of that reaches the eye.
fn taskbar_unsettled() {
    let window = DOCK_WINDOW.load(Ordering::SeqCst);
    if window == 0 {
        return;
    }
    unsafe {
        UNSETTLED_UNTIL.store(GetTickCount64() + UNSETTLED_MS, Ordering::SeqCst);
        SetTimer(Some(HWND(window as _)), UNSETTLED_TIMER, 15, None);
    }
}

/// Windows calls this (on the dock's own thread) whenever Explorer shows one of its windows.
unsafe extern "system" fn explorer_showed(
    _hook: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    // Object 0 is the window itself (not a part inside it).
    if object == 0 && !CLEANED_UP.load(Ordering::SeqCst) {
        if let Some(tray) = taskbar::as_tray(window) {
            taskbar::hide_again(tray, "show event");
            taskbar_unsettled();
        }
    }
}

/// Listens for Explorer showing its taskbar, so it can be hidden again at once.
fn watch_explorer() {
    stop_watching_explorer();
    let Some(tray) = taskbar::primary() else { return };
    let hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            None,
            Some(explorer_showed),
            taskbar::owner_of(tray),
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    SHOW_HOOK.store(hook.0 as isize, Ordering::SeqCst);
}

fn stop_watching_explorer() {
    let hook = SHOW_HOOK.swap(0, Ordering::SeqCst);
    if hook != 0 {
        unsafe {
            let _ = UnhookWinEvent(HWINEVENTHOOK(hook as _));
        }
    }
}

pub fn run() -> i32 {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let Some(_singleton) = instance::claim() else {
        // Already running: ask that one to show its Home page and leave.
        instance::signal(instance::SHOW_HOME_EVENT);
        return 0;
    };
    if instance::old_hotdock_runs() {
        log::warn("The earlier HotDock is running; not starting beside it.");
        return 3;
    }
    log::info(&format!("HotDock {} starting.", env!("CARGO_PKG_VERSION")));

    // A crash inside the dock: put the taskbar back at once, then let the process die so
    // the watchdog restarts it.
    std::panic::set_hook(Box::new(|info| {
        log::error(&format!("panic: {info}"));
        taskbar::restore();
    }));

    // Left over from a run that ended badly and had no watchdog to clean up.
    if journal::exists() && taskbar::restore() {
        log::warn("Restored the Windows taskbar from a journal left by an earlier run.");
    }

    let window = match create_window() {
        Ok(window) => window,
        Err(e) => {
            log::error(&format!("window could not be created: {e}"));
            return 1;
        }
    };

    // The watchdog first: from the moment the taskbar is touched, someone must be watching.
    match watchdog::start() {
        Ok(clean_exit) => CLEAN_EXIT_EVENT.store(clean_exit, Ordering::SeqCst),
        Err(e) => log::error(&format!("watchdog could not be started: {e}")),
    }
    if let Err(e) = taskbar::take_over() {
        log::error(&format!("taskbar left alone: {e}"));
        watchdog::mark_clean_exit(CLEAN_EXIT_EVENT.load(Ordering::SeqCst));
        return 1;
    }
    DOCK_WINDOW.store(window.0 as isize, Ordering::SeqCst);
    watch_explorer();
    taskbar_unsettled();
    register_appbar(window);
    position(window);
    unsafe {
        SetTimer(Some(window), KEEP_HIDDEN_TIMER, 2000, None);
    }
    instance::listen(instance::EXIT_EVENT, window, MESSAGE_EXIT);
    instance::listen(instance::SHOW_HOME_EVENT, window, MESSAGE_SHOW_HOME);
    log::info("Taskbar taken over; dock is up.");

    let mut message = MSG::default();
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    clean_up(window);
    log::info("HotDock closed normally.");
    0
}

fn create_window() -> Result<HWND, String> {
    unsafe {
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::SeqCst);
        let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 {
            return Err("window class was refused".into());
        }
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            WINDOW_CLASS,
            w!("HotDock"),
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
        .map_err(|e| e.to_string())
    }
}

fn appbar_data(window: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: window,
        uCallbackMessage: MESSAGE_APPBAR,
        uEdge: ABE_BOTTOM,
        ..Default::default()
    }
}

/// Registers the dock as an "application desktop toolbar" so Windows keeps maximized
/// windows out of its strip of the screen.
fn register_appbar(window: HWND) {
    let mut data = appbar_data(window);
    let registered = unsafe { SHAppBarMessage(ABM_NEW, &mut data) } != 0;
    APPBAR_REGISTERED.store(registered, Ordering::SeqCst);
    if !registered {
        log::warn("Windows refused the dock's screen-space registration.");
    }
}

fn primary_monitor() -> (HMONITOR, RECT) {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY);
        let _ = GetMonitorInfoW(monitor, &mut info);
        (monitor, info.rcMonitor)
    }
}

/// Puts the bar along the bottom of the primary monitor and reserves that strip.
fn position(window: HWND) {
    if POSITIONING.swap(true, Ordering::SeqCst) {
        return;
    }
    let (monitor, screen) = primary_monitor();
    let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
    unsafe {
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
    }
    let height = (BAR_HEIGHT_DIP * dpi_y as i32 + 48) / 96;
    let mut rect = RECT {
        left: screen.left,
        top: screen.bottom - height,
        right: screen.right,
        bottom: screen.bottom,
    };
    if APPBAR_REGISTERED.load(Ordering::SeqCst) {
        let mut data = appbar_data(window);
        data.rc = rect;
        unsafe {
            SHAppBarMessage(ABM_QUERYPOS, &mut data);
            // Windows may move the strip up past another bar; keep our own height.
            data.rc.top = data.rc.bottom - height;
            SHAppBarMessage(ABM_SETPOS, &mut data);
        }
        rect = data.rc;
    }
    unsafe {
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    POSITIONING.store(false, Ordering::SeqCst);
}

/// Everything an orderly exit owes: give the screen strip back, restore the taskbar,
/// tell the watchdog. Runs once, whichever exit path gets here first.
fn clean_up(window: HWND) {
    if CLEANED_UP.swap(true, Ordering::SeqCst) {
        return;
    }
    stop_watching_explorer();
    unsafe {
        let _ = KillTimer(Some(window), KEEP_HIDDEN_TIMER);
        let _ = KillTimer(Some(window), UNSETTLED_TIMER);
        if APPBAR_REGISTERED.swap(false, Ordering::SeqCst) {
            let mut data = appbar_data(window);
            SHAppBarMessage(ABM_REMOVE, &mut data);
        }
    }
    taskbar::restore();
    watchdog::mark_clean_exit(CLEAN_EXIT_EVENT.load(Ordering::SeqCst));
}

fn paint(window: HWND) {
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let context = BeginPaint(window, &mut paint);
        let mut client = RECT::default();
        let _ = GetClientRect(window, &mut client);
        let brush = CreateSolidBrush(COLORREF(0x0019_1919));
        FillRect(context, &client, brush);
        let _ = windows::Win32::Graphics::Gdi::DeleteObject(brush.into());
        SetBkMode(context, TRANSPARENT);
        SetTextColor(context, COLORREF(0x008E_8E93));
        let mut text = wide("HotDock");
        text.pop();
        DrawTextW(context, &mut text, &mut client, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        let _ = EndPaint(window, &paint);
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => {
            paint(window);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == KEEP_HIDDEN_TIMER => {
            taskbar::keep_hidden();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == UNSETTLED_TIMER => {
            if CLEANED_UP.load(Ordering::SeqCst) || GetTickCount64() > UNSETTLED_UNTIL.load(Ordering::SeqCst) {
                let _ = KillTimer(Some(window), UNSETTLED_TIMER);
            } else {
                taskbar::keep_hidden();
            }
            LRESULT(0)
        }
        MESSAGE_APPBAR => {
            match wparam.0 as u32 {
                ABN_POSCHANGED => position(window),
                // A full-screen app (a game, a video) opened or closed: step behind it, or come back.
                ABN_FULLSCREENAPP => {
                    let order = if lparam.0 != 0 { HWND_BOTTOM } else { HWND_TOPMOST };
                    let _ = SetWindowPos(window, Some(order), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            position(window);
            LRESULT(0)
        }
        MESSAGE_EXIT => {
            log::info("Exit requested by signal.");
            let _ = DestroyWindow(window);
            LRESULT(0)
        }
        MESSAGE_SHOW_HOME => {
            // Settings (and its Home page) arrive in a later stage.
            log::info("Home page requested by a second start.");
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                clean_up(window);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(window);
            LRESULT(0)
        }
        WM_DESTROY => {
            clean_up(window);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => {
            let created = TASKBAR_CREATED.load(Ordering::SeqCst);
            if created != 0 && message == created {
                // Explorer restarted: its new taskbar is visible and our registration is gone.
                log::info("Explorer restarted; taking the taskbar over again.");
                taskbar::apply();
                watch_explorer();
                taskbar_unsettled();
                register_appbar(window);
                position(window);
                return LRESULT(0);
            }
            DefWindowProcW(window, message, wparam, lparam)
        }
    }
}
