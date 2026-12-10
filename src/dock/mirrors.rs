//! The dock on the other screens (the Screens page): a copy of the bar along the bottom of
//! every other screen it is on for. Each copy is a window of its own with its own drawing,
//! and keeps its own strip of that screen; what is on it (the apps, the tiles, the look)
//! follows the main dock, and its clicks do what the main dock's do. In a hiding mode each
//! copy hides and comes back on its own: for the pointer on its own screen's edge, and
//! (smart hiding) for the windows on its own screen.

use std::cell::Cell;

use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, MonitorFromWindow, HDC, MONITOR_DEFAULTTONEAREST};

use super::*;

pub(super) struct Mirror {
    pub(super) window: HWND,
    tip: Option<HWND>,
    pub(super) ui: Ui,
    pub(super) monitor: HMONITOR,
    screen: RECT,
    dpi: u32,
    width: i32,
    appbar: bool,
    /// Slid out of sight (its window is the strip along the screen's edge), and since when
    /// nothing has kept it up (0: something does).
    hidden: bool,
    unneeded_since: u64,
}

thread_local! {
    pub(super) static MIRRORS: RefCell<Vec<Mirror>> = const { RefCell::new(Vec::new()) };
    /// The dock window the message being handled is for (0: the main one), so that
    /// `with_ui` reaches the bar the pointer is on.
    pub(super) static CURRENT: Cell<isize> = const { Cell::new(0) };
}

pub(super) const MIRROR_CLASS: PCWSTR = w!("HotDockMirror");

/// Whether a window that reaches the dock's window procedure is one of the copies: every
/// window there but the main one, once that exists.
pub(super) fn is_mirror(window: HWND) -> bool {
    let main = DOCK_WINDOW.load(Ordering::SeqCst);
    main != 0 && window.0 as isize != main
}

/// Runs `action` on every copy, unless they are busy (a message arrived in the middle of
/// changing them).
pub(super) fn each(mut action: impl FnMut(&mut Mirror)) {
    MIRRORS.with(|mirrors| {
        if let Ok(mut mirrors) = mirrors.try_borrow_mut() {
            for mirror in mirrors.iter_mut() {
                action(mirror);
            }
        }
    });
}

/// Runs `action` on the copy whose window this is.
pub(super) fn with<T>(window: isize, action: impl FnOnce(&mut Ui) -> T) -> Option<T> {
    MIRRORS.with(|mirrors| {
        let mut mirrors = mirrors.try_borrow_mut().ok()?;
        mirrors.iter_mut().find(|mirror| mirror.window.0 as isize == window).map(|mirror| action(&mut mirror.ui))
    })
}

/// The copies' tiles: those of the main dock, or none ("Widgets on other screens" off).
fn widgets() -> Vec<Widget> {
    let all = PREFS.with(|prefs| prefs.borrow().get("screens.widgets").and_then(|on| on.as_bool()).unwrap_or(true));
    if all {
        widget_order()
    } else {
        vec![Widget::Apps]
    }
}

/// Whether a copy shows only the apps that have a window on its screen (pinned apps
/// always), rather than all.
fn own_apps_only() -> bool {
    PREFS.with(|prefs| prefs.borrow().get("screens.apps").and_then(|apps| apps.as_u64()) == Some(1))
}

/// Every screen but the main one: its handle and where it is.
fn other_screens() -> Vec<(HMONITOR, RECT)> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, found: LPARAM) -> BOOL {
        let found = unsafe { &mut *(found.0 as *mut Vec<(HMONITOR, RECT)>) };
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() && info.dwFlags & 1 == 0 {
            found.push((monitor, info.rcMonitor));
        }
        BOOL(1)
    }
    let mut found: Vec<(HMONITOR, RECT)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut found as *mut _ as isize));
    }
    found
}

/// Whether the dock is on for this screen: as the Screens page set it, or (not set yet)
/// as it says for new screens.
fn wanted(screen: &RECT) -> bool {
    PREFS.with(|prefs| {
        let prefs = prefs.borrow();
        let key = format!("screens.dock.{}_{}", screen.left, screen.top);
        let new_screens = prefs.get("screens.newScreens").and_then(|on| on.as_bool()).unwrap_or(true);
        prefs.get(&key).and_then(|on| on.as_bool()).unwrap_or(new_screens)
    })
}

/// Brings the copies in line with the screens and the Screens page: a copy for every other
/// screen the dock is on for, none for the rest.
pub(super) fn sync() {
    // HotDock stands aside: no docks anywhere.
    if STEPPED_ASIDE.load(Ordering::SeqCst) {
        remove_all();
        return;
    }
    let screens: Vec<(HMONITOR, RECT)> = other_screens().into_iter().filter(|(_, screen)| wanted(screen)).collect();
    let mut gone = Vec::new();
    MIRRORS.with(|mirrors| {
        let Ok(mut mirrors) = mirrors.try_borrow_mut() else { return };
        mirrors.retain(|mirror| {
            let keep = screens.iter().any(|(monitor, screen)| *monitor == mirror.monitor && *screen == mirror.screen);
            if !keep {
                gone.push((mirror.window, mirror.tip, mirror.appbar));
            }
            keep
        });
    });
    for (window, tip, appbar) in gone {
        remove(window, tip, appbar);
    }
    let have: Vec<HMONITOR> = {
        let mut have = Vec::new();
        each(|mirror| have.push(mirror.monitor));
        have
    };
    for (monitor, screen) in screens {
        if have.contains(&monitor) {
            continue;
        }
        match create(monitor, screen) {
            Some(mirror) => {
                log::info(&format!("Dock on another screen: [{}, {}, {}, {}].", screen.left, screen.top, screen.right, screen.bottom));
                MIRRORS.with(|mirrors| {
                    if let Ok(mut mirrors) = mirrors.try_borrow_mut() {
                        mirrors.push(mirror);
                    }
                });
            }
            None => log::warn("A dock for another screen could not be made."),
        }
    }
    place_all();
    paint_all();
}

/// Makes the window and the drawing of a copy, filled as the main dock is now.
fn create(monitor: HMONITOR, screen: RECT) -> Option<Mirror> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: MIRROR_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
            MIRROR_CLASS,
            w!("HotDock"),
            WS_POPUP,
            screen.left,
            screen.bottom - 1,
            screen.right - screen.left,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        let on = BOOL(1);
        let _ = DwmSetWindowAttribute(window, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const BOOL as *const c_void, std::mem::size_of::<BOOL>() as u32);
        let (mut dpi, mut dpi_y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let width = screen.right - screen.left;
        let tip = create_tip_window();
        let Some((main, away)) = with_main(|ui| (ui.gfx().clone(), ui.media_away())) else {
            let _ = DestroyWindow(window);
            if let Some(tip) = tip {
                let _ = DestroyWindow(tip);
            }
            return None;
        };
        let mut ui = match Ui::beside(&main, window, tip, dpi_y, width) {
            Ok(ui) => ui,
            Err(e) => {
                log::error(&format!("drawing for another screen could not be set up: {e}"));
                let _ = DestroyWindow(window);
                if let Some(tip) = tip {
                    let _ = DestroyWindow(tip);
                }
                return None;
            }
        };
        let _ = ui.set_look(look());
        let _ = ui.set_widgets(widgets());
        let _ = ui.set_status(crate::status::network(), crate::status::sound());
        let _ = ui.set_media(crate::media::now());
        let _ = ui.set_media_away(away);
        let _ = ui.set_system(crate::system::reading());
        let _ = ui.set_battery(crate::battery::read());
        if claude_on() {
            let _ = ui.set_claude(Some(crate::claude::state()));
        }
        if github_on() {
            let _ = ui.set_github(Some(crate::github::state()));
        }
        // Filled at once, as the main dock is; `refresh` keeps it so.
        let entries = dock_entries(&tracker::snapshot());
        let entries = if own_apps_only() { on_screen(entries, monitor) } else { entries };
        let _ = ui.show(entries);
        let mut data = appbar_data(window);
        let appbar = tray::aside(|| SHAppBarMessage(ABM_NEW, &mut data)) != 0;
        if !appbar {
            log::warn("Windows refused the screen-space registration of a dock on another screen.");
        }
        Some(Mirror { window, tip, ui, monitor, screen, dpi: dpi_y, width, appbar, hidden: false, unneeded_since: 0 })
    }
}

fn remove(window: HWND, tip: Option<HWND>, appbar: bool) {
    unsafe {
        if appbar {
            let mut data = appbar_data(window);
            tray::aside(|| SHAppBarMessage(ABM_REMOVE, &mut data));
        }
        let _ = DestroyWindow(window);
        if let Some(tip) = tip {
            let _ = DestroyWindow(tip);
        }
    }
    log::info("Dock on another screen removed.");
}

/// Takes every copy down, giving their strips of the screens back.
pub(super) fn remove_all() {
    let all = MIRRORS.with(|mirrors| mirrors.try_borrow_mut().map(|mut mirrors| std::mem::take(&mut *mirrors)).unwrap_or_default());
    for mirror in all {
        remove(mirror.window, mirror.tip, mirror.appbar);
    }
}

/// Puts every copy in its place along the bottom of its screen, keeping that strip of the
/// screen (none while a hiding mode is on), as the main dock does with its own.
pub(super) fn place_all() {
    each(place);
}

fn place(mirror: &mut Mirror) {
    let height = crate::ui::window_height(mirror.dpi, look());
    let reserved = if hide_mode() == 0 { height } else { 0 };
    let screen = mirror.screen;
    let mut rect = RECT { left: screen.left, top: screen.bottom - height, right: screen.right, bottom: screen.bottom };
    if mirror.appbar {
        let mut data = appbar_data(mirror.window);
        data.rc = rect;
        data.rc.top = data.rc.bottom - reserved;
        tray::aside(|| unsafe {
            SHAppBarMessage(ABM_QUERYPOS, &mut data);
            data.rc.top = data.rc.bottom - reserved;
            SHAppBarMessage(ABM_SETPOS, &mut data);
        });
        rect.bottom = data.rc.bottom;
        rect.top = rect.bottom - height;
    }
    if mirror.hidden {
        rect.top = rect.bottom - (STRIP_DIP * mirror.dpi as i32 + 48) / 96;
    }
    unsafe {
        let _ = SetWindowPos(mirror.window, None, rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top, SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOZORDER);
    }
    let width = rect.right - rect.left;
    if width != mirror.width {
        mirror.width = width;
        if let Err(e) = mirror.ui.resize(mirror.dpi, width) {
            log::error(&format!("a dock on another screen could not be redrawn: {e}"));
        }
    }
}

/// Only the apps with a window on this screen, and pinned apps (without the windows they
/// have elsewhere).
fn on_screen(entries: Vec<Entry>, monitor: HMONITOR) -> Vec<Entry> {
    entries
        .into_iter()
        .filter_map(|mut entry| {
            entry.windows.retain(|window| unsafe { MonitorFromWindow(HWND(*window as _), MONITOR_DEFAULTTONEAREST) } == monitor);
            (entry.pinned || !entry.windows.is_empty()).then_some(entry)
        })
        .collect()
}

/// The apps changed (or which is in front): every copy shows them too.
pub(super) fn show_apps(entries: &[Entry], front: isize, wanting: &[isize]) {
    let own = own_apps_only();
    each(|mirror| {
        let entries = if own { on_screen(entries.to_vec(), mirror.monitor) } else { entries.to_vec() };
        let shown = mirror.ui.show(entries).map(|_| mirror.ui.mark(Some(front), wanting));
        if let Err(e) = shown {
            log::error(&format!("a dock on another screen could not be drawn: {e}"));
        }
    });
}

/// The look or the order of the tiles changed.
pub(super) fn restyle() {
    let (look, widgets) = (look(), widgets());
    each(|mirror| {
        let looked = mirror.ui.set_look(look).and_then(|_| mirror.ui.set_widgets(widgets.clone()));
        if let Err(e) = looked {
            log::error(&format!("a dock on another screen could not be drawn: {e}"));
        }
    });
    place_all();
}

/// Each copy takes on the colours of the app filling its own screen.
pub(super) fn paint_all() {
    each(|mirror| {
        let paint = wanted_paint(mirror.monitor);
        if let Err(e) = mirror.ui.set_paint(paint) {
            log::error(&format!("a dock on another screen could not take on app colours: {e}"));
        }
    });
}

/// Whether the copy whose window this is has slid out of sight.
pub(super) fn hidden(window: HWND) -> bool {
    let mut hidden = false;
    each(|mirror| {
        if mirror.window == window {
            hidden = mirror.hidden;
        }
    });
    hidden
}

/// Every quarter second while a hiding mode is on, for each copy on its own: it stays up
/// while the pointer is on it, while `kept` (a menu, a panel, a drag), and with smart
/// hiding while no window on its screen reaches its bar; otherwise it goes after a moment.
pub(super) fn hide_check(mode: u64, kept: bool, now: u64) {
    each(|mirror| {
        let needed = kept || (!mirror.hidden && pointer_on_dock(mirror.window)) || (mode == 1 && !window_on(bar_of(mirror)));
        if mirror.hidden {
            if needed {
                come_back(mirror);
            }
            return;
        }
        if needed {
            mirror.unneeded_since = 0;
        } else if mirror.unneeded_since == 0 {
            mirror.unneeded_since = now;
        } else if now.saturating_sub(mirror.unneeded_since) >= HIDE_AFTER_MS {
            go_away(mirror);
        }
    });
}

/// Where a copy's bar is (or would be, while it is away) on its screen.
fn bar_of(mirror: &Mirror) -> RECT {
    let height = crate::ui::window_height(mirror.dpi, look());
    let (left, right) = mirror.ui.pill_span();
    let screen = mirror.screen;
    RECT { left: screen.left + left as i32, top: screen.bottom - height, right: screen.left + right as i32, bottom: screen.bottom }
}

fn go_away(mirror: &mut Mirror) {
    mirror.hidden = true;
    mirror.unneeded_since = 0;
    mirror.ui.hover(None);
    if let Err(e) = mirror.ui.sink(true) {
        log::error(&format!("a dock on another screen could not slide away: {e}"));
    }
    unsafe {
        SetTimer(Some(mirror.window), SHRINK_TIMER, crate::ui::SINK_MOTION.as_millis() as u32 + 30, None);
    }
    log::info("Dock on another screen hidden.");
}

fn come_back(mirror: &mut Mirror) {
    mirror.hidden = false;
    mirror.unneeded_since = 0;
    unsafe {
        let _ = KillTimer(Some(mirror.window), SHRINK_TIMER);
        let _ = KillTimer(Some(mirror.window), REVEAL_TIMER);
    }
    // The window first (its contents are still below its edge), then they slide up.
    place(mirror);
    if let Err(e) = mirror.ui.sink(false) {
        log::error(&format!("a dock on another screen could not slide back: {e}"));
    }
    log::info("Dock on another screen shown.");
}

/// The copy whose window this is slid away a moment ago: its window becomes the strip.
pub(super) fn shrink(window: HWND) {
    each(|mirror| {
        if mirror.window == window && mirror.hidden {
            place(mirror);
        }
    });
}

/// The pointer rests on the strip of the copy whose window this is: it comes back.
pub(super) fn reveal(window: HWND) {
    each(|mirror| {
        if mirror.window == window && mirror.hidden {
            come_back(mirror);
        }
    });
}

/// Hiding turned off: every copy comes back.
pub(super) fn reveal_all() {
    each(|mirror| {
        if mirror.hidden {
            come_back(mirror);
        }
    });
}

/// For the test program: where the copies are and what they show.
pub(super) fn dump(path: &std::path::Path) {
    let mut list = Vec::new();
    each(|mirror| {
        let mut rect = RECT::default();
        unsafe {
            let _ = GetWindowRect(mirror.window, &mut rect);
        }
        let cells: Vec<serde_json::Value> = mirror
            .ui
            .layout()
            .iter()
            .map(|(target, x, _)| {
                let kind = match target {
                    Target::Start => "start",
                    Target::Search => "search",
                    Target::App(entry) if entry.group.is_some() => "group",
                    Target::App(_) => "app",
                    Target::Clock => "clock",
                    Target::Tray => "tray",
                    Target::Desktop => "desktop",
                    Target::Battery => "battery",
                    Target::Status => "status",
                    Target::Media => "media",
                    Target::Claude => "claude",
                    Target::System => "system",
                    Target::GitHub => "github",
                };
                serde_json::json!({ "kind": kind, "x": x })
            })
            .collect();
        let screen = mirror.screen;
        list.push(serde_json::json!({
            "screen": [screen.left, screen.top, screen.right, screen.bottom],
            "window": [rect.left, rect.top, rect.right, rect.bottom],
            "dpi": mirror.dpi,
            "cells": cells,
        }));
    });
    let _ = std::fs::write(path, serde_json::to_string_pretty(&list).unwrap_or_default());
}
