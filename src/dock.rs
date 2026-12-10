//! The dock process: its window, the screen space it reserves, and every way out.
//!
//! Two things live here: making sure the Windows taskbar always comes back, whichever way
//! HotDock ends, and passing what happens to the window (pointer, clicks, windows opening
//! and closing elsewhere) on to the dock's contents in [`crate::ui`].

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SendInput, SetCapture, TrackMouseEvent, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    TME_LEAVE, TRACKMOUSEEVENT, VIRTUAL_KEY, VK_A, VK_D, VK_ESCAPE, VK_MEDIA_PLAY_PAUSE, VK_LWIN, VK_N, VK_S, GetKeyState, VK_CONTROL, VK_SHIFT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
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
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowRect, SC_CLOSE, WM_CAPTURECHANGED, WM_MBUTTONUP, WM_RBUTTONUP, DispatchMessageW, GetAncestor, GetForegroundWindow, GA_ROOT,
    GetWindowThreadProcessId, RegisterShellHookWindow, HSHELL_WINDOWACTIVATED, HSHELL_WINDOWDESTROYED,
    GetMessageW, IsIconic, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage,
    RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow, SetTimer, SetWindowPos,
    ShowWindow, TranslateMessage, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE,
    EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND,
    HWND_BOTTOM, HWND_TOPMOST, IDC_ARROW, MSG, SC_MINIMIZE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
    SWP_NOSIZE, SWP_SHOWWINDOW, SW_RESTORE, SW_SHOWNORMAL, WINEVENT_OUTOFCONTEXT, WM_APP, WM_CLOSE,
    WM_DESTROY, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, HTTRANSPARENT, WS_EX_LAYERED, WS_EX_TRANSPARENT, WM_QUERYENDSESSION,
    WM_MOUSEWHEEL, WM_SYSCOMMAND, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WM_MOUSEFIRST, WM_MOUSELAST, SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use crate::apps::{self, Entry, Pin};
use crate::ui::{Grow, Look, MediaPart, Paint, Target, Ui, Widget};
use crate::panels::{self, Panel};
use crate::{instance, journal, log, taskbar, tracker, tray, watchdog, wide, words};

mod gap;
mod groups;
mod grouppanel;
mod mirrors;

pub const WINDOW_CLASS: PCWSTR = w!("HotDockBar");

const KEEP_HIDDEN_TIMER: usize = 1;
/// A fast timer that runs for a few seconds whenever the taskbar is unsettled.
const UNSETTLED_TIMER: usize = 2;
const UNSETTLED_MS: u64 = 3000;

const MESSAGE_APPBAR: u32 = WM_APP + 1;
const MESSAGE_EXIT: u32 = WM_APP + 2;
const MESSAGE_SHOW_HOME: u32 = WM_APP + 3;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// One-shot: look at the open windows again a moment after something changed.
const REFRESH_TIMER: usize = 3;
/// One-shot: the pointer has rested on a cell long enough to show its name.
const TIP_TIMER: usize = 4;
const TIP_DELAY_MS: u32 = 450;
/// One-shot: the pointer left the dock or the preview; close the preview unless it is on the other.
const PREVIEW_CLOSE_TIMER: usize = 5;
const MESSAGE_PREVIEW_LEFT: u32 = WM_APP + 4;
const MESSAGE_MENU_CHOSEN: u32 = WM_APP + 5;
/// While Search is open: keeps its panel on top of the bar. Fast at first, because Windows
/// places the panel while it slides in, then now and then.
const PANEL_TIMER: usize = 6;
/// Turns the date and time over, just after each minute begins.
const CLOCK_TIMER: usize = 7;
/// Keeps the notification area's window ahead of Explorer's.
const TRAY_TIMER: usize = 8;
/// One-shot: the pointer came onto the media tile or left it a moment ago; the tile widens
/// or narrows to match.
const MEDIA_TIMER: usize = 9;
/// The same for the Claude tile and the system tile.
const CLAUDE_TIMER: usize = 10;
const SYSTEM_TIMER: usize = 11;

/// The tiles that widen under the pointer, the cell each is, and the timer that narrows it.
const GROWING: [(Grow, Target, usize); 4] = [
    (Grow::Media, Target::Media, MEDIA_TIMER),
    (Grow::Claude, Target::Claude, CLAUDE_TIMER),
    (Grow::System, Target::System, SYSTEM_TIMER),
    (Grow::GitHub, Target::GitHub, GITHUB_TIMER),
];
const GITHUB_TIMER: usize = 18;
/// Nothing has played for this long: the media tile leaves the bar, if the user wants that.
/// (Players drop their session for a moment between tracks; that does not count.)
const MEDIA_AWAY_TIMER: usize = 19;
/// While an app is dragged: how often the dock looks whether it has rested on another long
/// enough to make a group.
const DRAG_HOLD_TIMER: usize = 20;
/// The battery is read again once a minute, besides whenever Windows says the power changed.
const BATTERY_TIMER: usize = 21;
const DRAG_HOLD_MS: u32 = 100;
const MEDIA_AWAY_AFTER_MS: u32 = 1500;

/// Starts the wait before the media tile leaves the bar, or stops it: it runs only while
/// nothing plays and the tile is set to go then.
fn watch_media_away(window: HWND) {
    let wanted = look().media_idle_hide && crate::media::now().is_none() && with_main(|ui| !ui.media_away()).unwrap_or(false);
    unsafe {
        if wanted {
            SetTimer(Some(window), MEDIA_AWAY_TIMER, MEDIA_AWAY_AFTER_MS, None);
        } else {
            let _ = KillTimer(Some(window), MEDIA_AWAY_TIMER);
        }
    }
}
/// The delays the Widgets page offers (by their place in its list): before a tile widens
/// under the pointer, and before it narrows after the pointer left.
const OPEN_MS: [u32; 4] = [0, 150, 300, 500];
const CLOSE_MS: [u32; 4] = [0, 120, 300, 600];

/// Whether a tile widens under the pointer, and after how long it widens and narrows. By
/// default at once and 120 ms later, as before the page existed.
fn hover_of(which: Grow) -> (bool, u32, u32) {
    let key = match which {
        Grow::Media => "widgets.hover.media",
        Grow::Claude => "widgets.hover.claude",
        Grow::System => "widgets.hover.system",
        Grow::GitHub => "widgets.hover.github",
    };
    PREFS.with(|prefs| {
        let prefs = prefs.borrow();
        let set = prefs.get(key);
        let on = set.and_then(|set| set.get("on")).and_then(|on| on.as_bool()).unwrap_or(true);
        let pick = |part: &str, list: &[u32; 4], default: usize| {
            let index = set.and_then(|set| set.get(part)).and_then(|index| index.as_u64()).map_or(default, |index| (index as usize).min(3));
            list[index]
        };
        (on, pick("open", &OPEN_MS, 0), pick("close", &CLOSE_MS, 1))
    })
}

/// The pointer came onto a tile that widens (`on_it`), or left it: it widens or narrows now,
/// or once its delay has passed.
fn hover_tile(window: HWND, which: Grow, timer: usize, on_it: bool) {
    let (enabled, open, close) = hover_of(which);
    let expanded = with_ui(|ui| ui.expanded(which)) == Some(true);
    let wait = match (on_it && enabled, expanded) {
        (true, true) | (false, false) => None,
        (true, false) => Some(open),
        (false, true) => Some(close),
    };
    unsafe {
        let _ = KillTimer(Some(window), timer);
        match wait {
            None => {}
            Some(0) => settle_tile(which, on_it && enabled),
            Some(ms) => {
                SetTimer(Some(window), timer, ms, None);
            }
        }
    }
}

/// Widens or narrows a tile; the test program hears of it.
fn settle_tile(which: Grow, wide: bool) {
    if with_ui(|ui| ui.expand(which, wide)) == Some(true) {
        dump();
    }
}
/// The notification area's icons changed.
const MESSAGE_TRAY_CHANGED: u32 = WM_APP + 6;
/// The network or the sound changed.
const MESSAGE_STATUS_CHANGED: u32 = WM_APP + 7;
/// What is playing changed.
const MESSAGE_MEDIA_CHANGED: u32 = WM_APP + 8;
const MESSAGE_CLAUDE_CHANGED: u32 = WM_APP + 9;
const MESSAGE_SYSTEM_CHANGED: u32 = WM_APP + 10;
/// The GitHub calendar changed (or the key, or what GitHub said about it).
const MESSAGE_GITHUB_CHANGED: u32 = WM_APP + 11;
/// The settings window opened or closed, or shows another page: the dock may be in for
/// editing (the Gallery and the Widgets page), or no longer.
const MESSAGE_EDITING: u32 = WM_APP + 12;
/// Whether the user turned the Claude usage tile on (saved), and whether the test program
/// asked for it for one run (`HOTDOCK_CLAUDE=1`; not saved, and not passed on to the docks
/// the watchdog starts later).
static CLAUDE_SAVED: AtomicBool = AtomicBool::new(false);
/// No settings file yet: this machine has not run HotDock before.
static FIRST_RUN: AtomicBool = AtomicBool::new(false);
static CLAUDE_FOR_TEST: AtomicBool = AtomicBool::new(false);
/// `HOTDOCK_CLAUDE=sample`: made-up numbers, nothing asked (to check the tile's look).
static CLAUDE_SAMPLE: AtomicBool = AtomicBool::new(false);
/// `HOTDOCK_CLAUDE=expired`: the tile as when Claude Code's sign-in has run out, nothing asked.
static CLAUDE_EXPIRED: AtomicBool = AtomicBool::new(false);

/// Starts following the Claude usage (or, for the test program, shows the sample).
fn start_claude(window: HWND) {
    if CLAUDE_SAMPLE.load(Ordering::SeqCst) {
        crate::claude::show_sample(window, MESSAGE_CLAUDE_CHANGED);
    } else if CLAUDE_EXPIRED.load(Ordering::SeqCst) {
        crate::claude::show_expired(window, MESSAGE_CLAUDE_CHANGED);
    } else {
        crate::claude::start(window, MESSAGE_CLAUDE_CHANGED);
    }
}

/// The test program's made-up GitHub calendar (`HOTDOCK_GITHUB=sample`), for this run only.
static GITHUB_SAMPLE: AtomicBool = AtomicBool::new(false);

/// Whether the GitHub tile is on the dock: added from the gallery (or the test's sample).
fn github_on() -> bool {
    GITHUB_SAMPLE.load(Ordering::SeqCst) || widget_order().contains(&Widget::GitHub)
}

/// Starts or stops following GitHub as the tile comes onto the dock or leaves it.
fn apply_github(window: HWND) {
    let on = github_on();
    if on {
        if GITHUB_SAMPLE.load(Ordering::SeqCst) {
            crate::github::show_sample(window, MESSAGE_GITHUB_CHANGED);
        } else {
            crate::github::start(window, MESSAGE_GITHUB_CHANGED);
        }
    } else {
        crate::github::stop();
    }
    let state = on.then(crate::github::state);
    if let Some(Err(e)) = with_all(|ui| ui.set_github(state.clone())) {
        log::error(&format!("the GitHub tile could not be drawn: {e}"));
    }
    dump();
}

fn claude_on() -> bool {
    CLAUDE_SAVED.load(Ordering::SeqCst) || CLAUDE_FOR_TEST.load(Ordering::SeqCst)
}

/// The Claude usage tile was turned on or off from the menu.
fn toggle_claude(window: HWND) {
    let on = !CLAUDE_SAVED.load(Ordering::SeqCst);
    CLAUDE_SAVED.store(on, Ordering::SeqCst);
    save_settings();
    log::info(if on { "Claude usage tile turned on." } else { "Claude usage tile turned off." });
    if claude_on() {
        start_claude(window);
    } else {
        crate::claude::stop();
    }
    let state = claude_on().then(crate::claude::state);
    if let Some(Err(e)) = with_all(|ui| ui.set_claude(state)) {
        log::error(&format!("the Claude tile could not be drawn: {e}"));
    }
    dump();
}
const PANEL_FAST_MS: u64 = 700;
static PANEL_FAST_UNTIL: AtomicU64 = AtomicU64::new(0);
const TIP_CLASS: PCWSTR = w!("HotDockTip");

/// Which panel (0: none) was open when the button went down on the dock.
static PANEL_AT_PRESS: AtomicU32 = AtomicU32::new(0);
/// Whether the notification area's panel was open then (the press itself closes it).
static TRAY_AT_PRESS: AtomicBool = AtomicBool::new(false);
/// The group whose panel was open when the button went down on the bar (0 for none).
static GROUP_AT_PRESS: AtomicU32 = AtomicU32::new(0);
/// The same for the dock's menu (such as the media tile's list of apps).
static MENU_AT_PRESS: AtomicBool = AtomicBool::new(false);

/// Opens the notification area's panel above its tile, whose middle is at `centre`.
fn open_tray(window: HWND, centre: i32) {
    let dpi = dpi_of(window);
    let mut dock = RECT::default();
    unsafe {
        let _ = GetWindowRect(window, &mut dock);
    }
    dismiss();
    let panel = crate::panels::open();
    crate::traypanel::show(tray::shown(crate::traypanel::icon_size(dpi)), dock.left + centre, dock.top, dpi);
    make_way(panel);
    dump();
}

/// The notification area's panel opened or closed: its arrow turns.
fn tray_opened(open: bool) {
    with_all(|ui| ui.tray_opened(open));
}

/// Shows (or takes down) the tip of an icon on the notification area's panel, in the
/// dock's own label.
fn tray_tip(what: Option<(&str, i32, i32)>) {
    with_ui(|ui| match what {
        Some((text, centre, above)) => {
            let _ = ui.show_label(text, centre, above);
        }
        None => ui.hide_tip(),
    });
}

/// A click on Start or Search: open it, or close it if it is open. A panel that was open
/// when the button went down and is gone by the time it comes up was closed by that very
/// press (Windows closes them on a click elsewhere), so the release must not open it again.
fn toggle(panel: Panel) {
    // The calendar and the quick settings come from the same Windows program and cannot
    // be told apart from outside: either counts as the one that is open.
    let seen_as = if panel == Panel::QuickSettings { Panel::Calendar } else { panel };
    let open = panels::open();
    let closed_by_this_click = PANEL_AT_PRESS.load(Ordering::SeqCst) == seen_as as u32;
    let action = if open == Some(seen_as) {
        // Still open: close it.
        press(&[VK_ESCAPE]);
        "close"
    } else if closed_by_this_click {
        "leave closed"
    } else {
        match panel {
            Panel::Start => press(&[VK_LWIN]),
            Panel::Search => {
                press(&[VK_LWIN, VK_S]);
                watch_panels();
            }
            Panel::Calendar => {
                press(&[VK_LWIN, VK_N]);
                watch_panels();
            }
            Panel::QuickSettings => {
                press(&[VK_LWIN, VK_A]);
                watch_panels();
            }
        }
        "open"
    };
    log::info(&format!("{panel:?} button: {action} (open: {open:?})."));
}

unsafe extern "system" fn tip_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        // The label never takes the pointer.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => DefWindowProcW(window, message, wparam, lparam),
    }
}

/// The window the name label is drawn in. `None` just means no labels.
fn create_tip_window() -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tip_proc),
            hInstance: instance.into(),
            lpszClassName: TIP_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            TIP_CLASS,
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
        .ok()
    }
}

thread_local! {
    /// What the button went down on among the widgets (while they can be edited or dragged).
    static PRESSED_WIDGET: std::cell::Cell<Option<crate::ui::EditHit>> = const { std::cell::Cell::new(None) };
    /// The dock's contents. Only the window's thread touches it.
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
    static PINS: RefCell<Vec<Pin>> = const { RefCell::new(Vec::new()) };
    /// Where the user dragged the apps, pinned or not (by `Entry::key`).
    static ORDER: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The groups of pinned apps.
    static GROUPS: RefCell<Vec<apps::Group>> = const { RefCell::new(Vec::new()) };
    /// What the settings window's pages set (see `settings::Settings::prefs`).
    static PREFS: RefCell<serde_json::Map<String, serde_json::Value>> = RefCell::new(serde_json::Map::new());
}
static WINDOW_WIDTH: AtomicI32 = AtomicI32::new(0);
static WINDOW_DPI: AtomicU32 = AtomicU32::new(96);
static TRACKING_POINTER: AtomicBool = AtomicBool::new(false);
/// Where the left button went down: the cell (or -1) and the pointer's x.
static PRESSED_CELL: AtomicI32 = AtomicI32::new(-1);
static PRESSED_AT: AtomicI32 = AtomicI32::new(0);
static DRAGGING: AtomicBool = AtomicBool::new(false);
/// The dock is being edited (see `MESSAGE_EDITING`), and a widget is being dragged.
static EDITING: AtomicBool = AtomicBool::new(false);
static WIDGET_DRAGGING: AtomicBool = AtomicBool::new(false);
/// The windows the dock currently shows a running app for.
static KNOWN_WINDOWS: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

/// The dock's apps as they are now, with these windows open.
fn dock_entries(windows: &[crate::tracker::AppWindow]) -> Vec<Entry> {
    let tiles = tiles_beside_apps();
    PINS.with(|pins| ORDER.with(|order| GROUPS.with(|groups| apps::entries(&pins.borrow(), windows, &order.borrow(), &groups.borrow(), tiles))))
}

/// Whether a tile (a widget, not a separator) sits right before and right after the apps
/// on the bar.
fn tiles_beside_apps() -> (bool, bool) {
    let order: Vec<Widget> = widget_order().into_iter().filter(|widget| *widget != Widget::Claude || claude_on()).collect();
    let Some(at) = order.iter().position(|widget| *widget == Widget::Apps) else { return (false, false) };
    let tile = |widget: Option<&Widget>| matches!(widget, Some(widget) if !matches!(widget, Widget::Separator(_)));
    (at > 0 && tile(order.get(at - 1)), tile(order.get(at + 1)))
}

/// Runs `action` on the dock's contents, unless they are busy (a message arrived in the
/// middle of another one) or not there.
fn with_ui<T>(action: impl FnOnce(&mut Ui) -> T) -> Option<T> {
    // On another screen's dock, its own bar.
    let current = mirrors::CURRENT.with(|current| current.get());
    if current != 0 && current != DOCK_WINDOW.load(Ordering::SeqCst) {
        return mirrors::with(current, action);
    }
    with_main(action)
}

/// The main dock's bar, whichever dock the message being handled is for.
fn with_main<T>(action: impl FnOnce(&mut Ui) -> T) -> Option<T> {
    UI.with(|ui| ui.try_borrow_mut().ok().and_then(|mut ui| ui.as_mut().map(action)))
}

/// Runs `action` on the main dock's bar and on every other screen's; returns the main
/// one's answer.
fn with_all<T>(mut action: impl FnMut(&mut Ui) -> T) -> Option<T> {
    let main = with_main(&mut action);
    mirrors::each(|mirror| {
        action(&mut mirror.ui);
    });
    main
}

/// The scale of the screen a dock window is on.
fn dpi_of(window: HWND) -> u32 {
    match unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(window) } {
        0 => WINDOW_DPI.load(Ordering::SeqCst),
        dpi => dpi,
    }
}

/// Windows calls this (on the dock's thread) when any window opens, closes, hides, is
/// renamed or comes to the front. Many arrive together, so only note that a look is due.
unsafe extern "system" fn windows_changed(
    _hook: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if object != 0 {
        return;
    }
    // Most of these are about buttons and panes inside windows. Only two kinds matter:
    // a window we show going away, and a top-level window appearing or coming forward.
    let relevant = match event {
        EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE | EVENT_OBJECT_CLOAKED => {
            KNOWN_WINDOWS.lock().is_ok_and(|known| known.contains(&(window.0 as isize)))
        }
        _ => GetAncestor(window, GA_ROOT) == window,
    };
    if relevant {
        refresh_soon();
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        watch_panels();
        // Editing the dock lasts only while the settings window (or something of HotDock's)
        // is in front.
        editing_changed();
    }
}

/// Search may be opening: put its panel above the bar and keep an eye on it for a while.
fn watch_panels() {
    let window = DOCK_WINDOW.load(Ordering::SeqCst);
    if window == 0 || CLEANED_UP.load(Ordering::SeqCst) {
        return;
    }
    let window = HWND(window as _);
    unsafe {
        PANEL_FAST_UNTIL.store(GetTickCount64() + PANEL_FAST_MS, Ordering::SeqCst);
        place_panels(window);
        SetTimer(Some(window), PANEL_TIMER, 15, None);
    }
}

/// Returns whether Search is open.
fn place_panels(window: HWND) -> bool {
    let mut bar = RECT::default();
    unsafe {
        let _ = GetWindowRect(window, &mut bar);
    }
    panels::keep_panels_above([bar.left, bar.top, bar.right, bar.bottom])
}

fn refresh_soon() {
    let window = DOCK_WINDOW.load(Ordering::SeqCst);
    if window != 0 && !CLEANED_UP.load(Ordering::SeqCst) {
        unsafe {
            SetTimer(Some(HWND(window as _)), REFRESH_TIMER, 60, None);
        }
    }
}

fn watch_windows() {
    for (first, last) in [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
        (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
    ] {
        unsafe {
            SetWinEventHook(first, last, None, Some(windows_changed), 0, 0, WINEVENT_OUTOFCONTEXT);
        }
    }
}

/// The pinned apps: the saved ones, or on the first run those found on this machine.
fn load_pins() -> Vec<Pin> {
    let saved = crate::settings::load();
    FIRST_RUN.store(saved.is_none(), Ordering::SeqCst);
    CLAUDE_SAVED.store(saved.as_ref().is_some_and(|saved| saved.claude_usage), Ordering::SeqCst);
    if let Some(saved) = &saved {
        PREFS.with(|prefs| *prefs.borrow_mut() = saved.prefs.clone());
        ORDER.with(|order| *order.borrow_mut() = saved.order.clone());
        GROUPS.with(|groups| *groups.borrow_mut() = saved.groups.clone());
    }
    match saved {
        Some(saved) if saved.import_version >= crate::import::VERSION => saved.pins,
        _ => {
            let pins = crate::import::first_pins();
            log::info(&format!("First run: {} pinned apps found.", pins.len()));
            crate::settings::save(&crate::settings::Settings {
                import_version: crate::import::VERSION,
                pins: pins.clone(),
                order: Vec::new(),
                groups: Vec::new(),
                claude_usage: CLAUDE_SAVED.load(Ordering::SeqCst),
                prefs: PREFS.with(|prefs| prefs.borrow().clone()),
            });
            pins
        }
    }
}

fn save_pins() {
    save_settings();
}

fn save_settings() {
    let pins = PINS.with(|pins| pins.borrow().clone());
    crate::settings::save(&crate::settings::Settings {
        import_version: crate::import::VERSION,
        pins,
        order: ORDER.with(|order| order.borrow().clone()),
        groups: GROUPS.with(|groups| groups.borrow().clone()),
        claude_usage: CLAUDE_SAVED.load(Ordering::SeqCst),
        prefs: PREFS.with(|prefs| prefs.borrow().clone()),
    });
}

/// Writes the settings that changed in the settings window, half a second after the last
/// change (moving a slider changes it many times).
const SAVE_TIMER: usize = 12;
static SAVE_PENDING: AtomicBool = AtomicBool::new(false);

/// Everything the settings window shows: what its pages set, and what the dock keeps itself.
pub fn prefs() -> serde_json::Map<String, serde_json::Value> {
    let mut all = PREFS.with(|prefs| prefs.borrow().clone());
    all.insert("claude".into(), serde_json::Value::Bool(CLAUDE_SAVED.load(Ordering::SeqCst)));
    all.entry("apps.list").or_insert_with(default_app_colours);
    all
}

/// The App colours list until the page changes it: the earlier HotDock's colours, with the
/// app's badge colour (`icon`) and the colour of its window in the page's preview (`win`).
/// This is the one place they are written down; the page gets them with the settings.
const DEFAULT_APP_COLOURS: &str = r##"[
    { "name": "Spotify", "exe": "spotify.exe", "icon": "#1DB954", "win": "#121212", "bar": "#121212", "back": "#000000" },
    { "name": "Photoshop", "exe": "photoshop.exe", "icon": "#31A8FF", "win": "#323232", "bar": "#323232", "back": "#323232" },
    { "name": "Dosya Gezgini", "exe": "explorer.exe", "icon": "#E8B04A", "win": "#1C1C1C", "bar": "#1C1C1C", "back": "#1C1C1C" },
    { "name": "Steam", "exe": "steam.exe", "icon": "#2A475E", "win": "#171D25", "bar": "#171D25", "back": "#171D25" },
    { "name": "Unity", "exe": "unity.exe", "icon": "#4C4C4C", "win": "#141414", "bar": "#141414", "back": "#141414" },
    { "name": "VS Code", "exe": "code.exe", "icon": "#007ACC", "win": "#191920", "bar": "#191920", "back": "#191920" },
    { "name": "Claude", "exe": "claude.exe", "icon": "#D97757", "win": "#191919", "bar": "#191919", "back": "#191919" }
]"##;

fn default_app_colours() -> serde_json::Value {
    serde_json::from_str(DEFAULT_APP_COLOURS).unwrap_or_else(|_| serde_json::Value::Array(Vec::new()))
}

/// The pinned apps and the ones open now, as the settings window lists them: name and program.
pub fn pinned_apps() -> Vec<(String, String)> {
    let mut apps: Vec<(String, String)> = PINS.with(|pins| pins.borrow().iter().map(|pin| (pin.name.clone(), pin.exe.clone())).collect());
    // And the apps open now that are not pinned (App colours can take any of them).
    for entry in dock_entries(&tracker::snapshot()) {
        if entry.pin.is_none() && entry.group.is_none() && !entry.exe.is_empty() && !apps.iter().any(|(_, exe)| exe.eq_ignore_ascii_case(&entry.exe)) {
            apps.push((entry.name.clone(), entry.exe.clone()));
        }
    }
    apps
}

/// A setting changed in the settings window. Where the dock knows it, it takes effect now.
pub fn set_pref(key: &str, value: serde_json::Value) {
    let window = HWND(DOCK_WINDOW.load(Ordering::SeqCst) as _);
    if key == "claude" {
        if value.as_bool().unwrap_or(false) != CLAUDE_SAVED.load(Ordering::SeqCst) {
            toggle_claude(window);
        }
        return;
    }
    // Kept where Windows looks for it, not in the settings file; the page is told how it
    // came out.
    if key == "home.enabled" {
        if value.as_bool().unwrap_or(true) {
            if stepped_aside() {
                match step_in(window) {
                    Ok(()) => log::info("HotDock stepped in again: taskbar taken over."),
                    Err(e) => log::error(&format!("taskbar left alone: {e}")),
                }
            }
        } else {
            step_aside(window);
        }
        crate::settings_window::refresh();
        return;
    }
    if let Some(which) = key.strip_prefix("home.shortcut.") {
        let place = if which == "desktop" { crate::startup::Place::Desktop } else { crate::startup::Place::StartMenu };
        crate::startup::set_shortcut(place, value.as_bool().unwrap_or(false));
        crate::settings_window::refresh();
        return;
    }
    if key == "home.startup" {
        crate::startup::set(value.as_bool().unwrap_or(false));
        crate::settings_window::refresh();
        return;
    }
    PREFS.with(|prefs| prefs.borrow_mut().insert(key.to_string(), value));
    SAVE_PENDING.store(true, Ordering::SeqCst);
    unsafe {
        SetTimer(Some(window), SAVE_TIMER, 500, None);
    }
    if key.starts_with("dock.") || key == "themes.glass" || key.starts_with("themes.grain") || key.starts_with("widgets.media.") || key.starts_with("widgets.battery.") {
        apply_look(window);
    }
    if key == "behaviour.hide" {
        apply_hiding(window);
    }
    if key == "behaviour.motion" || key == "behaviour.reduce" {
        apply_look(window);
    }
    if key == "prefs.lang" || key == "prefs.clock" {
        apply_language();
        let number = |key: &str| PREFS.with(|prefs| prefs.borrow().get(key).and_then(|value| value.as_u64()).unwrap_or(0));
        log::info(&format!("Language: {}, clock: {}.", number("prefs.lang"), number("prefs.clock")));
        let _ = with_all(|ui| ui.redraw());
        dump();
    }
    if key.starts_with("behaviour.") && key != "behaviour.hide" {
        log::info(&format!("Behaviour: {:?}.", behaviour()));
    }
    if key == "behaviour.hide" || key.starts_with("apps.") {
        watch_paint(window);
    }
    if key == "widgets.dock" || key == "widgets.sepModel" {
        apply_widgets();
        if github_on() != with_main(|ui| ui.github().is_some()).unwrap_or(false) {
            apply_github(window);
        }
    }
    if key.starts_with("screens.") {
        mirrors::sync();
        mirrors::restyle();
        refresh();
    }
    // Widening turned off for a tile that is wide just now: it narrows at once.
    for (which, _, timer) in GROWING {
        if key.starts_with("widgets.hover.") && !hover_of(which).0 && with_ui(|ui| ui.expanded(which)) == Some(true) {
            unsafe {
                let _ = KillTimer(Some(window), timer);
            }
            settle_tile(which, false);
        }
    }
}

/// The dock's look as the Dock page set it: what is not set (or not understood) stays as
/// it was before the page existed.
/// The language and the clock's hours as the Preferences page set them.
fn apply_language() {
    let number = |key: &str| PREFS.with(|prefs| prefs.borrow().get(key).and_then(|value| value.as_u64()).unwrap_or(0));
    crate::words::set_language(number("prefs.lang") as u8);
    crate::clock::set_hours(number("prefs.clock") as u8);
}

/// "Ayarları sıfırla" on the Preferences page: every setting back to how it was the first
/// time, and the dock drawn that way. Pins, the GitHub key, starting with Windows and the
/// shortcuts are not settings and stay.
pub fn reset_prefs() {
    let window = HWND(DOCK_WINDOW.load(Ordering::SeqCst) as _);
    let count = PREFS.with(|prefs| {
        let mut prefs = prefs.borrow_mut();
        let count = prefs.len();
        prefs.clear();
        count
    });
    SAVE_PENDING.store(true, Ordering::SeqCst);
    unsafe {
        SetTimer(Some(window), SAVE_TIMER, 500, None);
    }
    if CLAUDE_SAVED.load(Ordering::SeqCst) {
        toggle_claude(window);
    }
    apply_language();
    apply_look(window);
    apply_hiding(window);
    watch_paint(window);
    apply_widgets();
    if github_on() != with_main(|ui| ui.github().is_some()).unwrap_or(false) {
        apply_github(window);
    }
    mirrors::sync();
    mirrors::restyle();
    let _ = with_all(|ui| ui.redraw());
    refresh();
    log::info(&format!("Settings reset ({count} were set)."));
}

/// Whether Windows' own "Animation effects" setting is on.
fn windows_animates() -> bool {
    let mut on = windows::core::BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(
            windows::Win32::UI::WindowsAndMessaging::SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut windows::core::BOOL as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    on.as_bool()
}

/// The Behaviour page's clicking and hovering settings.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Behaviour {
    /// Step behind full-screen apps (games, videos).
    fullscreen: bool,
    /// A click on the app in front minimizes it.
    minimize: bool,
    /// The middle button: 0 a new window, 1 closes the app's windows, 2 nothing.
    middle: u8,
    /// Pins cannot be dragged to another place.
    lock: bool,
    /// Window previews over running apps (else their name, as for the others).
    previews: bool,
    /// How long the pointer rests before a preview or a name shows.
    delay_ms: u32,
    /// The name label over apps.
    labels: bool,
}

fn behaviour() -> Behaviour {
    PREFS.with(|prefs| {
        let prefs = prefs.borrow();
        let switch = |key: &str, default: bool| prefs.get(key).and_then(|value| value.as_bool()).unwrap_or(default);
        let number = |key: &str| prefs.get(key).and_then(|value| value.as_u64());
        Behaviour {
            fullscreen: switch("behaviour.fullscreen", true),
            minimize: switch("behaviour.minimize", true),
            middle: number("behaviour.middle").unwrap_or(0).min(2) as u8,
            lock: switch("behaviour.lock", false),
            previews: switch("behaviour.previews", true),
            delay_ms: [0, 250, TIP_DELAY_MS, 700][number("behaviour.delay").unwrap_or(2).min(3) as usize],
            labels: switch("behaviour.labels", true),
        }
    })
}

/// The grain's strength until the user moves its slider, in percent (as on the page).
const GRAIN_PERCENT: f64 = 6.0;

fn look() -> Look {
    let mut look = Look::default();
    PREFS.with(|prefs| {
        let prefs = prefs.borrow();
        let number = |key: &str| prefs.get(key).and_then(|value| value.as_f64());
        let switch = |key: &str| prefs.get(key).and_then(|value| value.as_bool());
        if let Some(glass) = number("dock.glass") {
            look.glass = (glass.clamp(0.0, 100.0) * 255.0 / 100.0).round() as u8;
        }
        if let Some(tiles) = number("dock.tiles") {
            look.tiles = (tiles.clamp(0.0, 40.0) * 255.0 / 100.0).round() as u8;
        }
        if let Some(corner) = number("dock.corner") {
            look.corner = corner.clamp(8.0, 28.0) as f32;
        }
        let own = prefs.get("dock.dotCustom").and_then(|value| value.as_str()).and_then(hex_colour);
        look.dot = match prefs.get("dock.dot").and_then(|value| value.as_str()) {
            Some("blue") => (0x0A, 0x84, 0xFF),
            Some("white") => (0xF5, 0xF5, 0xF7),
            Some("custom") => own.unwrap_or(look.dot),
            _ => look.dot,
        };
        if let Some(opacity) = number("dock.dotOpacity") {
            look.dot_opacity = (opacity.clamp(10.0, 100.0) * 255.0 / 100.0).round() as u8;
        }
        if let Some(tint) = prefs.get("dock.tint").and_then(|value| value.as_str()).and_then(hex_colour) {
            look.tint = tint;
        }
        look.clear = number("themes.glass") == Some(1.0);
        // The grain: off unless asked for; its strength in percent, 1 to 20.
        if switch("themes.grain") == Some(true) {
            look.grain = (number("themes.grainAmount").unwrap_or(GRAIN_PERCENT).clamp(1.0, 20.0) * 255.0 / 100.0).round() as u8;
        }
        let text = |key: &str| prefs.get(key).and_then(|value| value.as_str());
        let line = match text("widgets.media.colour") {
            Some("pink") => Some((0xEB, 0x6A, 0x7C)),
            Some("blue") => Some((0x0A, 0x84, 0xFF)),
            Some("green") => Some((0x30, 0xD1, 0x58)),
            Some("orange") => Some((0xFF, 0x9F, 0x0A)),
            Some("custom") => text("widgets.media.colourCustom").and_then(hex_colour),
            _ => None,
        };
        // White stays a little see-through, as it always was; a colour is solid.
        if let Some((r, g, b)) = line {
            look.media_line = (0xFF, r, g, b);
        }
        look.media_idle_hide = text("widgets.media.idle") == Some("hide");
        // Animations off on the Behaviour page: none. Windows asking for less motion (its
        // "Animation effects" off) while the page says to follow it: short.
        look.motion = if switch("behaviour.motion") == Some(false) {
            2
        } else if switch("behaviour.reduce") != Some(false) && !windows_animates() {
            1
        } else {
            0
        };
        if let Some(size) = number("dock.size") {
            look.size = (size.clamp(0.0, 2.0)) as usize;
        }
        look.attached = switch("dock.attached").unwrap_or(true);
        if let Some(gap) = number("dock.tileGap") {
            look.tile_gap = gap.clamp(0.0, 16.0) as f32;
        }
        look.battery_colour = u8::from(text("widgets.battery.colour") == Some("green"));
        look.battery_low = switch("widgets.battery.low").unwrap_or(true);
        look.battery_saver = switch("widgets.battery.saver").unwrap_or(true);
    });
    look
}

/// A colour written as the settings page's colour picker gives it: "#RRGGBB".
fn hex_colour(text: &str) -> Option<(u8, u8, u8)> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let part = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some((part(0)?, part(2)?, part(4)?))
}

/// Draws the bar with the look the Dock page set. If the dock is busy just now, a moment later.
const LOOK_TIMER: usize = 13;
fn apply_look(window: HWND) {
    let look = look();
    mirrors::restyle();
    match with_main(|ui| ui.set_look(look)) {
        Some(Ok(true)) => {
            log::info(&format!("Dock look changed: {look:?}."));
            // A new size, or floating: the window and the strip of the screen it keeps.
            let mut now = RECT::default();
            unsafe {
                let _ = GetWindowRect(window, &mut now);
            }
            let (wanted, _) = bar_rect();
            if now.bottom - now.top != wanted.bottom - wanted.top {
                position(window);
                log::info(&format!("Dock window is now {} pixels tall.", wanted.bottom - wanted.top));
            }
            dump();
        }
        Some(Ok(false)) => {}
        Some(Err(e)) => log::error(&format!("the dock's new look could not be drawn: {e}")),
        None => unsafe {
            SetTimer(Some(window), LOOK_TIMER, 60, None);
        },
    }
    // The media tile may have to leave (or has come back with the setting turned off).
    watch_media_away(window);
}

/// Hiding, as the Behaviour page set it: 0 never, 1 smart (while a window touches the
/// bar), 2 always. Hidden, the bar slides below the screen's edge and the window becomes a
/// strip a couple of pixels high along it; the pointer on that strip brings the bar back.
/// In either hiding mode no strip of the screen is kept for the dock, so windows that fill
/// the screen reach its bottom.
fn hide_mode() -> u64 {
    PREFS.with(|prefs| prefs.borrow().get("behaviour.hide").and_then(|mode| mode.as_u64()).unwrap_or(0).min(2))
}

static HIDDEN: AtomicBool = AtomicBool::new(false);
/// Since when (milliseconds since start-up) nothing has kept the bar up; 0 while something does.
static UNNEEDED_SINCE: AtomicU64 = AtomicU64::new(0);
static REVEAL_PENDING: AtomicBool = AtomicBool::new(false);
/// While a hiding mode is on: looks every quarter second whether the bar should go or come.
const HIDE_TIMER: usize = 14;
const HIDE_CHECK_MS: u32 = 250;
/// How long nothing must keep the bar up before it goes.
const HIDE_AFTER_MS: u64 = 600;
/// One-shot: the pointer reached the strip; the bar comes if it is still there.
const REVEAL_TIMER: usize = 15;
const REVEAL_AFTER_MS: u32 = 100;
/// One-shot: the bar has slid away; the window becomes the strip.
const SHRINK_TIMER: usize = 16;
/// The strip's height at 100%.
const STRIP_DIP: i32 = 2;

/// The hiding mode changed (or the dock started): start or stop looking, bring the bar back
/// if hiding is off, and keep the strip of the screen that goes with the mode.
fn apply_hiding(window: HWND) {
    if STEPPED_ASIDE.load(Ordering::SeqCst) {
        return;
    }
    let mode = hide_mode();
    unsafe {
        if mode == 0 {
            let _ = KillTimer(Some(window), HIDE_TIMER);
        } else {
            SetTimer(Some(window), HIDE_TIMER, HIDE_CHECK_MS, None);
        }
    }
    UNNEEDED_SINCE.store(0, Ordering::SeqCst);
    if mode == 0 {
        mirrors::reveal_all();
    }
    if mode == 0 && HIDDEN.load(Ordering::SeqCst) {
        reveal(window);
    } else {
        position(window);
        mirrors::place_all();
    }
    log::info(&format!("Hiding: {}.", ["off", "smart", "always"][mode as usize]));
}

/// Whether something keeps every dock up just now: a drag, the dock's menu or one of its
/// panels, or Start, Search, the calendar or the quick settings (Windows shows its own
/// taskbar with them too).
fn docks_kept() -> bool {
    DRAGGING.load(Ordering::SeqCst)
        || WIDGET_DRAGGING.load(Ordering::SeqCst)
        || crate::menu::is_shown()
        || crate::traypanel::is_shown()
        || grouppanel::is_shown()
        || crate::preview::is_shown()
        || panels::open().is_some()
}

/// Whether something keeps the main bar up just now, apart from the pointer on the strip:
/// the above, the pointer on it, and with smart hiding no window on its screen reaching it.
/// (The docks on the other screens decide for themselves, see `mirrors::hide_check`.)
fn bar_needed(window: HWND, mode: u64, kept: bool) -> bool {
    if kept {
        return true;
    }
    if !HIDDEN.load(Ordering::SeqCst) && pointer_on_dock(window) {
        return true;
    }
    mode == 1 && !window_on_bar()
}

fn pointer_on_dock(window: HWND) -> bool {
    let (mut at, mut dock) = (POINT::default(), RECT::default());
    unsafe {
        let _ = GetCursorPos(&mut at);
        let _ = GetWindowRect(window, &mut dock);
    }
    at.x >= dock.left && at.x < dock.right && at.y >= dock.top && at.y < dock.bottom
}

/// Whether an app's window (one the dock would show) reaches into the bar's place. Its
/// visible frame counts, not the invisible border Windows puts round it for resizing.
fn window_on_bar() -> bool {
    let Some((left, right)) = with_main(|ui| ui.pill_span()) else { return false };
    let (full, _) = bar_rect();
    window_on(RECT { left: full.left + left as i32, top: full.top, right: full.left + right as i32, bottom: full.bottom })
}

/// Whether an app's window reaches into `bar` (a place on the screen).
fn window_on(bar: RECT) -> bool {
    tracker::snapshot().iter().any(|app| unsafe {
        let shown = HWND(app.hwnd as _);
        if IsIconic(shown).as_bool() {
            return false;
        }
        let mut frame = RECT::default();
        if DwmGetWindowAttribute(shown, DWMWA_EXTENDED_FRAME_BOUNDS, &mut frame as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            return false;
        }
        frame.left < bar.right && frame.right > bar.left && frame.top < bar.bottom && frame.bottom > bar.top
    })
}

/// Every quarter second while a hiding mode is on.
fn hide_check(window: HWND) {
    let mode = hide_mode();
    if mode == 0 {
        return;
    }
    let kept = docks_kept();
    let now = unsafe { GetTickCount64() };
    // The docks on the other screens, each for itself.
    mirrors::hide_check(mode, kept, now);
    let needed = bar_needed(window, mode, kept);
    if HIDDEN.load(Ordering::SeqCst) {
        if needed {
            reveal(window);
        }
        return;
    }
    if needed {
        UNNEEDED_SINCE.store(0, Ordering::SeqCst);
        return;
    }
    let since = UNNEEDED_SINCE.load(Ordering::SeqCst);
    if since == 0 {
        UNNEEDED_SINCE.store(now, Ordering::SeqCst);
    } else if now.saturating_sub(since) >= HIDE_AFTER_MS {
        hide(window);
    }
}

fn hide(window: HWND) {
    if HIDDEN.swap(true, Ordering::SeqCst) {
        return;
    }
    let window = main_window(window);
    UNNEEDED_SINCE.store(0, Ordering::SeqCst);
    dismiss();
    if let Some(Err(e)) = with_main(|ui| {
        ui.hover(None);
        ui.sink(true)
    }) {
        log::error(&format!("the bar could not slide away: {e}"));
    }
    unsafe {
        SetTimer(Some(window), SHRINK_TIMER, crate::ui::SINK_MOTION.as_millis() as u32 + 30, None);
    }
    log::info("Dock hidden.");
}

/// The main dock's window (what a hiding change works on, whichever dock it came from).
fn main_window(fallback: HWND) -> HWND {
    match DOCK_WINDOW.load(Ordering::SeqCst) {
        0 => fallback,
        main => HWND(main as _),
    }
}

fn reveal(window: HWND) {
    if !HIDDEN.swap(false, Ordering::SeqCst) {
        return;
    }
    let window = main_window(window);
    unsafe {
        let _ = KillTimer(Some(window), SHRINK_TIMER);
        let _ = KillTimer(Some(window), REVEAL_TIMER);
    }
    REVEAL_PENDING.store(false, Ordering::SeqCst);
    UNNEEDED_SINCE.store(0, Ordering::SeqCst);
    // The window first (its contents are still below its edge), then they slide up.
    position(window);
    if let Some(Err(e)) = with_main(|ui| ui.sink(false)) {
        log::error(&format!("the bar could not slide back: {e}"));
    }
    log::info("Dock shown.");
}

/// The widgets in the order the Widgets page keeps (left to right, the apps among them).
fn widget_order() -> Vec<Widget> {
    let ids = PREFS.with(|prefs| {
        prefs.borrow().get("widgets.dock").and_then(|list| list.as_array()).map(|list| list.iter().filter_map(|id| id.as_str().map(str::to_string)).collect::<Vec<_>>())
    });
    let mut order = ids.map_or_else(|| Widget::DEFAULT.to_vec(), |ids| Widget::order(&ids));
    // A list from before separators were items of their own: they go where the Dock
    // page's two switches had them (after Search, before the notification area's arrow).
    let separated = PREFS.with(|prefs| prefs.borrow().get("widgets.sepModel").and_then(|on| on.as_bool()).unwrap_or(false));
    if !separated && !order.iter().any(|widget| matches!(widget, Widget::Separator(_))) {
        let switch = |key: &str| PREFS.with(|prefs| prefs.borrow().get(key).and_then(|on| on.as_bool()).unwrap_or(true));
        if switch("dock.sepRight") {
            if let Some(at) = order.iter().position(|widget| *widget == Widget::Tray) {
                order.insert(at, Widget::Separator(2));
            }
        }
        if switch("dock.sepLeft") {
            order.insert(0, Widget::Separator(1));
        }
    }
    if GITHUB_SAMPLE.load(Ordering::SeqCst) && !order.contains(&Widget::GitHub) {
        order.push(Widget::GitHub);
    }
    // The test program's made-up battery shows whether the list has the tile or not.
    if crate::battery::sampled() && !order.contains(&Widget::Battery) {
        let at = order.iter().position(|widget| *widget == Widget::Tray).unwrap_or(order.len());
        order.insert(at, Widget::Battery);
    }
    order
}

/// Reads the battery and tells the tiles; logged when it starts or stops charging, the
/// energy saver changes, or it passes a tenth.
fn refresh_battery() {
    let power = crate::battery::read();
    let before = with_main(|ui| ui.battery()).unwrap_or_default();
    if power == before {
        return;
    }
    let _ = with_all(|ui| ui.set_battery(power));
    let tenth = |power: &crate::battery::Power| power.percent.map(|percent| percent / 10);
    if (power.plugged, power.charging, power.saver, tenth(&power)) != (before.plugged, before.charging, before.saver, tenth(&before)) {
        let colour = with_main(|ui| ui.battery_colour()).unwrap_or("");
        log::info(&format!(
            "Battery: {:?}%, plugged in: {}, charging: {}, energy saver: {}; the water is {colour}.",
            power.percent, power.plugged, power.charging, power.saver
        ));
    }
    dump();
}

fn apply_widgets() {
    let order = widget_order();
    mirrors::restyle();
    match with_main(|ui| ui.set_widgets(order.clone())) {
        Some(Ok(true)) => {
            log::info(&format!("Widgets: {order:?}."));
            dump();
        }
        Some(Err(e)) => log::error(&format!("the widgets could not be laid out: {e}")),
        _ => {}
    }
}

/// App colours (Themes → App colours): while an app's window fills the screen, the bar's
/// empty places and the strip behind the dock take that app's colours. Off while smart
/// hiding is on: the bar goes away then anyway.
fn paint_on() -> bool {
    let on = PREFS.with(|prefs| prefs.borrow().get("apps.on").and_then(|on| on.as_bool()).unwrap_or(true));
    on && hide_mode() != 1
}

/// While app colours are on: looks a few times a second which app fills the screen (a
/// window can be maximized or restored without anything else happening).
const PAINT_TIMER: usize = 17;
const PAINT_CHECK_MS: u32 = 300;
/// How far from the work area's edges a window may stop and still fill the screen.
const FILL_SLACK: i32 = 8;

/// The colours the dock should wear now, if any.
fn wanted_paint(monitor: HMONITOR) -> Option<Paint> {
    filling_and_paint(monitor).map(|(_, paint)| paint)
}

/// The programs a window's process was started by and installed beside (cached by process:
/// they do not change).
fn started_by(window: isize) -> Vec<String> {
    thread_local! {
        static KNOWN: RefCell<std::collections::HashMap<u32, Vec<String>>> = RefCell::new(std::collections::HashMap::new());
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(HWND(window as _), Some(&mut pid));
    }
    if pid == 0 {
        return Vec::new();
    }
    KNOWN.with(|known| {
        let mut known = known.borrow_mut();
        if known.len() > 64 {
            known.clear();
        }
        known.entry(pid).or_insert_with(|| crate::probe::launchers(pid, 3)).clone()
    })
}

/// The window filling the screen (its visible frame and the screen's work area) and the
/// colours the dock takes on for it.
/// Colours for apps given by the test program for its clips (HOTDOCK_APP_COLOURS, a list
/// like the App colours page's): looked at before the user's list, never saved.
fn given_app_colours() -> Vec<serde_json::Value> {
    std::env::var("HOTDOCK_APP_COLOURS")
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|list| list.as_array().cloned())
        .unwrap_or_default()
}

fn filling_and_paint(monitor: HMONITOR) -> Option<((RECT, RECT), Paint)> {
    if !paint_on() {
        return None;
    }
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    let work = info.rcWork;
    // The front-most app window that fills the screen; smaller ones in front of it do not
    // change what the dock sits against.
    let (filling, frame) = tracker::snapshot().into_iter().find_map(|app| unsafe {
        let shown = HWND(app.hwnd as _);
        if IsIconic(shown).as_bool() {
            return None;
        }
        let mut frame = RECT::default();
        if DwmGetWindowAttribute(shown, DWMWA_EXTENDED_FRAME_BOUNDS, &mut frame as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            return None;
        }
        let fills = frame.left <= work.left + FILL_SLACK && frame.right >= work.right - FILL_SLACK && frame.top <= work.top + FILL_SLACK && frame.bottom >= work.bottom - FILL_SLACK;
        fills.then_some((app, frame))
    })?;
    let file = |path: &str| path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase();
    let exe = file(&filling.exe);
    let pins = PINS.with(|pins| pins.borrow().clone());
    // A helper program's window counts as the program that started it and lives in the
    // folder it lies in (Steam's windows are `steamwebhelper.exe`'s, started by `steam.exe`).
    let parents = started_by(filling.hwnd);
    let paint = PREFS.with(|prefs| {
        let prefs = prefs.borrow();
        let colour = |value: Option<&serde_json::Value>, default: (u8, u8, u8)| value.and_then(|value| value.as_str()).and_then(hex_colour).unwrap_or(default);
        let list = prefs.get("apps.list").cloned().unwrap_or_else(default_app_colours);
        let given = given_app_colours();
        let own = given.iter().chain(list.as_array().into_iter().flatten()).find(|entry| {
            let wanted = entry["exe"].as_str().map(file).unwrap_or_default();
            !wanted.is_empty()
                && (wanted == exe
                    || parents.contains(&wanted)
                    // A pinned app whose shortcut names another program than its windows
                    // (Spotify from the Store): matched by its application id.
                    || pins.iter().any(|pin| file(&pin.exe) == wanted && pin.app_id.is_some() && pin.app_id == filling.app_id))
        });
        if let Some(entry) = own {
            let base = (0x1C, 0x1C, 0x20);
            return Some(Paint { bar: colour(entry.get("bar"), base), back: colour(entry.get("back"), base) });
        }
        // Apps not on the list: the dock's own look, or the default colours.
        (prefs.get("apps.rest").and_then(|rest| rest.as_u64()) == Some(1)).then(|| Paint {
            bar: colour(prefs.get("apps.restBar"), (0x1C, 0x1C, 0x20)),
            back: colour(prefs.get("apps.restBack"), (0x1C, 0x1C, 0x20)),
        })
    })?;
    Some(((frame, work), paint))
}

fn apply_paint() {
    let found = filling_and_paint(primary_monitor().0);
    let paint = found.map(|(_, paint)| paint);
    let changed = match with_main(|ui| ui.set_paint(paint)) {
        Some(Ok(true)) => {
            log::info(&format!("App colours: {paint:?}."));
            true
        }
        Some(Err(e)) => {
            log::error(&format!("the app colours could not be drawn: {e}"));
            false
        }
        _ => false,
    };
    // A window that stops a little short of the dock (Steam leaves a pixel): the colour of
    // the strip behind the dock fills the line between them, once the strip has spread.
    let gap = found.and_then(|((frame, work), paint)| {
        (frame.bottom < work.bottom).then(|| (RECT { left: frame.left.max(work.left), top: frame.bottom, right: frame.right.min(work.right), bottom: work.bottom }, paint.back))
    });
    gap::set(gap, changed);
    mirrors::paint_all();
}

/// App colours were turned on or off, or their settings changed.
fn watch_paint(window: HWND) {
    if STEPPED_ASIDE.load(Ordering::SeqCst) {
        return;
    }
    unsafe {
        if paint_on() {
            SetTimer(Some(window), PAINT_TIMER, PAINT_CHECK_MS, None);
        } else {
            let _ = KillTimer(Some(window), PAINT_TIMER);
        }
    }
    apply_paint();
}

fn save_if_pending(window: HWND) {
    unsafe {
        let _ = KillTimer(Some(window), SAVE_TIMER);
    }
    if SAVE_PENDING.swap(false, Ordering::SeqCst) {
        save_settings();
    }
}

/// The apps' new order after a drag: those on the dock as they are now; those remembered but
/// not running each go back right after the app they followed before.
fn remembered_order(before: &[String], shown: Vec<String>) -> Vec<String> {
    let mut order = shown;
    for (at, key) in before.iter().enumerate() {
        if order.contains(key) {
            continue;
        }
        let after = before[..at].iter().rev().find_map(|earlier| order.iter().position(|known| known == earlier));
        order.insert(after.map_or(0, |index| index + 1), key.clone());
    }
    order
}

/// A drag ended (or was cut short): keep the order the apps were left in.
fn finish_drag() {
    if !DRAGGING.swap(false, Ordering::SeqCst) {
        return;
    }
    let window = HWND(DOCK_WINDOW.load(Ordering::SeqCst) as _);
    unsafe {
        let _ = KillTimer(Some(window), DRAG_HOLD_TIMER);
    }
    let ended = with_ui(|ui| ui.drag_end()).flatten();
    if let Some(crate::ui::DragEnd::Group { app, onto }) = &ended {
        groups::drop_onto(app, onto);
    }
    if let Some(crate::ui::DragEnd::Order(order, keys)) = ended {
        PINS.with(|pins| {
            let mut pins = pins.borrow_mut();
            if order.len() == pins.len() && order.iter().all(|index| *index < pins.len()) {
                *pins = order.iter().map(|index| pins[*index].clone()).collect();
            }
        });
        ORDER.with(|order| {
            let mut order = order.borrow_mut();
            *order = remembered_order(&order, keys);
        });
        save_pins();
        dump();
    }
    refresh_soon();
}

/// The settings window changed in a way that may start or end editing the dock; looked at
/// from the dock's own message loop.
pub fn editing_changed() {
    let window = HWND(DOCK_WINDOW.load(Ordering::SeqCst) as _);
    if !window.is_invalid() {
        unsafe {
            let _ = PostMessageW(Some(window), MESSAGE_EDITING, WPARAM(0), LPARAM(0));
        }
    }
}

fn apply_editing() {
    let on = crate::settings_window::editing_page();
    if EDITING.swap(on, Ordering::SeqCst) == on {
        return;
    }
    if let Some(Err(e)) = with_all(|ui| ui.set_editing(on)) {
        log::error(&format!("the dock could not be shown for editing: {e}"));
    }
    log::info(&format!("Editing the dock: {}.", if on { "on" } else { "off" }));
    dump();
}

/// "Dock'ta her zaman sürüklensin" on the Widgets page: widgets can be dragged on the dock
/// also while the settings window is closed (unless the dock is locked).
fn drag_always() -> bool {
    PREFS.with(|prefs| prefs.borrow().get("widgets.dragAlways").and_then(|on| on.as_bool()).unwrap_or(false)) && !behaviour().lock
}

/// A widget dragged on the dock was let go: the new order is kept, as the Widgets page
/// would keep it.
fn finish_widget_drag() {
    match with_ui(|ui| ui.widget_drag_end()) {
        Some(Ok(Some(order))) => {
            log::info(&format!("Widgets moved on the dock: {order:?}."));
            save_widget_order(&order);
        }
        Some(Err(e)) => log::error(&format!("the dragged widget could not be put down: {e}")),
        _ => {}
    }
}

fn save_widget_order(order: &[Widget]) {
    let ids: Vec<serde_json::Value> = order.iter().map(|widget| serde_json::Value::String(widget.id())).collect();
    set_pref("widgets.dock", serde_json::Value::Array(ids));
    let separated = PREFS.with(|prefs| prefs.borrow().get("widgets.sepModel").and_then(|on| on.as_bool()).unwrap_or(false));
    if !separated {
        set_pref("widgets.sepModel", serde_json::Value::Bool(true));
    }
    crate::settings_window::refresh();
    dump();
}

/// A widget's "−" was clicked: it goes off the dock (the Claude tile is turned off).
fn remove_widget(widget: Widget) {
    if widget == Widget::Apps {
        return;
    }
    let mut order = widget_order();
    order.retain(|other| *other != widget);
    log::info(&format!("Widget taken off the dock: {widget:?}."));
    save_widget_order(&order);
    if widget == Widget::Claude && CLAUDE_SAVED.load(Ordering::SeqCst) {
        set_pref("claude", serde_json::Value::Bool(false));
        crate::settings_window::refresh();
    }
}

/// Shows what belongs above the cell the pointer rests on: the windows of a running app,
/// or the name of anything else.
fn present(window: HWND, index: usize) {
    // Not while a menu or the notification area's panel is up. Nor while one of Windows'
    // own panels is (Start, Search, …): it would be behind it (see `clear_windows_panels`).
    if crate::menu::is_shown() || crate::traypanel::is_shown() || grouppanel::is_shown() || crate::panels::open().is_some() {
        return;
    }
    let found = with_ui(|ui| Some((ui.target(index)?.clone(), ui.cell_centre(index)?))).flatten();
    let Some((target, centre)) = found else { return };
    let wanted = behaviour();
    match target {
        Target::App(entry) if entry.group.is_none() && !entry.windows.is_empty() && wanted.previews => {
            with_ui(|ui| ui.hide_tip());
            let mut dock = RECT::default();
            unsafe {
                let _ = GetWindowRect(window, &mut dock);
            }
            crate::preview::show(&entry.windows, dock.left + centre, dock.top, dpi_of(window));
        }
        // Names over apps (and Start, Search) only if the page wants them; the tiles'
        // labels say what they show and always come.
        Target::App(_) | Target::Start | Target::Search if !wanted.labels => {
            crate::preview::hide();
            with_ui(|ui| ui.hide_tip());
        }
        _ => {
            crate::preview::hide();
            with_ui(|ui| {
                let _ = ui.show_tip(index);
            });
        }
    }
}

/// Takes down the name label and the previews.
fn dismiss() {
    crate::preview::hide();
    with_ui(|ui| ui.hide_tip());
}

/// Windows keeps its Start, Search, calendar and quick settings panels in a layer above
/// every program's windows; only its own taskbar reaches over them (Windows lets no other
/// program do that without special rights). A HotDock menu or panel that just opened while
/// one of them (`panel`, as it was before) was up would stay behind it. Coming to the front
/// closes such a panel by itself; if Windows did not let it come forward, the panel is
/// closed as Escape closes it. (The popup then closes on a click elsewhere by itself, see
/// `crate::outside`.)
fn make_way(panel: Option<crate::panels::Panel>) {
    let Some(panel) = panel else { return };
    let started = Instant::now();
    while crate::panels::open().is_some() && started.elapsed() < Duration::from_millis(150) {
        std::thread::sleep(Duration::from_millis(15));
    }
    let ours = unsafe {
        let mut process = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process));
        process == windows::Win32::System::Threading::GetCurrentProcessId()
    };
    let how = if crate::panels::open().is_none() {
        "went by itself"
    } else if ours {
        "is going by itself"
    } else {
        press(&[VK_ESCAPE]);
        "was closed with Escape"
    };
    log::info(&format!("{panel:?} was open under a HotDock popup and {how} ({} ms).", started.elapsed().as_millis()));
}

const MENU_OPEN: usize = 1;
const MENU_PIN: usize = 2;
const MENU_UNPIN: usize = 3;
const MENU_CLOSE: usize = 4;
const MENU_GROUP_NEW: usize = 5;
const MENU_GROUP_TAKE_OUT: usize = 6;
const MENU_GROUP_RENAME: usize = 7;
const MENU_GROUP_UNGROUP: usize = 8;
/// "Add to group …", one for each group, by its place in the list.
const MENU_GROUP_ADD: usize = 300;
const MENU_TASK_MANAGER: usize = 90;
const MENU_SETTINGS: usize = 92;
const MENU_EDIT: usize = 93;
/// The media tile's list of apps is numbered from here.
const MENU_SOURCE: usize = 500;
const MENU_QUIT: usize = 99;
/// Entries of the app's jump list are numbered from here.
const MENU_JUMP: usize = 1000;

thread_local! {
    /// The app whose menu is up, for when an entry of it is chosen.
    static MENU_APP: RefCell<Option<Entry>> = const { RefCell::new(None) };
    /// The jump list entries of that menu, in the order of their numbers.
    static MENU_JUMPS: RefCell<Vec<crate::jumplist::Item>> = const { RefCell::new(Vec::new()) };
    /// The apps on the media tile's list, by their numbers.
    static MENU_SOURCES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The group the menu's app is in (its menu opened on the group's panel), and the
    /// groups the "Add to" entries name, in their order.
    static MENU_GROUP: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    static MENU_GROUPS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    /// Where the menu was opened: the middle of what it is about, and the top it sits above.
    static MENU_PLACE: std::cell::Cell<(i32, i32)> = const { std::cell::Cell::new((0, 0)) };
}

/// The rows of an app's menu: what the app offers itself (its jump list), then the app,
/// pinning, groups and closing. `in_group` is the group its menu opened in, if any.
fn app_rows(entry: &Entry, in_group: Option<u32>) -> (Vec<crate::menu::Row>, Vec<crate::jumplist::Item>, Vec<u32>) {
    use crate::menu::{Icon, Row};
    let mut rows = Vec::new();
    let mut jumps = Vec::new();
    let mut listed = Vec::new();
    // First what the app offers itself: recent files, its own groups, its tasks.
    use crate::jumplist::Heading;
    let (lists, _) = crate::jumplist::read(entry.app_id.as_deref(), &entry.exe);
    for group in lists {
        rows.push(Row::Heading(match group.heading {
            Heading::Pinned => words::pinned().into(),
            Heading::Named(name) => name,
            Heading::Recent => words::recent().into(),
            Heading::Frequent => words::frequent().into(),
            Heading::Tasks => words::tasks().into(),
        }));
        for item in group.items {
            if item.separator {
                rows.push(Row::Line);
                continue;
            }
            // The icon it was given; else that of the file it opens; else the app's.
            let there = |file: &str| !file.is_empty() && std::path::Path::new(file).exists();
            let icon = if there(&item.icon.0) {
                Icon::At(item.icon.0.clone(), item.icon.1)
            } else if there(&item.target) && !item.target.to_lowercase().contains("\\windowsapps\\") {
                Icon::Of(item.target.clone())
            } else {
                Icon::Of(entry.icon.clone())
            };
            rows.push(Row::Entry { id: MENU_JUMP + jumps.len(), text: item.title.clone(), icon });
            jumps.push(item);
        }
    }
    if !rows.is_empty() {
        rows.push(Row::Line);
    }
    // The app itself: opens it, or one more window of it.
    rows.push(Row::Entry { id: MENU_OPEN, text: entry.name.clone(), icon: Icon::Of(entry.icon.clone()) });
    rows.push(if entry.pinned {
        Row::Entry { id: MENU_UNPIN, text: words::unpin().into(), icon: Icon::Sign('\u{E77A}') }
    } else {
        Row::Entry { id: MENU_PIN, text: words::pin().into(), icon: Icon::Sign('\u{E718}') }
    });
    // Groups: out of the one it is in, or into a new one or one of those there are.
    match in_group {
        Some(_) => rows.push(Row::Entry { id: MENU_GROUP_TAKE_OUT, text: words::remove_from_group().into(), icon: Icon::Sign('\u{E738}') }),
        None => {
            for (id, name) in groups::list() {
                rows.push(Row::Entry { id: MENU_GROUP_ADD + listed.len(), text: words::add_to_group(&name), icon: Icon::None });
                listed.push(id);
            }
            rows.push(Row::Entry { id: MENU_GROUP_NEW, text: words::new_group().into(), icon: Icon::Sign('\u{E8F4}') });
        }
    }
    let close = match entry.windows.len() {
        0 => None,
        1 => Some(words::close_window()),
        _ => Some(words::close_all_windows()),
    };
    if let Some(close) = close {
        rows.push(Row::Entry { id: MENU_CLOSE, text: close.into(), icon: Icon::Sign('\u{E8BB}') });
    }
    (rows, jumps, listed)
}

/// The right-click menu. On an app it is about that app, as on the Windows taskbar; anywhere
/// else on the bar it is HotDock's own. `centre` is the middle of the app's cell.
fn context_menu(window: HWND, target: Option<Target>, centre: Option<i32>) {
    use crate::menu::{Icon, Row};
    let entry = match target {
        Some(Target::App(entry)) => Some(entry),
        _ => None,
    };
    let mut rows = Vec::new();
    let mut jumps = Vec::new();
    let mut listed = Vec::new();
    if entry.as_ref().is_some_and(|entry| entry.group.is_some()) {
        // A group's own menu: its name, and breaking it up.
        rows.push(Row::Entry { id: MENU_GROUP_RENAME, text: words::rename_group().into(), icon: Icon::Sign('\u{E8AC}') });
        rows.push(Row::Entry { id: MENU_GROUP_UNGROUP, text: words::ungroup().into(), icon: Icon::Sign('\u{E711}') });
    } else if let Some(entry) = &entry {
        (rows, jumps, listed) = app_rows(entry, None);
    } else {
        // Settings, editing the dock, Task Manager; then quitting. (The Claude tile is
        // added and taken away in the Gallery now, like every other widget.)
        rows.push(Row::Entry { id: MENU_SETTINGS, text: words::settings().into(), icon: Icon::Sign('\u{E713}') });
        rows.push(Row::Entry { id: MENU_EDIT, text: words::edit_dock().into(), icon: Icon::Sign('\u{E70F}') });
        let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        rows.push(Row::Entry {
            id: MENU_TASK_MANAGER,
            text: words::task_manager().into(),
            icon: Icon::Of(format!("{system}\\System32\\Taskmgr.exe")),
        });
        rows.push(Row::Line);
        rows.push(Row::Entry { id: MENU_QUIT, text: words::quit().into(), icon: Icon::Sign('\u{E7E8}') });
    }
    MENU_APP.with(|app| *app.borrow_mut() = entry);
    MENU_JUMPS.with(|kept| *kept.borrow_mut() = jumps);
    MENU_GROUPS.with(|kept| *kept.borrow_mut() = listed);
    MENU_GROUP.with(|kept| kept.set(None));

    let (mut pointer, mut dock) = (POINT::default(), RECT::default());
    unsafe {
        let _ = GetCursorPos(&mut pointer);
        let _ = GetWindowRect(window, &mut dock);
    }
    let anchor = centre.map_or(pointer.x, |centre| dock.left + centre);
    MENU_PLACE.with(|place| place.set((anchor, dock.top)));
    if std::env::var_os("HOTDOCK_DUMP").is_some() {
        log_menu(&rows);
    }
    let panel = crate::panels::open();
    crate::menu::show(rows, anchor, dock.top, dpi_of(window));
    make_way(panel);
}

/// For the test program: how many entries a menu has, and which is last (it chooses by place).
fn log_menu(rows: &[crate::menu::Row]) {
    let entries: Vec<usize> = rows.iter().filter_map(|row| if let crate::menu::Row::Entry { id, .. } = row { Some(*id) } else { None }).collect();
    log::info(&format!("Menu opened: {} entries, the last: {}.", entries.len(), entries.last().copied().unwrap_or(0)));
}

/// The menu of an app on a group's panel: as on the bar, with "Remove from group".
/// `centre` and `top` are where its cell is on the screen.
fn member_menu(panel: HWND, entry: Entry, id: u32, centre: i32, top: i32) {
    let (rows, jumps, _) = app_rows(&entry, Some(id));
    MENU_APP.with(|app| *app.borrow_mut() = Some(entry));
    MENU_JUMPS.with(|kept| *kept.borrow_mut() = jumps);
    MENU_GROUPS.with(|kept| kept.borrow_mut().clear());
    MENU_GROUP.with(|kept| kept.set(Some(id)));
    MENU_PLACE.with(|place| place.set((centre, top)));
    if std::env::var_os("HOTDOCK_DUMP").is_some() {
        log_menu(&rows);
    }
    crate::menu::show(rows, centre, top, dpi_of(panel));
}

/// An entry of the menu was chosen.
fn menu_chosen(window: HWND, id: usize) {
    let entry = MENU_APP.with(|app| app.borrow_mut().take());
    let jumps = MENU_JUMPS.with(|kept| std::mem::take(&mut *kept.borrow_mut()));
    let listed = MENU_GROUPS.with(|kept| std::mem::take(&mut *kept.borrow_mut()));
    let in_group = MENU_GROUP.with(|kept| kept.take());
    if std::env::var_os("HOTDOCK_DUMP").is_some() {
        log::info(&format!("Menu entry {id} chosen{}.", entry.as_ref().map_or(String::new(), |entry| format!(" for {}", entry.name))));
    }
    match (id, entry) {
        (MENU_GROUP_NEW, Some(entry)) => {
            groups::make(&[entry]);
        }
        (id, Some(entry)) if (MENU_GROUP_ADD..MENU_SOURCE).contains(&id) => {
            if let Some(group) = listed.get(id - MENU_GROUP_ADD) {
                groups::add(*group, &entry);
            }
        }
        (MENU_GROUP_TAKE_OUT, Some(entry)) => {
            if let Some(group) = in_group {
                groups::take_out(group, &entry.key());
            }
        }
        (MENU_GROUP_UNGROUP, Some(entry)) => {
            if let Some(folder) = &entry.group {
                grouppanel::hide();
                groups::ungroup(folder.id);
            }
        }
        (MENU_GROUP_RENAME, Some(entry)) => {
            if let Some(folder) = entry.group {
                let (centre, top) = MENU_PLACE.with(|place| place.get());
                let icon = with_ui(|ui| ui.icon_size()).or_else(|| with_main(|ui| ui.icon_size())).unwrap_or(32);
                grouppanel::show(folder, centre, top, dpi_of(window), icon, true);
            }
        }
        (id, Some(entry)) if id >= MENU_JUMP => {
            if let Some(item) = jumps.get(id - MENU_JUMP) {
                crate::jumplist::open(item, &entry.exe, entry.app_id.as_deref());
            }
        }
        (MENU_OPEN, Some(entry)) => launch(&entry.launch),
        (MENU_PIN, Some(entry)) => {
            PINS.with(|pins| pins.borrow_mut().push(entry.to_pin()));
            save_pins();
        }
        (MENU_UNPIN, Some(entry)) => {
            PINS.with(|pins| {
                let mut pins = pins.borrow_mut();
                if let Some(index) = entry.pin.filter(|index| *index < pins.len()) {
                    pins.remove(index);
                }
            });
            // Unpinned, it is in no group any more.
            groups::forget(&entry.key());
            save_pins();
        }
        (MENU_CLOSE, Some(entry)) => unsafe {
            // What the window's own close button does; the app may ask to save first.
            for handle in &entry.windows {
                let _ = PostMessageW(Some(HWND(*handle as _)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
            }
        },
        (id, None) if (MENU_SOURCE..MENU_JUMP).contains(&id) => {
            let app = MENU_SOURCES.with(|kept| kept.borrow().get(id - MENU_SOURCE).cloned());
            if let Some(app) = app {
                crate::media::choose(&app);
            }
        }
        (MENU_TASK_MANAGER, _) => launch("taskmgr.exe"),
        (MENU_SETTINGS, _) => crate::settings_window::open("home"),
        // The Gallery: while it is open the widgets on the dock can be moved and taken off.
        (MENU_EDIT, _) => crate::settings_window::open("widgets-gallery"),
        (MENU_QUIT, _) => unsafe {
            let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        _ => {}
    }
    refresh_soon();
}

fn launch(what: &str) {
    let target = wide(what);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(target.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

/// Starts an app with administrator rights. Windows asks the user first, as always.
fn launch_as_administrator(what: &str) {
    let target = wide(what);
    unsafe {
        ShellExecuteW(None, w!("runas"), PCWSTR(target.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

/// Whether a key is held down right now.
fn held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0 as i32) < 0 }
}

/// A click on an app, as on the Windows taskbar: with Shift it opens one more window of
/// the app, with Ctrl and Shift it starts it as administrator.
fn click_app(entry: &Entry) {
    if held(VK_SHIFT) && held(VK_CONTROL) {
        log::info(&format!("{}: started as administrator (Ctrl+Shift+click).", entry.name));
        launch_as_administrator(&entry.launch);
    } else if held(VK_SHIFT) {
        log::info(&format!("{}: one more window (Shift+click).", entry.name));
        launch(&entry.launch);
    } else {
        activate(entry);
    }
}

/// A click on the media tile: its buttons, or the app that plays.
fn media_click(x: i32) {
    use crate::media::Command;
    let Some((part, now, entries)) = with_ui(|ui| (ui.media_part(x), ui.media().cloned(), ui.entries())) else { return };
    if std::env::var_os("HOTDOCK_DUMP").is_some() {
        log::info(&format!("Media tile clicked: {part:?}, {} apps listed.", now.as_ref().map_or(0, |now| now.sources.len())));
    }
    match (part, now) {
        // Nothing playing: Windows gives the play key to the app that played last.
        (_, None) => press(&[VK_MEDIA_PLAY_PAUSE]),
        (MediaPart::PlayPause, Some(_)) => crate::media::command(Command::PlayPause),
        // Not when the app says it cannot (a browser often cannot go back).
        (MediaPart::Previous, Some(now)) if now.can_previous => crate::media::command(Command::Previous),
        (MediaPart::Next, Some(now)) if now.can_next => crate::media::command(Command::Next),
        (MediaPart::Previous | MediaPart::Next, Some(_)) => {}
        // The app itself, as a click on it in the dock would: to the front, or minimized.
        (MediaPart::Source, Some(now)) => match media_entry(&now.app, &entries) {
            Some(entry) => activate(&entry),
            None => launch(&format!("shell:AppsFolder\\{}", now.app)),
        },
        // Which app the tile shows; a click while the list was up only closed it.
        (MediaPart::Sources, Some(now)) => {
            if MENU_AT_PRESS.load(Ordering::SeqCst) {
                log::info("Media: the list of apps was up; the click only closed it.");
            } else {
                log::info(&format!("Media: the list of apps opened ({} apps).", now.sources.len()));
                open_sources(&now, &entries);
            }
        }
    }
    refresh_soon();
}

/// The dock's entry for the app behind a media session, if it has one.
fn media_entry(app: &str, entries: &[Entry]) -> Option<Entry> {
    let app = app.to_lowercase();
    // The apps in groups count too.
    entries
        .iter()
        .flat_map(|entry| std::iter::once(entry).chain(entry.group.iter().flat_map(|folder| folder.apps.iter())))
        .filter(|entry| entry.group.is_none())
        .find(|entry| {
            entry.app_id.as_deref().is_some_and(|id| id.to_lowercase() == app) || entry.exe.to_lowercase().rsplit('\\').next() == Some(app.as_str())
        })
        .cloned()
}

/// Opens the list of apps with a media session above the media tile's arrow: each with
/// its icon, its track and its name; the one the tile shows is checked.
fn open_sources(now: &crate::media::Now, entries: &[Entry]) {
    use crate::menu::{Icon, Row};
    let mut rows = vec![Row::Heading(words::media_sources().into())];
    // The one the tile shows comes last, nearest to the tile; the others in Windows' order.
    let mut sources = now.sources.clone();
    sources.sort_by_key(|source| source.app == now.app);
    for (index, source) in sources.iter().enumerate() {
        let entry = media_entry(&source.app, entries);
        let name = entry.as_ref().map(|entry| entry.name.clone()).unwrap_or_else(|| app_name(&source.app));
        let text = if source.title.trim().is_empty() { name } else { format!("{}  ·  {}", source.title, name) };
        let icon = match &entry {
            Some(entry) => Icon::Of(entry.icon.clone()),
            None => Icon::Of(format!("shell:AppsFolder\\{}", source.app)),
        };
        rows.push(Row::Choice { id: MENU_SOURCE + index, text, icon, chosen: source.app == now.app });
    }
    MENU_APP.with(|app| *app.borrow_mut() = None);
    MENU_SOURCES.with(|kept| *kept.borrow_mut() = sources.iter().map(|source| source.app.clone()).collect());
    // Above the dock it was asked from.
    let window = match mirrors::CURRENT.with(|current| current.get()) {
        0 => HWND(DOCK_WINDOW.load(Ordering::SeqCst) as _),
        current => HWND(current as _),
    };
    let mut dock = RECT::default();
    unsafe {
        let _ = GetWindowRect(window, &mut dock);
    }
    let anchor = with_ui(|ui| ui.media_sources_at()).flatten().map_or(dock.left, |x| dock.left + x);
    let panel = crate::panels::open();
    crate::menu::show(rows, anchor, dock.top, dpi_of(window));
    make_way(panel);
    // While the list is up the arrow points down, as the notification area's does.
    with_ui(|ui| ui.sources_open(true));
}

/// A readable name from a media session's app id, for an app the dock does not have:
/// "Spotify.exe" → "Spotify", "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic" → "ZuneMusic".
fn app_name(app: &str) -> String {
    let last = app.rsplit('!').next().unwrap_or(app);
    let last = last.strip_suffix(".exe").or_else(|| last.strip_suffix(".EXE")).unwrap_or(last);
    last.rsplit('.').next().unwrap_or(last).to_owned()
}

/// Looks at the open windows and shows the apps accordingly.
fn refresh() {
    if DRAGGING.load(Ordering::SeqCst) {
        // Not in the middle of a drag: the cells are on the move.
        refresh_soon();
        return;
    }
    let windows = tracker::snapshot();
    if let Ok(mut known) = KNOWN_WINDOWS.lock() {
        *known = windows.iter().map(|window| window.hwnd).collect();
    }
    let entries = dock_entries(&windows);
    grouppanel::update(&entries);
    // Which window is in front, and which ask for attention. While one of the dock's own
    // panels is in front (its menu), the app that was in front before stays marked.
    let front = unsafe { GetForegroundWindow() };
    let mut owner = 0u32;
    unsafe {
        GetWindowThreadProcessId(front, Some(&mut owner));
    }
    let front = if owner == std::process::id() { LAST_FRONT.load(Ordering::SeqCst) } else { front.0 as isize };
    LAST_FRONT.store(front, Ordering::SeqCst);
    let wanting = WANTING
        .lock()
        .map(|mut wanting| {
            wanting.retain(|window| *window != front && windows.iter().any(|known| known.hwnd == *window));
            wanting.clone()
        })
        .unwrap_or_default();
    mirrors::show_apps(&entries, front, &wanting);
    let shown = with_main(|ui| {
        let rebuilt = ui.show(entries)?;
        Ok::<bool, windows::core::Error>(ui.mark(Some(front), &wanting) || rebuilt)
    });
    match shown {
        Some(Ok(true)) => dump(),
        Some(Ok(false)) => {}
        Some(Err(e)) => log::error(&format!("dock contents could not be drawn: {e}")),
        // Busy: try again shortly.
        None => refresh_soon(),
    }
    // A window came forward or went: the app filling the screen may be another one now.
    if paint_on() {
        apply_paint();
    }
}

/// The app window that was last in front.
static LAST_FRONT: AtomicIsize = AtomicIsize::new(0);

/// For the test program: with HOTDOCK_DUMP set to a file, what the dock shows is written there.
fn dump() {
    let Some(path) = std::env::var_os("HOTDOCK_DUMP") else { return };
    let Some(layout) = with_main(|ui| ui.layout()) else { return };
    let list: Vec<serde_json::Value> = layout
        .iter()
        .map(|(target, x, mark)| match target {
            Target::Start => serde_json::json!({ "kind": "start", "name": "Start", "pinned": false, "windows": 0, "x": x }),
            Target::Search => serde_json::json!({ "kind": "search", "name": "Search", "pinned": false, "windows": 0, "x": x }),
            Target::App(Entry { group: Some(folder), windows, .. }) => {
                let open = grouppanel::shown_id() == Some(folder.id);
                let cells = if open { grouppanel::cells() } else { None };
                serde_json::json!({
                    "kind": "group", "id": folder.id, "name": folder.name, "pinned": true, "windows": windows.len(), "x": x, "mark": format!("{mark:?}"),
                    "apps": folder.apps.iter().map(|app| app.name.clone()).collect::<Vec<_>>(), "open": open,
                    "panel": cells.as_ref().map(|(place, _)| [place.left, place.top, place.right, place.bottom]),
                    "cells": cells.map(|(_, list)| list.into_iter().map(|(name, rect)| serde_json::json!({ "name": name, "rect": rect })).collect::<Vec<_>>())
                })
            }
            Target::App(e) => serde_json::json!({ "kind": "app", "name": e.name, "pinned": e.pinned, "windows": e.windows.len(), "x": x, "exe": e.exe, "appId": e.app_id, "mark": format!("{mark:?}") }),
            Target::Clock => {
                let face = with_main(|ui| ui.clock_face()).flatten().unwrap_or_default();
                serde_json::json!({ "kind": "clock", "name": "Clock", "pinned": false, "windows": 0, "x": x, "day": face.day, "date": face.date, "time": face.time })
            }
            Target::Desktop => serde_json::json!({ "kind": "desktop", "name": "Desktop", "pinned": false, "windows": 0, "x": x }),
            Target::Battery => {
                let power = with_main(|ui| ui.battery()).unwrap_or_default();
                serde_json::json!({
                    "kind": "battery", "name": "Battery", "pinned": false, "windows": 0, "x": x,
                    "percent": power.percent, "plugged": power.plugged, "charging": power.charging, "saver": power.saver,
                    "colour": with_main(|ui| ui.battery_colour()).unwrap_or("")
                })
            }
            Target::Tray => {
                let places = crate::traypanel::cells();
                let icons: Vec<serde_json::Value> = tray::listed()
                    .into_iter()
                    .map(|(serial, tip)| {
                        let rect = places.iter().find(|(shown, _)| *shown == serial).map(|(_, rect)| rect.to_vec());
                        serde_json::json!({ "tip": tip, "rect": rect })
                    })
                    .collect();
                serde_json::json!({ "kind": "tray", "name": "Tray", "pinned": false, "windows": 0, "x": x, "open": crate::traypanel::is_shown(), "icons": icons })
            }
            Target::Media => {
                let now = with_main(|ui| ui.media().cloned()).flatten();
                serde_json::json!({
                    "kind": "media", "name": "Media", "pinned": false, "windows": 0, "x": x,
                    "playing": now.as_ref().map(|now| now.playing), "title": now.as_ref().map(|now| now.title.clone()),
                    "artist": now.as_ref().map(|now| now.artist.clone()), "app": now.as_ref().map(|now| now.app.clone()),
                    "cover": now.as_ref().map(|now| now.cover.is_some()), "length": now.as_ref().map(|now| now.length),
                    "expanded": with_main(|ui| ui.media_expanded()).unwrap_or(false),
                    "sources": now.as_ref().map_or(0, |now| now.sources.len()),
                    "sourcesX": with_main(|ui| ui.media_sources_at()).flatten()
                })
            }
            Target::Claude => {
                use crate::claude::State;
                let state = with_main(|ui| ui.claude()).flatten();
                let (kind, usage) = match state {
                    None => ("off", None),
                    Some(State::Waiting) => ("waiting", None),
                    Some(State::Connecting) => ("connecting", None),
                    Some(State::Shown(usage)) => ("usage", Some(usage)),
                    Some(State::Expired) => ("expired", None),
                    Some(State::SignedOut) => ("signedOut", None),
                    Some(State::Failed(_)) => ("failed", None),
                };
                serde_json::json!({
                    "kind": "claude", "name": "Claude", "pinned": false, "windows": 0, "x": x, "state": kind,
                    "session": usage.map(|usage| usage.session.used), "weekly": usage.map(|usage| usage.weekly.used),
                    "resetsKnown": usage.map(|usage| usage.session.resets.is_some() && usage.weekly.resets.is_some()),
                    "expanded": with_main(|ui| ui.claude_expanded()).unwrap_or(false)
                })
            }
            Target::System => {
                let reading = with_main(|ui| ui.system().cloned()).flatten();
                serde_json::json!({
                    "kind": "system", "name": "System", "pinned": false, "windows": 0, "x": x,
                    "cpu": reading.as_ref().map(|reading| reading.cpu), "ram": reading.as_ref().map(|reading| reading.ram),
                    "gpu": reading.as_ref().and_then(|reading| reading.gpu),
                    "expanded": with_main(|ui| ui.system_expanded()).unwrap_or(false)
                })
            }
            Target::GitHub => {
                use crate::github::State;
                let state = with_main(|ui| ui.github().cloned()).flatten();
                let (kind, activity) = match &state {
                    None => ("off", None),
                    Some(State::NoKey) => ("noKey", None),
                    Some(State::Waiting) => ("waiting", None),
                    Some(State::Shown(activity)) => ("shown", Some(activity.clone())),
                    Some(State::Rejected) => ("rejected", None),
                    Some(State::Failed(_)) => ("failed", None),
                };
                serde_json::json!({
                    "kind": "github", "name": "GitHub", "pinned": false, "windows": 0, "x": x, "state": kind,
                    "today": activity.as_ref().map(|activity| activity.today), "week": activity.as_ref().map(|activity| activity.week),
                    "streak": activity.as_ref().map(|activity| activity.streak), "weeks": activity.as_ref().map(|activity| activity.weeks.len()),
                    "expanded": with_main(|ui| ui.github_expanded()).unwrap_or(false)
                })
            }
            Target::Status => {
                use crate::status::Network;
                let (network, sound) = with_main(|ui| ui.status().clone()).unwrap_or((Network::None, None));
                let (kind, internet, bars) = match network {
                    Network::None => ("none", false, 0),
                    Network::Wired { internet, .. } => ("wired", internet, 0),
                    Network::Wireless { internet, bars, .. } => ("wireless", internet, bars),
                };
                serde_json::json!({
                    "kind": "status", "name": "Status", "pinned": false, "windows": 0, "x": x,
                    "network": kind, "internet": internet, "bars": bars,
                    "volume": sound.map(|sound| (sound.level * 100.0).round()), "muted": sound.map(|sound| sound.muted)
                })
            }
        })
        .collect();
    // Where each cell is and how tall the tiles are, so pictures of them can be cut out.
    let mut list = list;
    if let Some((boxes, (top, height, radius))) = with_main(|ui| (ui.boxes(), ui.tile_shape())) {
        for (cell, (left, width)) in list.iter_mut().zip(boxes) {
            cell["left"] = serde_json::json!(left);
            cell["width"] = serde_json::json!(width);
            cell["top"] = serde_json::json!(top);
            cell["height"] = serde_json::json!(height);
            cell["radius"] = serde_json::json!(radius);
        }
    }
    let _ = std::fs::write(&path, serde_json::to_string_pretty(&list).unwrap_or_default());
    mirrors::dump(&std::path::Path::new(&path).with_file_name("mirrors.json"));
    // The widgets as placed, and their "−" while the dock is being edited.
    if let Some(placed) = with_main(|ui| ui.edit_layout()) {
        let widgets: Vec<serde_json::Value> = placed
            .into_iter()
            .map(|(id, left, width, badge)| serde_json::json!({ "id": id, "left": left, "width": width, "badge": badge.map(|(left, top, size)| [left, top, size]) }))
            .collect();
        let tiles = tiles_beside_apps();
        let edit = serde_json::json!({ "editing": EDITING.load(Ordering::SeqCst), "widgets": widgets, "tilesBesideApps": [tiles.0, tiles.1] });
        let _ = std::fs::write(std::path::Path::new(&path).with_file_name("edit.json"), serde_json::to_string_pretty(&edit).unwrap_or_default());
    }
}

/// A click on an app: open it, bring it to the front, or (if it is in front) minimize it.
fn activate(entry: &Entry) {
    unsafe {
        let Some(&first) = entry.windows.first() else {
            launch(&entry.launch);
            return;
        };
        let front = GetForegroundWindow();
        if entry.windows.contains(&(front.0 as isize)) {
            // Already in front: minimized, unless the Behaviour page says to leave it.
            if behaviour().minimize {
                let _ = PostMessageW(Some(front), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
            }
        } else {
            let window = HWND(first as _);
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
    }
}

/// Presses and releases keys together, as if typed: this is how the Windows Start menu
/// (Win) and Search (Win+S) are asked to open.
fn press(keys: &[VIRTUAL_KEY]) {
    let key = |key: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                ..Default::default()
            },
        },
    };
    let mut inputs: Vec<INPUT> = keys.iter().map(|k| key(*k, false)).collect();
    inputs.extend(keys.iter().rev().map(|k| key(*k, true)));
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn pointer(lparam: LPARAM) -> (i32, i32) {
    ((lparam.0 & 0xFFFF) as i16 as i32, ((lparam.0 >> 16) & 0xFFFF) as i16 as i32)
}

/// "TaskbarCreated": Explorer broadcasts it when it (re)starts.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// The message Windows sends about windows opening, closing, coming forward and flashing,
/// to those who ask for it.
static SHELL_HOOK: AtomicU32 = AtomicU32::new(0);
/// A window flashes (asks for attention); not among the constants Windows' headers name.
const HSHELL_FLASH: u32 = 0x8006;
const HSHELL_RUDEAPPACTIVATED: u32 = 0x8004;
/// The windows that asked for attention and have not been brought forward since.
static WANTING: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());
static CLEAN_EXIT_EVENT: AtomicIsize = AtomicIsize::new(0);
static APPBAR_REGISTERED: AtomicBool = AtomicBool::new(false);
static CLEANED_UP: AtomicBool = AtomicBool::new(false);
/// Windows is ending the session (sign out, restart, shut down).
static SESSION_ENDING: AtomicBool = AtomicBool::new(false);
/// "HotDock kapalı" on the Home page: the Windows taskbar is back and the dock is out of
/// sight, until the switch is turned on again or the settings window closes.
static STEPPED_ASIDE: AtomicBool = AtomicBool::new(false);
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
    if object == 0 && !CLEANED_UP.load(Ordering::SeqCst) && !STEPPED_ASIDE.load(Ordering::SeqCst) {
        if let Some(tray) = taskbar::as_tray(window) {
            taskbar::hide_again(tray, "show event");
            taskbar_unsettled();
            crate::tray::order_changed_now();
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

/// Takes the taskbar over and puts the dock in its place: at start, and when the Home
/// page's switch is turned on again.
fn step_in(window: HWND) -> Result<(), String> {
    taskbar::take_over()?;
    STEPPED_ASIDE.store(false, Ordering::SeqCst);
    unsafe {
        let _ = ShowWindow(window, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE);
    }
    watch_explorer();
    taskbar_unsettled();
    register_appbar(window);
    position(window);
    watch_paint(window);
    // The docks on the other screens.
    mirrors::sync();
    refresh();
    // A hiding mode starts looking now; the strip of the screen above already went with it.
    if hide_mode() != 0 {
        unsafe {
            SetTimer(Some(window), HIDE_TIMER, HIDE_CHECK_MS, None);
        }
        log::info(&format!("Hiding: {}.", ["off", "smart", "always"][hide_mode() as usize]));
    }
    // The notification area: from here on apps hand their icons to the dock.
    let mut place = RECT::default();
    unsafe {
        let _ = GetWindowRect(window, &mut place);
    }
    if tray::create(window, MESSAGE_TRAY_CHANGED, place) {
        unsafe {
            SetTimer(Some(window), TRAY_TIMER, 500, None);
        }
    }
    unsafe {
        SetTimer(Some(window), KEEP_HIDDEN_TIMER, 2000, None);
    }
    Ok(())
}

/// "HotDock kapalı": the Windows taskbar and its notification area come back, the dock and
/// the docks on other screens go out of sight and give their strips of the screen back.
/// The process stays (the settings window is open); closing that window ends HotDock.
fn step_aside(window: HWND) {
    if STEPPED_ASIDE.swap(true, Ordering::SeqCst) {
        return;
    }
    stop_watching_explorer();
    dismiss();
    crate::menu::hide();
    crate::traypanel::hide();
    grouppanel::hide();
    gap::set(None, false);
    unsafe {
        for timer in [KEEP_HIDDEN_TIMER, UNSETTLED_TIMER, PANEL_TIMER, TRAY_TIMER, HIDE_TIMER, REVEAL_TIMER, SHRINK_TIMER, PAINT_TIMER] {
            let _ = KillTimer(Some(window), timer);
        }
        if APPBAR_REGISTERED.swap(false, Ordering::SeqCst) {
            let mut data = appbar_data(window);
            tray::aside(|| SHAppBarMessage(ABM_REMOVE, &mut data));
        }
        mirrors::remove_all();
        let _ = ShowWindow(window, windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
    }
    panels::restore_moved();
    tray::close();
    taskbar::restore();
    log::info("HotDock stepped aside: the Windows taskbar is back.");
}

pub fn stepped_aside() -> bool {
    STEPPED_ASIDE.load(Ordering::SeqCst)
}

/// "Kur" on the Home page: this program is installed, and the installed copy takes over
/// from it (it starts, waits for this one to end, and shows its Home page).
pub fn install_now() {
    let installed = match crate::install::install() {
        Ok(installed) => installed,
        Err(e) => {
            log::warn(&format!("Install failed: {e}"));
            crate::settings_window::install_failed(&e);
            return;
        }
    };
    if crate::install::running_installed() {
        crate::settings_window::refresh();
        return;
    }
    match crate::process::spawn(&installed, &["--wait-for", &std::process::id().to_string(), "--show-home"]) {
        Ok((_, handle)) => {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(handle);
            }
            log::info("Install: the installed copy takes over.");
            quit();
        }
        Err(e) => {
            log::warn(&format!("Install: the installed copy could not be started: {e}"));
            crate::settings_window::install_failed(&e);
        }
    }
}

/// "Kaldır" on the Home page: the installation goes; if this is the installed copy, it
/// ends too (giving the taskbar back), and its folder goes once it has.
pub fn uninstall_now(keep_settings: bool) {
    let here = crate::install::running_installed();
    crate::install::uninstall(keep_settings);
    if here {
        quit();
    } else {
        crate::settings_window::refresh();
    }
}

/// Ends HotDock (as its menu's "HotDock'u kapat" does).
pub fn quit() {
    let window = DOCK_WINDOW.load(Ordering::SeqCst);
    if window != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(window as _));
        }
    }
}

pub fn run() -> i32 {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let at_sign_in = std::env::args().nth(1).is_some_and(|argument| argument == crate::startup::AUTOSTART);
    let Some(_singleton) = instance::claim() else {
        // Already running: ask that one to show its Home page and leave (not when Windows
        // starts this at sign-in: nobody asked for a window then).
        log::info("HotDock is already running; this start leaves it to that one.");
        // The installed copy runs and this is another (a newer download): it may take its place.
        let running = unsafe { windows::Win32::UI::WindowsAndMessaging::FindWindowW(WINDOW_CLASS, w!("HotDock")) }.ok().and_then(crate::tracker::program_of);
        if !at_sign_in && running.is_some_and(|running| crate::install::offer_update(std::path::Path::new(&running))) {
            return 0;
        }
        if !at_sign_in {
            instance::signal(instance::SHOW_HOME_EVENT);
        }
        return 0;
    };
    if instance::old_hotdock_runs() {
        log::warn("The earlier HotDock is running; not starting beside it.");
        return 3;
    }
    log::info(&format!("HotDock {} starting.", env!("CARGO_PKG_VERSION")));
    crate::startup::tidy();
    log::info(&format!("Start with Windows: {}.", crate::startup::describe()));
    // The test program's switch for the Claude tile holds for this run only: taken out of
    // the environment before the watchdog (and through it any later dock) is started.
    match std::env::var_os("HOTDOCK_CLAUDE") {
        Some(value) if value == "1" => CLAUDE_FOR_TEST.store(true, Ordering::SeqCst),
        Some(value) if value == "sample" => {
            CLAUDE_FOR_TEST.store(true, Ordering::SeqCst);
            CLAUDE_SAMPLE.store(true, Ordering::SeqCst);
        }
        Some(value) if value == "expired" => {
            CLAUDE_FOR_TEST.store(true, Ordering::SeqCst);
            CLAUDE_EXPIRED.store(true, Ordering::SeqCst);
        }
        _ => {}
    }
    std::env::remove_var("HOTDOCK_CLAUDE");
    // `HOTDOCK_GITHUB=sample`: the GitHub tile with a made-up calendar, no key, no network.
    if std::env::var_os("HOTDOCK_GITHUB").is_some_and(|value| value == "sample") {
        GITHUB_SAMPLE.store(true, Ordering::SeqCst);
    }
    std::env::remove_var("HOTDOCK_GITHUB");
    // `HOTDOCK_MEDIA=idle`: the test program's way to see the media tile with nothing
    // playing; for this run only, like the switch above.
    let media_idle = std::env::var_os("HOTDOCK_MEDIA").is_some_and(|value| value == "idle");
    // `HOTDOCK_MEDIA=sample:<title>|<artist>`: a made-up track that plays, for pictures.
    let media_sample = std::env::var("HOTDOCK_MEDIA").ok().and_then(|value| value.strip_prefix("sample:").map(str::to_owned));
    std::env::remove_var("HOTDOCK_MEDIA");

    // A crash inside the dock: put the taskbar back at once, then let the process die so
    // the watchdog restarts it.
    std::panic::set_hook(Box::new(|info| {
        log::error(&format!("panic: {info}"));
        taskbar::restore();
    }));

    // Left over from a run that ended badly and had no watchdog to clean up, or kept from
    // a session that Windows ended (see `taskbar::put_back_at_session_end`).
    if let Some(left) = journal::read() {
        if taskbar::restore() {
            if left.session_ended {
                log::info("The last session was ended by Windows; its taskbar setting was put back from the journal.");
            } else {
                log::warn("Restored the Windows taskbar from a journal left by an earlier run.");
            }
        }
    }

    let window = match create_window() {
        Ok(window) => window,
        Err(e) => {
            log::error(&format!("window could not be created: {e}"));
            return 1;
        }
    };
    // To hear when a window asks for attention.
    unsafe {
        let _ = RegisterShellHookWindow(window);
    }
    DOCK_WINDOW.store(window.0 as isize, Ordering::SeqCst);

    // Everything slow comes first, while the Windows taskbar is still in its place: set up
    // drawing, find the apps, load their icons. The switch itself is then a matter of
    // milliseconds. If drawing cannot be set up the bar stays empty, but the rest works.
    let (bar, dpi) = bar_rect();
    WINDOW_DPI.store(dpi, Ordering::SeqCst);
    WINDOW_WIDTH.store(bar.right - bar.left, Ordering::SeqCst);
    match Ui::new(window, create_tip_window(), dpi, bar.right - bar.left) {
        Ok(ui) => {
            crate::shadow::create(ui.gfx());
            crate::settings_window::init(ui.gfx());
            crate::menu::create(window, MESSAGE_MENU_CHOSEN, ui.gfx());
            crate::preview::create(window, MESSAGE_PREVIEW_LEFT, ui.gfx());
            crate::traypanel::create(ui.gfx(), tray_tip, tray_opened);
            grouppanel::create(ui.gfx());
            UI.with(|slot| *slot.borrow_mut() = Some(ui));
            // The network and the sound (COM is set up now, by the drawing).
            crate::status::start(window, MESSAGE_STATUS_CHANGED);
            crate::status::take_sample();
            with_ui(|ui| ui.set_status(crate::status::network(), crate::status::sound()));
            if let Some(sample) = &media_sample {
                let (title, artist) = sample.split_once('|').unwrap_or((sample.as_str(), ""));
                crate::media::show_sample(window, MESSAGE_MEDIA_CHANGED, title, artist);
            } else if !media_idle {
                crate::media::start(window, MESSAGE_MEDIA_CHANGED);
            }
            crate::system::start(window, MESSAGE_SYSTEM_CHANGED);
            let battery_sample = crate::battery::take_samples();
            PINS.with(|pins| *pins.borrow_mut() = load_pins());
            // A computer with a battery whose widget list was never changed: the battery joins
            // the dock, just before the notification area's arrow.
            if !battery_sample && crate::battery::read().percent.is_some() && PREFS.with(|prefs| !prefs.borrow().contains_key("widgets.dock")) {
                let mut ids: Vec<String> = widget_order().iter().map(|widget| widget.id()).collect();
                let at = ids.iter().position(|id| id == "tray").unwrap_or(ids.len());
                ids.insert(at, "battery".into());
                PREFS.with(|prefs| {
                    let mut prefs = prefs.borrow_mut();
                    prefs.insert("widgets.dock".into(), serde_json::json!(ids));
                    prefs.insert("widgets.sepModel".into(), serde_json::Value::Bool(true));
                });
                SAVE_PENDING.store(true, Ordering::SeqCst);
                unsafe {
                    SetTimer(Some(window), SAVE_TIMER, 500, None);
                }
                log::info("This computer has a battery: its tile joins the dock.");
            }
            with_ui(|ui| ui.set_battery(crate::battery::read()));
            // Windows tells this window when the power changes: plugged in or not, the
            // percentage, the energy saver.
            {
                use windows::Win32::System::Power::RegisterPowerSettingNotification;
                use windows::Win32::System::SystemServices::{GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING, GUID_POWER_SAVING_STATUS};
                use windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE;
                for setting in [GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING, GUID_POWER_SAVING_STATUS] {
                    let _ = unsafe { RegisterPowerSettingNotification(windows::Win32::Foundation::HANDLE(window.0), &setting, DEVICE_NOTIFY_WINDOW_HANDLE) };
                }
                unsafe {
                    SetTimer(Some(window), BATTERY_TIMER, 60_000, None);
                }
            }
            // Before the bar is first drawn, so that it comes up looking as set.
            apply_language();
            let look = look();
            if look != Look::default() {
                log::info(&format!("Dock look: {look:?}."));
            }
            with_ui(|ui| ui.set_look(look));
            with_ui(|ui| ui.set_widgets(widget_order()));
            if claude_on() {
                start_claude(window);
                let _ = with_ui(|ui| ui.set_claude(Some(crate::claude::state())));
            }
            if github_on() {
                apply_github(window);
            }
            refresh();
            watch_windows();
        }
        Err(e) => log::error(&format!("drawing could not be set up: {e}")),
    }

    // The watchdog first: from the moment the taskbar is touched, someone must be watching.
    match watchdog::start() {
        Ok(clean_exit) => CLEAN_EXIT_EVENT.store(clean_exit, Ordering::SeqCst),
        Err(e) => log::error(&format!("watchdog could not be started: {e}")),
    }
    if let Err(e) = step_in(window) {
        log::error(&format!("taskbar left alone: {e}"));
        watchdog::mark_clean_exit(CLEAN_EXIT_EVENT.load(Ordering::SeqCst));
        return 1;
    }
    unsafe {
        SetTimer(Some(window), CLOCK_TIMER, crate::clock::until_next_minute(), None);
    }
    instance::listen(instance::EXIT_EVENT, window, MESSAGE_EXIT);
    instance::listen(instance::SHOW_HOME_EVENT, window, MESSAGE_SHOW_HOME);
    log::info("Taskbar taken over; dock is up.");
    // Just installed (or updated): the Home page says so. So does the very first start
    // on a machine (unless Windows started it), where Install is the next step.
    let by_windows = std::env::args().any(|argument| argument == crate::startup::AUTOSTART);
    if std::env::args().any(|argument| argument == "--show-home") {
        crate::settings_window::open("home");
    } else if FIRST_RUN.load(Ordering::SeqCst) && !by_windows {
        log::info("First run: opening the Home page.");
        crate::settings_window::open("home");
    }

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
        SHELL_HOOK.store(RegisterWindowMessageW(w!("SHELLHOOK")), Ordering::SeqCst);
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
            // No surface of its own: the compositor draws straight to the screen, and whatever
            // is not drawn is transparent.
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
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
        .inspect(|window| {
            // Lets the glass brush see what is behind the window.
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(
                *window,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                &on as *const BOOL as *const c_void,
                std::mem::size_of::<BOOL>() as u32,
            );
        })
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

/// Where the bar goes: a strip along the bottom of the primary monitor. Also that monitor's scale.
fn bar_rect() -> (RECT, u32) {
    let (monitor, screen) = primary_monitor();
    let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
    unsafe {
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
    }
    let height = crate::ui::window_height(dpi_y, look());
    let rect = RECT {
        left: screen.left,
        top: screen.bottom - height,
        right: screen.right,
        bottom: screen.bottom,
    };
    (rect, dpi_y)
}

/// The height of the strip of the screen last asked for.
static LAST_STRIP: AtomicI32 = AtomicI32::new(0);

/// Puts the bar in its place and reserves that strip of the screen.
fn position(window: HWND) {
    if STEPPED_ASIDE.load(Ordering::SeqCst) {
        return;
    }
    if POSITIONING.swap(true, Ordering::SeqCst) {
        return;
    }
    let (mut rect, dpi_y) = bar_rect();
    let height = rect.bottom - rect.top;
    // Hiding, the dock keeps no strip of the screen.
    let reserved = if hide_mode() == 0 { height } else { 0 };
    if APPBAR_REGISTERED.load(Ordering::SeqCst) {
        let mut data = appbar_data(window);
        data.rc = rect;
        data.rc.top = data.rc.bottom - reserved;
        tray::aside(|| unsafe {
            SHAppBarMessage(ABM_QUERYPOS, &mut data);
            // Windows may move the strip up past another bar; keep our own height.
            data.rc.top = data.rc.bottom - reserved;
            SHAppBarMessage(ABM_SETPOS, &mut data);
        });
        rect.bottom = data.rc.bottom;
        rect.top = rect.bottom - height;
        let kept = LAST_STRIP.swap(reserved + 1, Ordering::SeqCst);
        if kept != 0 && kept != reserved + 1 {
            let mut work = RECT::default();
            unsafe {
                let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut RECT as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            }
            log::info(&format!("Screen strip for the dock: {reserved} pixels; the work area now ends at {}.", work.bottom));
        }
    }
    // The hidden notification area window stays over the whole bar; the dock's own window
    // is the strip along the edge while the bar is away.
    let bar_place = rect;
    if HIDDEN.load(Ordering::SeqCst) {
        rect.top = rect.bottom - (STRIP_DIP * dpi_y as i32 + 48) / 96;
    }
    // The place only: the bar was made topmost when it was created, and a full-screen window
    // (a game, the snipping tool) may have sent it behind, where it has to stay; Windows
    // sends a position change now and then even then.
    unsafe {
        let _ = SetWindowPos(
            window,
            None,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOZORDER,
        );
    }
    tray::place(bar_place);
    POSITIONING.store(false, Ordering::SeqCst);
    let (width, old_width) = (rect.right - rect.left, WINDOW_WIDTH.load(Ordering::SeqCst));
    let old_dpi = WINDOW_DPI.swap(dpi_y, Ordering::SeqCst);
    WINDOW_WIDTH.store(width, Ordering::SeqCst);
    if width != old_width || dpi_y != old_dpi {
        if let Some(Err(e)) = with_ui(|ui| ui.resize(dpi_y, width)) {
            log::error(&format!("dock contents could not be redrawn: {e}"));
        }
    }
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
        let _ = KillTimer(Some(window), PANEL_TIMER);
        let _ = KillTimer(Some(window), CLOCK_TIMER);
        let _ = KillTimer(Some(window), TRAY_TIMER);
        if APPBAR_REGISTERED.swap(false, Ordering::SeqCst) {
            let mut data = appbar_data(window);
            tray::aside(|| SHAppBarMessage(ABM_REMOVE, &mut data));
        }
        mirrors::remove_all();
    }
    save_if_pending(window);
    panels::restore_moved();
    crate::status::stop();
    crate::claude::stop();
    crate::system::stop();
    crate::github::stop();
    // Explorer's taskbar has every icon already; it simply gets them first again.
    crate::traypanel::hide();
    grouppanel::hide();
    gap::set(None, false);
    tray::close();
    // At the end of a session the taskbar was put back already, and its journal is kept
    // for the next sign-in on purpose.
    if !SESSION_ENDING.load(Ordering::SeqCst) {
        taskbar::restore();
    }
    watchdog::mark_clean_exit(CLEAN_EXIT_EVENT.load(Ordering::SeqCst));
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    crate::log::button("bar", message, lparam);
    // The bar never becomes the active window. Said outright, because otherwise a click on it
    // while one of HotDock's own windows is active (a group's panel) is swallowed whole: the
    // press never comes, only the release.
    if message == windows::Win32::UI::WindowsAndMessaging::WM_MOUSEACTIVATE {
        return LRESULT(windows::Win32::UI::WindowsAndMessaging::MA_NOACTIVATE as isize);
    }
    // Another screen's dock takes the pointer and its own timers like the main one; the
    // rest of what the main dock handles is the main dock's alone.
    if mirrors::is_mirror(window) {
        let handled = (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&message) || matches!(message, WM_MOUSELEAVE | WM_CAPTURECHANGED | WM_TIMER);
        if message == MESSAGE_APPBAR {
            if wparam.0 as u32 == ABN_POSCHANGED {
                mirrors::place_all();
                return LRESULT(0);
            }
        } else if !handled {
            return DefWindowProcW(window, message, wparam, lparam);
        }
    }
    let before = mirrors::CURRENT.with(|current| current.replace(window.0 as isize));
    let answer = dock_proc(window, message, wparam, lparam);
    mirrors::CURRENT.with(|current| current.set(before));
    answer
}

unsafe fn dock_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // While the bar is away the window is the strip along the screen's edge: the pointer
    // resting on it brings the bar back, and nothing else the mouse does counts.
    let away = if mirrors::is_mirror(window) { mirrors::hidden(window) } else { HIDDEN.load(Ordering::SeqCst) };
    if away && (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&message) {
        if message == WM_MOUSEMOVE && !REVEAL_PENDING.swap(true, Ordering::SeqCst) {
            SetTimer(Some(window), REVEAL_TIMER, REVEAL_AFTER_MS, None);
        }
        return LRESULT(0);
    }
    match message {
        WM_MOUSEMOVE => {
            if !TRACKING_POINTER.swap(true, Ordering::SeqCst) {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: window,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
            }
            let (x, y) = pointer(lparam);
            // With the button held on a widget that may be moved, moving a little lifts it.
            if wparam.0 & 0x0001 != 0 && !WIDGET_DRAGGING.load(Ordering::SeqCst) && !DRAGGING.load(Ordering::SeqCst) {
                // Pressed on a "−" and moved, it is a drag too (a separator's "−" covers
                // most of it); only a press and release on the same "−" takes it off.
                if let Some(crate::ui::EditHit::Widget(widget) | crate::ui::EditHit::Remove(widget)) = PRESSED_WIDGET.with(|pressed| pressed.get()) {
                    let from = PRESSED_AT.load(Ordering::SeqCst);
                    let slack = 6 * dpi_of(window) as i32 / 96;
                    if (x - from).abs() > slack {
                        match with_ui(|ui| ui.widget_drag_begin(widget, from)) {
                            Some(Ok(true)) => {
                                WIDGET_DRAGGING.store(true, Ordering::SeqCst);
                                PRESSED_CELL.store(-1, Ordering::SeqCst);
                                let _ = KillTimer(Some(window), TIP_TIMER);
                                dismiss();
                                log::info(&format!("Widget drag: {widget:?}."));
                            }
                            Some(Err(e)) => log::error(&format!("the widget could not be lifted: {e}")),
                            _ => {}
                        }
                    }
                }
            }
            if WIDGET_DRAGGING.load(Ordering::SeqCst) {
                if let Some(Err(e)) = with_ui(|ui| ui.widget_drag_move(x)) {
                    log::error(&format!("the dragged widget could not move: {e}"));
                }
                return LRESULT(0);
            }
            // With the button held on a pinned app, moving a little starts a drag.
            let pressed = PRESSED_CELL.load(Ordering::SeqCst);
            if wparam.0 & 0x0001 != 0 && pressed >= 0 && !DRAGGING.load(Ordering::SeqCst) {
                let from = PRESSED_AT.load(Ordering::SeqCst);
                let slack = 6 * dpi_of(window) as i32 / 96;
                if (x - from).abs() > slack && !behaviour().lock && with_ui(|ui| ui.drag_begin(pressed as usize, from)) == Some(true) {
                    DRAGGING.store(true, Ordering::SeqCst);
                    let _ = KillTimer(Some(window), TIP_TIMER);
                    SetTimer(Some(window), DRAG_HOLD_TIMER, DRAG_HOLD_MS, None);
                    log::info("Drag: an app lifted.");
                }
            }
            if DRAGGING.load(Ordering::SeqCst) {
                // Redrawn mid-drag, the bar has let the app go: so does the dock.
                if with_ui(|ui| ui.dragging()) == Some(false) {
                    log::info("Drag: lost, the bar was drawn again.");
                    DRAGGING.store(false, Ordering::SeqCst);
                    let _ = KillTimer(Some(window), DRAG_HOLD_TIMER);
                    return LRESULT(0);
                }
                with_ui(|ui| ui.drag_move(x));
                return LRESULT(0);
            }
            let moved = with_ui(|ui| {
                let over = ui.hit(x, y);
                if !ui.hover(over) {
                    return None;
                }
                Some((over, ui.tip_shown()))
            })
            .flatten();
            // The media tile's arrow lights up under the pointer.
            with_ui(|ui| {
                let on_arrow = ui.hovered().and_then(|index| ui.target(index).cloned()) == Some(Target::Media)
                    && ui.media_part(x) == MediaPart::Sources;
                ui.sources_hot(on_arrow);
            });
            // The media, Claude and system tiles widen under the pointer and narrow after it
            // left, each after the delay set for it on the Widgets page.
            if moved.is_some() {
                let over = with_ui(|ui| ui.hovered().and_then(|index| ui.target(index).cloned())).flatten();
                for (which, target, timer) in GROWING {
                    hover_tile(window, which, timer, over.as_ref() == Some(&target));
                }
            }
            let _ = KillTimer(Some(window), PREVIEW_CLOSE_TIMER);
            // Onto another cell: a label or preview that is up follows at once, otherwise it waits.
            match moved {
                Some((Some(index), label_up)) if label_up || crate::preview::is_shown() => {
                    let _ = KillTimer(Some(window), TIP_TIMER);
                    present(window, index);
                }
                Some((Some(_), _)) => {
                    SetTimer(Some(window), TIP_TIMER, behaviour().delay_ms.max(1), None);
                }
                Some((None, _)) => {
                    let _ = KillTimer(Some(window), TIP_TIMER);
                    dismiss();
                }
                None => {}
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == SAVE_TIMER => {
            save_if_pending(window);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == BATTERY_TIMER => {
            refresh_battery();
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_POWERBROADCAST => {
            // The test program's made-up battery moves to its next reading.
            if crate::battery::sampled() && wparam.0 as u32 == windows::Win32::UI::WindowsAndMessaging::PBT_APMPOWERSTATUSCHANGE {
                crate::battery::next_sample();
            }
            refresh_battery();
            LRESULT(1)
        }
        WM_TIMER if wparam.0 == PAINT_TIMER => {
            apply_paint();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == HIDE_TIMER => {
            hide_check(window);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == REVEAL_TIMER => {
            let _ = KillTimer(Some(window), REVEAL_TIMER);
            REVEAL_PENDING.store(false, Ordering::SeqCst);
            // Each dock comes back for the pointer on its own screen's edge.
            if mirrors::is_mirror(window) {
                if pointer_on_dock(window) {
                    mirrors::reveal(window);
                }
            } else if HIDDEN.load(Ordering::SeqCst) && pointer_on_dock(window) {
                reveal(window);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == SHRINK_TIMER => {
            let _ = KillTimer(Some(window), SHRINK_TIMER);
            if mirrors::is_mirror(window) {
                mirrors::shrink(window);
            } else if HIDDEN.load(Ordering::SeqCst) {
                position(window);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == LOOK_TIMER => {
            let _ = KillTimer(Some(window), LOOK_TIMER);
            apply_look(window);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == MEDIA_AWAY_TIMER => {
            let _ = KillTimer(Some(window), MEDIA_AWAY_TIMER);
            if crate::media::now().is_none() {
                match with_all(|ui| ui.set_media_away(true)) {
                    Some(Err(e)) => log::error(&format!("the media tile could not be taken off the bar: {e}")),
                    Some(Ok(())) => {
                        log::info("Nothing plays: the media tile is off the bar.");
                        dump();
                    }
                    // Busy just now: a moment later.
                    None => {
                        SetTimer(Some(window), MEDIA_AWAY_TIMER, 60, None);
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIP_TIMER => {
            let _ = KillTimer(Some(window), TIP_TIMER);
            if let Some(index) = with_ui(|ui| ui.hovered()).flatten() {
                present(window, index);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            TRACKING_POINTER.store(false, Ordering::SeqCst);
            for (which, _, timer) in GROWING {
                hover_tile(window, which, timer, false);
            }
            let _ = KillTimer(Some(window), TIP_TIMER);
            with_ui(|ui| {
                ui.hover(None);
                ui.hide_tip();
                ui.sources_hot(false);
            });
            // The pointer may be on its way up into the preview: give it a moment.
            SetTimer(Some(window), PREVIEW_CLOSE_TIMER, 250, None);
            LRESULT(0)
        }
        MESSAGE_MENU_CHOSEN => {
            if wparam.0 == crate::menu::CLOSED {
                // The media tile's arrow turns back up.
                with_ui(|ui| ui.sources_open(false));
            } else {
                menu_chosen(window, wparam.0);
            }
            LRESULT(0)
        }
        MESSAGE_PREVIEW_LEFT => {
            SetTimer(Some(window), PREVIEW_CLOSE_TIMER, 250, None);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == PREVIEW_CLOSE_TIMER => {
            let _ = KillTimer(Some(window), PREVIEW_CLOSE_TIMER);
            let mut on_dock = false;
            with_all(|ui| on_dock |= ui.hovered().is_some());
            if !on_dock && !crate::preview::pointer_inside() {
                crate::preview::hide();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let _ = KillTimer(Some(window), TIP_TIMER);
            dismiss();
            // The bar never comes to the front, so a click on it has to close the menu itself.
            MENU_AT_PRESS.store(crate::menu::is_shown(), Ordering::SeqCst);
            crate::menu::hide();
            TRAY_AT_PRESS.store(crate::traypanel::is_shown(), Ordering::SeqCst);
            crate::traypanel::hide();
            GROUP_AT_PRESS.store(grouppanel::shown_id().unwrap_or(0), Ordering::SeqCst);
            grouppanel::hide();
            PANEL_AT_PRESS.store(panels::open().map(|panel| panel as u32).unwrap_or(0), Ordering::SeqCst);
            let (x, y) = pointer(lparam);
            let cell = with_ui(|ui| ui.hit(x, y)).flatten();
            // For the test program: where each press landed.
            if std::env::var_os("HOTDOCK_DUMP").is_some() {
                log::info(&format!("Press on the bar at {x}, {y}: cell {cell:?}, a group's panel open: {}.", GROUP_AT_PRESS.load(Ordering::SeqCst) != 0));
            }
            PRESSED_CELL.store(cell.map(|index| index as i32).unwrap_or(-1), Ordering::SeqCst);
            PRESSED_AT.store(x, Ordering::SeqCst);
            // While the dock is being edited (or widgets may always be dragged): what among
            // the widgets the button went down on.
            let movable = EDITING.load(Ordering::SeqCst) || drag_always();
            let on_widget = if movable { with_ui(|ui| ui.edit_hit(x, y)).flatten() } else { None };
            PRESSED_WIDGET.with(|pressed| pressed.set(on_widget));
            // Keep getting the pointer if it leaves the bar while the button is held.
            SetCapture(window);
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            // Something else took the pointer mid-drag.
            if lparam.0 != window.0 as isize {
                if DRAGGING.load(Ordering::SeqCst) {
                    log::info("Drag: cut short, another window took the pointer.");
                }
                finish_drag();
                if WIDGET_DRAGGING.swap(false, Ordering::SeqCst) {
                    finish_widget_drag();
                }
            }
            LRESULT(0)
        }
        // The middle button opens one more window of an app, as on the Windows taskbar.
        WM_MBUTTONUP => {
            let (x, y) = pointer(lparam);
            let target = with_ui(|ui| ui.hit(x, y).and_then(|index| ui.target(index).cloned())).flatten();
            if let Some(Target::App(entry)) = target.filter(|target| !matches!(target, Target::App(entry) if entry.group.is_some())) {
                dismiss();
                match behaviour().middle {
                    0 => launch(&entry.launch),
                    // What each window's own close button does.
                    1 => {
                        for handle in &entry.windows {
                            let _ = PostMessageW(Some(HWND(*handle as _)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
                        }
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE if wparam.0 as u32 == windows::Win32::UI::WindowsAndMessaging::SPI_SETCLIENTAREAANIMATION.0 => {
            // Windows' "Animation effects" changed: so may the dock's motion.
            apply_look(window);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = pointer(lparam);
            let _ = KillTimer(Some(window), TIP_TIMER);
            crate::preview::hide();
            let found = with_ui(|ui| {
                ui.hide_tip();
                let index = ui.hit(x, y)?;
                Some((ui.target(index)?.clone(), ui.cell_centre(index)?))
            })
            .flatten();
            let (target, centre) = found.unzip();
            context_menu(window, target, centre);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let pressed = PRESSED_CELL.swap(-1, Ordering::SeqCst);
            let pressed_widget = PRESSED_WIDGET.with(|pressed| pressed.take());
            if WIDGET_DRAGGING.swap(false, Ordering::SeqCst) {
                let _ = ReleaseCapture();
                finish_widget_drag();
                return LRESULT(0);
            }
            if EDITING.load(Ordering::SeqCst) {
                let (x, y) = pointer(lparam);
                let now = with_ui(|ui| ui.edit_hit(x, y)).flatten();
                match pressed_widget {
                    // A press and a release on the same "−".
                    Some(crate::ui::EditHit::Remove(widget)) => {
                        let _ = ReleaseCapture();
                        if now == pressed_widget {
                            remove_widget(widget);
                        }
                        return LRESULT(0);
                    }
                    // A click on a widget while editing does not use it: the Widgets page
                    // shows its settings instead.
                    Some(crate::ui::EditHit::Widget(widget)) => {
                        let _ = ReleaseCapture();
                        if now == pressed_widget {
                            crate::settings_window::select_widget(&widget.id());
                        }
                        return LRESULT(0);
                    }
                    None => {}
                }
            }
            if DRAGGING.load(Ordering::SeqCst) {
                finish_drag();
                let _ = ReleaseCapture();
                return LRESULT(0);
            }
            let _ = ReleaseCapture();
            let (x, y) = pointer(lparam);
            // A click is a press and a release on the same cell.
            if with_ui(|ui| ui.hit(x, y)).flatten().map(|index| index as i32) != Some(pressed) {
                return LRESULT(0);
            }
            // Decide inside, act outside: starting or switching apps can send this window messages.
            let clicked = with_ui(|ui| ui.hit(x, y).and_then(|index| ui.target(index).cloned())).flatten();
            match clicked {
                Some(Target::Start) => toggle(Panel::Start),
                Some(Target::Search) => toggle(Panel::Search),
                Some(Target::Clock) => toggle(Panel::Calendar),
                Some(Target::Status) => toggle(Panel::QuickSettings),
                Some(Target::Media) => media_click(x),
                // Run out or missing sign-in: open Claude Code, which renews it (the tile says
                // "Open Claude Code"); otherwise ask again.
                Some(Target::Claude) => match crate::claude::state() {
                    crate::claude::State::Expired | crate::claude::State::SignedOut => crate::claude::open_claude_code(),
                    _ => crate::claude::again(),
                },
                Some(Target::System) => launch("taskmgr.exe"),
                // As Windows' own sliver does: Win+D shows the desktop, again brings the
                // windows back.
                Some(Target::Desktop) => {
                    log::info("Show desktop (Win+D).");
                    press(&[VK_LWIN, VK_D]);
                }
                // Windows' power and battery settings (power and sleep without a battery).
                Some(Target::Battery) => {
                    let page = if crate::battery::read().percent.is_some() { "ms-settings:batterysaver" } else { "ms-settings:powersleep" };
                    log::info(&format!("Battery: opening {page}."));
                    if std::env::var_os("HOTDOCK_DUMP").is_none() {
                        launch(page);
                    }
                }
                // Without a key (or with one GitHub refused): where the key goes.
                Some(Target::GitHub) => match crate::github::state() {
                    crate::github::State::NoKey | crate::github::State::Rejected => crate::settings_window::open("widgets-dock"),
                    _ => crate::github::again(),
                },
                // A click on the arrow while its panel was open closed it; that is all.
                Some(Target::Tray) => {
                    let centre = with_ui(|ui| ui.hit(x, y).and_then(|index| ui.cell_centre(index))).flatten();
                    if let (Some(centre), false) = (centre, TRAY_AT_PRESS.load(Ordering::SeqCst)) {
                        open_tray(window, centre);
                    }
                }
                // A group: its panel opens (a click while it was open only closed it).
                Some(Target::App(Entry { group: Some(folder), .. })) => {
                    let found = with_ui(|ui| Some((ui.hit(x, y).and_then(|index| ui.cell_centre(index))?, ui.icon_size()))).flatten();
                    if let (Some((centre, icon)), true) = (found, GROUP_AT_PRESS.load(Ordering::SeqCst) != folder.id) {
                        let mut dock = RECT::default();
                        let _ = GetWindowRect(window, &mut dock);
                        let panel = crate::panels::open();
                        grouppanel::show(folder, dock.left + centre, dock.top, dpi_of(window), icon, false);
                        make_way(panel);
                    }
                }
                Some(Target::App(entry)) => {
                    click_app(&entry);
                    refresh_soon();
                }
                None => {}
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == DRAG_HOLD_TIMER => {
            if !DRAGGING.load(Ordering::SeqCst) {
                let _ = KillTimer(Some(window), DRAG_HOLD_TIMER);
            } else if with_ui(|ui| ui.drag_tick()) == Some(true) {
                log::info("Drag: resting on an app; letting go here makes a group.");
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == REFRESH_TIMER => {
            let _ = KillTimer(Some(window), REFRESH_TIMER);
            refresh();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == KEEP_HIDDEN_TIMER && STEPPED_ASIDE.load(Ordering::SeqCst) => {
            let _ = KillTimer(Some(window), KEEP_HIDDEN_TIMER);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == KEEP_HIDDEN_TIMER => {
            taskbar::keep_hidden();
            tray::prune();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == MEDIA_TIMER || wparam.0 == CLAUDE_TIMER || wparam.0 == SYSTEM_TIMER || wparam.0 == GITHUB_TIMER => {
            let _ = KillTimer(Some(window), wparam.0);
            let Some((which, target, _)) = GROWING.into_iter().find(|(_, _, timer)| *timer == wparam.0) else { return LRESULT(0) };
            // As the pointer is now: on the tile it widens (if it may), off it it narrows.
            let on_it = with_ui(|ui| ui.hovered().and_then(|index| ui.target(index).cloned()) == Some(target)) == Some(true);
            settle_tile(which, on_it && hover_of(which).0);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TRAY_TIMER => {
            tray::keep_first();
            LRESULT(0)
        }
        MESSAGE_SYSTEM_CHANGED => {
            crate::system::acknowledge();
            if let Some(Err(e)) = with_all(|ui| ui.set_system(crate::system::reading())) {
                log::error(&format!("the system tile could not be drawn: {e}"));
            }
            dump();
            LRESULT(0)
        }
        MESSAGE_CLAUDE_CHANGED => {
            crate::claude::acknowledge();
            if claude_on() {
                if let Some(Err(e)) = with_all(|ui| ui.set_claude(Some(crate::claude::state()))) {
                    log::error(&format!("the Claude tile could not be drawn: {e}"));
                }
                dump();
            }
            LRESULT(0)
        }
        MESSAGE_GITHUB_CHANGED => {
            crate::github::acknowledge();
            if github_on() {
                let state = crate::github::state();
                if let Some(Err(e)) = with_all(|ui| ui.set_github(Some(state.clone()))) {
                    log::error(&format!("the GitHub tile could not be drawn: {e}"));
                }
                dump();
            }
            crate::settings_window::refresh();
            LRESULT(0)
        }
        MESSAGE_MEDIA_CHANGED => {
            crate::media::acknowledge();
            let now = crate::media::now();
            if let Some(Err(e)) = with_all(|ui| ui.set_media(now.clone())) {
                log::error(&format!("the media tile could not be drawn: {e}"));
            }
            watch_media_away(window);
            dump();
            LRESULT(0)
        }
        MESSAGE_STATUS_CHANGED => {
            crate::status::acknowledge();
            let (network, sound) = (crate::status::network(), crate::status::sound());
            if let Some(Ok(true)) = with_all(|ui| ui.set_status(network.clone(), sound)) {
                dump();
            }
            LRESULT(0)
        }
        // The wheel over the network and sound tile sets the volume, 2 percent a notch.
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as f32 / 120.0;
            let (x, y) = pointer(lparam);
            let mut dock = RECT::default();
            let _ = GetWindowRect(window, &mut dock);
            let over = with_ui(|ui| ui.hit(x - dock.left, y - dock.top).and_then(|index| ui.target(index).cloned())).flatten();
            if over == Some(Target::Status) {
                crate::status::change_volume(notches * 0.02);
            }
            LRESULT(0)
        }
        MESSAGE_TRAY_CHANGED => {
            tray::acknowledge();
            if crate::traypanel::is_shown() {
                crate::traypanel::refresh(tray::shown(crate::traypanel::icon_size(WINDOW_DPI.load(Ordering::SeqCst))));
            }
            dump();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == CLOCK_TIMER => {
            if let Some(Ok(true)) = with_all(|ui| ui.tick()) {
                dump();
            }
            if let Some(Err(e)) = with_all(|ui| ui.claude_tick()) {
                log::error(&format!("the Claude tile could not be drawn: {e}"));
            }
            SetTimer(Some(window), CLOCK_TIMER, crate::clock::until_next_minute(), None);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == PANEL_TIMER => {
            let fast = GetTickCount64() < PANEL_FAST_UNTIL.load(Ordering::SeqCst);
            let open = !CLEANED_UP.load(Ordering::SeqCst) && place_panels(window);
            if !open && !fast {
                let _ = KillTimer(Some(window), PANEL_TIMER);
            } else if !fast {
                SetTimer(Some(window), PANEL_TIMER, 250, None);
            }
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
                ABN_FULLSCREENAPP if !behaviour().fullscreen => {
                    log::info("A full-screen window opened or closed; the bar stays where it is (turned off on the Behaviour page).");
                }
                ABN_FULLSCREENAPP => {
                    let full = lparam.0 != 0;
                    let order = if full { HWND_BOTTOM } else { HWND_TOPMOST };
                    let _ = SetWindowPos(window, Some(order), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    log::info(if full { "A full-screen window opened: the bar steps behind." } else { "The full-screen window closed: the bar comes back on top." });
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            position(window);
            // A screen came or went: the docks on the other screens follow.
            mirrors::sync();
            refresh_soon();
            LRESULT(0)
        }
        MESSAGE_EXIT => {
            log::info("Exit requested by signal.");
            let _ = DestroyWindow(window);
            LRESULT(0)
        }
        MESSAGE_EDITING => {
            apply_editing();
            LRESULT(0)
        }
        MESSAGE_SHOW_HOME => {
            log::info("Home page requested by a second start.");
            crate::settings_window::open("home");
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                // Windows may end this process at any moment now, and some of what the dock
                // does on its way out can be slow while everything is closing. The taskbar
                // goes back first: the hidden stand-in window goes (so the taskbar's own
                // messages reach Explorer directly), the setting is returned, and the
                // watchdog is told that all is well, so it neither restores nor restarts.
                log::info("Windows is ending the session.");
                SESSION_ENDING.store(true, Ordering::SeqCst);
                crate::tray::close();
                taskbar::put_back_at_session_end();
                watchdog::mark_clean_exit(CLEAN_EXIT_EVENT.load(Ordering::SeqCst));
                clean_up(window);
                log::info("Session end: dock closed.");
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(window);
            LRESULT(0)
        }
        WM_DESTROY => {
            crate::settings_window::close();
            clean_up(window);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => {
            let created = TASKBAR_CREATED.load(Ordering::SeqCst);
            if created != 0 && message == created && STEPPED_ASIDE.load(Ordering::SeqCst) {
                // Explorer restarted while HotDock stands aside: its taskbar is the one in use.
                return LRESULT(0);
            }
            if created != 0 && message == created {
                // Explorer restarted: its new taskbar is visible and our registration is gone.
                log::info("Explorer restarted; taking the taskbar over again.");
                taskbar::apply();
                watch_explorer();
                taskbar_unsettled();
                register_appbar(window);
                position(window);
                // Its new taskbar window came in ahead of the dock's; the apps gave their
                // icons to it, so they are asked once more.
                tray::come_first();
                tray::announce();
                return LRESULT(0);
            }
            let shell = SHELL_HOOK.load(Ordering::SeqCst);
            if shell != 0 && message == shell {
                let about = lparam.0;
                if let Ok(mut wanting) = WANTING.lock() {
                    match wparam.0 as u32 {
                        HSHELL_FLASH => {
                            if !wanting.contains(&about) && GetForegroundWindow().0 as isize != about {
                                wanting.push(about);
                            }
                        }
                        HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED | HSHELL_WINDOWDESTROYED => wanting.retain(|window| *window != about),
                        _ => {}
                    }
                }
                refresh_soon();
                return LRESULT(0);
            }
            DefWindowProcW(window, message, wparam, lparam)
        }
    }
}
