//! hdtest: starts HotDock, ends it in every way that matters and checks that the Windows
//! taskbar always comes back. Writes `report.json` into the folder given as its argument.
//!
//! The scenes: start; a second start; three abrupt ends (the watchdog must restore the
//! taskbar and start HotDock again each time); a fourth (taskbar restored, no restart);
//! a normal exit. Run it only while no HotDock is running.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[path = "hdtest/clips.rs"]
mod clips;

use hotdock::probe::{self, Probe};
use hotdock::{instance, paths, process, taskbar, watchdog};
use serde_json::{json, Value};
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEINPUT, VIRTUAL_KEY, VK_BACK, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos,
    GetForegroundWindow, GetWindowRect, IsIconic, IsWindow, IsWindowVisible, PeekMessageW,
    RegisterClassW, SetCursorPos, SetForegroundWindow, ShowWindow, TranslateMessage, MSG, PM_REMOVE, SW_MAXIMIZE, SW_MINIMIZE,
    SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

/// How long after a (re)start the Windows taskbars may still be seen. Switching the taskbar
/// to auto-hide keeps Explorer busy for a few hundred milliseconds, and until it is done the
/// taskbar on a second monitor cannot be hidden. After that none may show up again.
const SETTLE_LIMIT_MS: u64 = 1500;

/// Later on Windows still shows a taskbar now and then (about three seconds after the
/// switch, for one). The dock hides it at once; a flash may not last longer than this.
const FLASH_LIMIT_MS: u64 = 100;

/// Watches the Windows taskbars (all monitors) for a while. Returns every moment (ms) the
/// number on screen changed, when they were first all hidden, and the longest time any of
/// them was back on screen after that.
fn watch_taskbars(for_ms: u64) -> (Vec<(u64, usize)>, Option<u64>, u64) {
    let start = Instant::now();
    let mut last = taskbar::visible_count().0;
    let mut changes = vec![(0, last)];
    let mut settled = None;
    let mut visible_since = None;
    let mut longest_flash = 0u64;
    loop {
        let at = start.elapsed().as_millis() as u64;
        let now = taskbar::visible_count().0;
        if now != last {
            changes.push((at, now));
            last = now;
        }
        if at >= SETTLE_LIMIT_MS || (now == 0 && settled.is_some()) {
            // Past the start-up phase: measure how long each reappearance lasts.
            match (now > 0, visible_since) {
                (true, None) => visible_since = Some(at),
                (true, Some(since)) => longest_flash = longest_flash.max(at - since),
                (false, Some(since)) => {
                    longest_flash = longest_flash.max(at - since);
                    visible_since = None;
                }
                (false, None) => {}
            }
        }
        if now == 0 && settled.is_none() {
            settled = Some(at);
        }
        if at >= for_ms {
            return (changes, settled, longest_flash);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Lets this program's own test window answer Windows.
fn pump() {
    unsafe {
        let mut message = MSG::default();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn test_window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    DefWindowProcW(window, message, wparam, lparam)
}

/// An ordinary application window of our own, for the dock to show and to act on.
fn open_test_window() -> Option<HWND> {
    open_test_window_at(120, 120, 420, 260)
}

fn open_test_window_at(x: i32, y: i32, width: i32, height: i32) -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(test_window_proc),
            hInstance: instance.into(),
            lpszClassName: w!("HotDockTestWindow"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("HotDockTestWindow"),
            w!("HotDock test window"),
            WS_OVERLAPPEDWINDOW,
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
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        pump();
        Some(window)
    }
}

/// While set (to the dock's process): clicks, drags and keys reach only that process's
/// windows (the settings window, the dock, its menus). If another window is in the way (the
/// user may be using the machine), the settings window is brought forward once; failing
/// that, the input is not sent at all and counted, so nothing is ever typed or clicked into
/// someone's other programs.
static GUARD_PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static GUARD_FRONT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static GUARD_SKIPPED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn guard(pid: u32, front: Option<HWND>) {
    use std::sync::atomic::Ordering;
    GUARD_PID.store(pid, Ordering::SeqCst);
    GUARD_FRONT.store(front.map_or(0, |window| window.0 as isize), Ordering::SeqCst);
}

/// Whether input may go to `window` (or the window in front, for keys) just now.
fn input_allowed(at: Option<(i32, i32)>) -> bool {
    use std::sync::atomic::Ordering;
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow, WindowFromPoint, GA_ROOT};
    let pid = GUARD_PID.load(Ordering::SeqCst);
    if pid == 0 {
        return true;
    }
    let owner = || unsafe {
        let window = match at {
            Some((x, y)) => GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT),
            None => GetForegroundWindow(),
        };
        let mut owner = 0u32;
        GetWindowThreadProcessId(window, Some(&mut owner));
        owner
    };
    // HotDock's windows, or this test's own.
    let ours = |owner: u32| owner == pid || owner == std::process::id();
    if ours(owner()) {
        return true;
    }
    let front = GUARD_FRONT.load(Ordering::SeqCst);
    if front != 0 {
        unsafe {
            let _ = SetForegroundWindow(HWND(front as _));
        }
        sleep(200);
        if ours(owner()) {
            return true;
        }
    }
    GUARD_SKIPPED.fetch_add(1, Ordering::SeqCst);
    false
}

/// A real left click at a point of the screen.
fn click(x: i32, y: i32) {
    if !input_allowed(Some((x, y))) {
        return;
    }
    let press = |flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, ..Default::default() } },
    };
    unsafe {
        let _ = SetCursorPos(x, y);
        std::thread::sleep(Duration::from_millis(120));
        // Held for a moment, as a finger would.
        SendInput(&[press(MOUSEEVENTF_LEFTDOWN)], std::mem::size_of::<INPUT>() as i32);
        std::thread::sleep(Duration::from_millis(90));
        SendInput(&[press(MOUSEEVENTF_LEFTUP)], std::mem::size_of::<INPUT>() as i32);
    }
}

fn wait_until(limit_ms: u64, mut condition: impl FnMut() -> bool) -> Option<u64> {
    let start = Instant::now();
    loop {
        pump();
        if condition() {
            return Some(start.elapsed().as_millis() as u64);
        }
        if start.elapsed() > Duration::from_millis(limit_ms) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

struct Run {
    exe: PathBuf,
    folder: PathBuf,
    scenes: Vec<Value>,
    errors: Vec<String>,
}

impl Run {
    fn check(&mut self, scene: &str, what: &str, ok: bool) {
        if !ok {
            self.errors.push(format!("{scene}: {what}"));
        }
    }

    fn start_dock(&mut self, scene: &str) -> Option<u64> {
        match process::spawn(&self.exe, &[]) {
            Ok((_, handle)) => unsafe {
                let _ = CloseHandle(handle);
            },
            Err(e) => {
                self.errors.push(format!("{scene}: hotdock.exe did not start: {e}"));
                return None;
            }
        }
        let up = wait_until(10000, || probe::shown_dock_pid().is_some());
        self.check(scene, "the dock window never appeared", up.is_some());
        up
    }

    /// Watches the first seconds after a (re)start, when Windows tries to show its taskbars again.
    fn settle(&mut self, scene: &str, for_ms: u64) -> Value {
        let (changes, settled, longest_flash) = watch_taskbars(for_ms);
        self.check(
            scene,
            &format!("the Windows taskbars were not all hidden within {SETTLE_LIMIT_MS} ms: {changes:?}"),
            settled.is_some_and(|at| at <= SETTLE_LIMIT_MS),
        );
        self.check(
            scene,
            &format!("a Windows taskbar came back for {longest_flash} ms: {changes:?}"),
            longest_flash <= FLASH_LIMIT_MS,
        );
        json!({ "allHiddenAfterMs": settled, "longestFlashMs": longest_flash, "changes": changes })
    }

    /// The state every scene expects while the dock runs.
    fn check_running(&mut self, scene: &str, state: &Probe) {
        self.check(
            scene,
            &format!("{} of {} Windows taskbars still visible", state.taskbars_visible, state.taskbars),
            state.taskbars_visible == 0,
        );
        self.check(scene, "no restore journal on disk", state.journal);
        self.check(scene, "dock window is not visible", state.dock_visible);
        self.check(
            scene,
            &format!("expected the dock and its watchdog, found processes {:?}", state.processes),
            state.processes.len() == 2,
        );
        if let Some(rect) = state.dock_rect {
            self.check(scene, "dock is not at the bottom of the screen", rect[3] == state.monitor[3]);
            self.check(
                scene,
                &format!("work area {:?} does not end at the dock {:?}", state.work_area, rect),
                state.work_area[3] == rect[1],
            );
        }
    }

    /// The state the machine must be back in once HotDock is gone.
    fn check_restored(&mut self, scene: &str, baseline: &Probe) -> Probe {
        let settled = wait_until(4000, || {
            let now = probe::take();
            now.taskbars_visible == baseline.taskbars_visible
                && now.work_area == baseline.work_area
                && now.processes.is_empty()
        });
        let state = probe::take();
        self.check(
            scene,
            &format!("{} of {} Windows taskbars came back", state.taskbars_visible, baseline.taskbars_visible),
            state.taskbar_visible && state.taskbars_visible == baseline.taskbars_visible,
        );
        self.check(
            scene,
            &format!("taskbar state {} differs from before ({})", state.taskbar_state, baseline.taskbar_state),
            state.taskbar_state == baseline.taskbar_state,
        );
        self.check(
            scene,
            &format!("work area {:?} differs from before ({:?})", state.work_area, baseline.work_area),
            state.work_area == baseline.work_area,
        );
        self.check(scene, "restore journal is still on disk", !state.journal);
        self.check(scene, &format!("processes left behind: {:?}", state.processes), state.processes.is_empty());
        self.check(scene, "the machine did not settle in time", settled.is_some());
        state
    }
}

fn main() {
    unsafe {
        // Real pixels, like the dock itself.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // Started without a folder for the report, this is "one more window" of the test
    // itself: what the dock starts when it is asked for a second window of this program.
    let Some(folder) = std::env::args().nth(1).map(PathBuf::from) else {
        if let Some(window) = open_test_window_at(620, 180, 320, 200) {
            wait_until(2500, || false);
            unsafe {
                let _ = DestroyWindow(window);
            }
        }
        return;
    };
    let _ = std::fs::create_dir_all(&folder);
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default()
        .join("hotdock.exe");
    let mut run = Run { exe, folder: folder.clone(), scenes: Vec::new(), errors: Vec::new() };
    // The docks started from here write what they show into this file.
    std::env::set_var("HOTDOCK_DUMP", folder.join("dock.json"));
    // The first dock shows the Claude usage tile whatever the user's setting (one request
    // to Anthropic per test run; later docks do not ask).
    std::env::set_var("HOTDOCK_CLAUDE", "1");
    let _ = std::fs::remove_file(folder.join("dock.json"));
    let baseline = probe::take();
    old_settings_shape(&folder);

    if !run.exe.exists() {
        run.errors.push("hotdock.exe is not next to hdtest.exe".into());
    } else if baseline.dock_pid.is_some() || !baseline.processes.is_empty() {
        run.errors.push("a HotDock is already running".into());
    } else if instance::old_hotdock_runs() {
        run.errors.push("the earlier HotDock is running".into());
    } else if !baseline.taskbar_visible {
        run.errors.push("the Windows taskbar is not visible to begin with".into());
    } else if let Some(hero_only) = clips_wanted(&run.exe) {
        clips::run(&mut run, hero_only);
    } else if mode_is(&run.exe, "groups") {
        groups_only(&mut run);
    } else if mode_is(&run.exe, "desktop") {
        desktop_only(&mut run);
    } else {
        scenes(&mut run, &baseline);
        install_cli(&mut run);
    }

    // Whatever happened above, never leave the machine without a taskbar.
    for pid in probe::processes() {
        process::kill(pid);
    }
    sleep(300);
    if !taskbar::is_visible() || hotdock::journal::exists() {
        taskbar::force_restore();
        run.errors.push("safety net: hdtest itself had to bring the taskbar back".into());
    }
    let _ = std::fs::remove_file(paths::restarts_file());

    let report = json!({
        "ok": run.errors.is_empty(),
        "errors": run.errors,
        "baseline": baseline,
        "scenes": run.scenes,
        "after": probe::take(),
    });
    let text = serde_json::to_string_pretty(&report).unwrap_or_default();
    let _ = std::fs::write(folder.join("report.json"), &text);
    // The dock's own log of this run, next to the report.
    let _ = std::fs::copy(paths::log_file(), folder.join("log.txt"));
    println!("{text}");
    std::process::exit(if report["ok"] == json!(true) { 0 } else { 1 });
}

fn mode_is(exe: &Path, wanted: &str) -> bool {
    exe.parent()
        .and_then(|folder| std::fs::read_to_string(folder.join("hdtest-mode.txt")).ok())
        .is_some_and(|mode| mode.trim().eq_ignore_ascii_case(wanted))
}

/// Only the groups scene ("groups" in `hdtest-mode.txt`), to look into it quickly.
fn groups_only(run: &mut Run) {
    if run.start_dock("groups").is_none() {
        return;
    }
    wait_until(3000, || false);
    if let Some(dock) = probe::take().dock_rect {
        groups(run, dock);
    }
    instance::signal(instance::EXIT_EVENT);
    let closed = wait_until(8000, || probe::dock_window().is_none());
    run.check("groups", "the dock did not close", closed.is_some());
}

/// "desktop" in `hdtest-mode.txt`: Win+D and back, with what the dock shows and the app
/// windows of Wallpaper Engine (wallpaper*.exe) before, during and after.
fn desktop_only(run: &mut Run) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_D, VK_LWIN};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GWL_EXSTYLE, GWL_STYLE, GW_OWNER};
    if run.start_dock("desktop").is_none() {
        return;
    }
    wait_until(3000, || false);
    let look = |run: &Run| {
        let apps: Vec<Value> = shown_apps(run).into_iter().filter(|cell| cell["kind"] == json!("app")).map(|cell| cell["name"].clone()).collect();
        let windows: Vec<Value> = hotdock::tracker::snapshot()
            .into_iter()
            .filter(|found| found.exe.to_lowercase().contains("wallpaper"))
            .map(|found| unsafe {
                let window = HWND(found.hwnd as *mut _);
                let mut title = [0u16; 128];
                let length = GetWindowTextW(window, &mut title).max(0) as usize;
                let mut rect = windows::Win32::Foundation::RECT::default();
                let _ = GetWindowRect(window, &mut rect);
                let owner = GetWindow(window, GW_OWNER).ok().filter(|owner| !owner.is_invalid());
                json!({
                    "class": describe_window(window)["class"], "title": String::from_utf16_lossy(&title[..length]),
                    "style": format!("{:08X}", GetWindowLongPtrW(window, GWL_STYLE) as u32),
                    "exStyle": format!("{:08X}", GetWindowLongPtrW(window, GWL_EXSTYLE) as u32),
                    "rect": [rect.left, rect.top, rect.right, rect.bottom], "owned": owner.is_some(),
                    "exe": found.exe, "appId": found.app_id
                })
            })
            .collect();
        json!({ "dockApps": apps, "wallpaperWindows": windows })
    };
    let show_desktop = || {
        for (which, down) in [(VK_LWIN, true), (VK_D, true), (VK_D, false), (VK_LWIN, false)] {
            key(which, down);
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    let before = look(run);
    show_desktop();
    wait_until(2000, || false);
    let during = look(run);
    show_desktop();
    wait_until(2000, || false);
    let after = look(run);
    run.scenes.push(json!({ "name": "desktop", "before": before, "during": during, "after": after }));
    instance::signal(instance::EXIT_EVENT);
    wait_until(8000, || probe::dock_window().is_none());
}

/// Whether `hdtest-mode.txt` next to the programs asks for the README's clips ("clips") or
/// only its main picture ("hero") instead of the test: Some(true) for the picture alone.
fn clips_wanted(exe: &Path) -> Option<bool> {
    let mode = exe.parent().and_then(|folder| std::fs::read_to_string(folder.join("hdtest-mode.txt")).ok())?;
    match mode.trim().to_ascii_lowercase().as_str() {
        "clips" => Some(false),
        "hero" => Some(true),
        _ => None,
    }
}

/// The names and types inside a JSON value, without the values: enough to learn how a
/// settings file is laid out without copying what is in it.
fn shape(value: &Value, depth: u32) -> Value {
    match value {
        Value::Object(map) if depth > 0 => {
            Value::Object(map.iter().map(|(key, inner)| (key.clone(), shape(inner, depth - 1))).collect())
        }
        Value::Array(items) => json!([items.len(), items.first().map(|first| shape(first, depth.saturating_sub(1)))]),
        Value::Object(_) => json!("object"),
        Value::String(_) => json!("string"),
        Value::Number(_) => json!("number"),
        Value::Bool(_) => json!("bool"),
        Value::Null => Value::Null,
    }
}

/// One-off groundwork for importing pins and order from the earlier HotDock: which files
/// its settings folder holds and how the JSON ones are laid out.
fn old_settings_shape(folder: &Path) {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else { return };
    let Ok(files) = std::fs::read_dir(Path::new(&local).join("OpenTaskbar")) else { return };
    let mut found = Vec::new();
    for file in files.filter_map(|file| file.ok()) {
        let path = file.path();
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mut entry = json!({ "file": file.file_name().to_string_lossy(), "bytes": size });
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) && size < 4_000_000 {
            if let Some(value) = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok())
            {
                entry["shape"] = shape(&value, 3);
                // The two lists that say what sits on the dock and in which order.
                for key in ["PinOrder", "DockItemOrder"] {
                    entry[key] = value.get(key).cloned().unwrap_or(Value::Null);
                }
            }
        }
        found.push(entry);
    }
    let _ = std::fs::write(
        folder.join("old-settings-shape.json"),
        serde_json::to_string_pretty(&found).unwrap_or_default(),
    );
}

/// What the dock says it shows: its apps, each with the middle of its button.
fn shown_apps(run: &Run) -> Vec<Value> {
    std::fs::read_to_string(run.folder.join("dock.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<Value>>(&text).ok())
        .unwrap_or_default()
}

/// Whether Windows can take the icon with this number out of this file.
fn icon_can_be_read(icon: &(String, i32)) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};
    if icon.0.is_empty() {
        return false;
    }
    let file = hotdock::wide(&icon.0);
    let mut small = HICON::default();
    unsafe {
        let _ = windows::Win32::UI::Shell::SHDefExtractIconW(windows::core::PCWSTR(file.as_ptr()), icon.1, 0, None, Some(&mut small), (20 << 16) | 20);
        let read = !small.is_invalid();
        if read {
            let _ = DestroyIcon(small);
        }
        read
    }
}

/// What the jump list of each app on the dock holds: how many entries under which heading.
/// Only counts; the entries themselves (file names, pages) stay out of the report.
fn jump_lists(run: &mut Run) {
    use hotdock::jumplist::Heading;
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let mut apps = Vec::new();
    for app in shown_apps(run).into_iter().filter(|app| app["kind"] == json!("app")) {
        let started = Instant::now();
        let (groups, notes) = hotdock::jumplist::read(app["appId"].as_str(), app["exe"].as_str().unwrap_or(""));
        let groups: Vec<Value> = groups
            .iter()
            .map(|group| {
                let heading = match &group.heading {
                    Heading::Pinned => "pinned".into(),
                    Heading::Named(name) => format!("own: {name}"),
                    Heading::Recent => "recent".into(),
                    Heading::Frequent => "frequent".into(),
                    Heading::Tasks => "tasks".into(),
                };
                json!({
                    "heading": heading,
                    "entries": group.items.len(),
                    "untitled": group.items.iter().filter(|item| item.title.is_empty() && !item.separator).count(),
                    "withIcon": group.items.iter().filter(|item| !item.icon.0.is_empty()).count(),
                    "iconsRead": group.items.iter().filter(|item| icon_can_be_read(&item.icon)).count(),
                    "targets": group.items.iter().filter(|item| Path::new(&item.target).exists()).count(),
                    "withArguments": group.items.iter().filter(|item| matches!(&item.opens, hotdock::jumplist::Opens::Shortcut(link) if !hotdock::jumplist::arguments(link).is_empty())).count(),
                    "numberedIcons": group.items.iter().filter(|item| item.icon.1 != 0).count(),
                    "lines": group.items.iter().filter(|item| item.separator).count(),
                    // The kind of each icon file: for a program its name, otherwise only its ending.
                    "icons": group.items.iter().map(|item| {
                        let file = Path::new(&item.icon.0);
                        let ending = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                        let shown = if ending == "exe" || ending == "dll" {
                            file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                        } else {
                            format!("*.{ending}")
                        };
                        format!("{shown} #{} {}", item.icon.1, if file.exists() { "there" } else { "missing" })
                    }).collect::<Vec<_>>(),
                })
            })
            .collect();
        apps.push(json!({
            "app": app["name"], "id": notes.app_id, "ownFile": notes.own_file, "fileStart": notes.file_start,
            "stopped": notes.stopped, "pinTable": notes.pin_table.map(|(version, rows, pinned)| json!({ "version": version, "rows": rows, "pinned": pinned })), "groups": groups, "ms": started.elapsed().as_millis() as u64,
        }));
    }
    run.scenes.push(json!({ "name": "jumpLists", "lists": apps }));
}

fn clicks(run: &mut Run) {
    let Some(dock) = probe::take().dock_rect else { return };
    jump_lists(run);
    let Some(window) = open_test_window() else {
        run.errors.push("clicks: the test window could not be opened".into());
        return;
    };
    let ours = |run: &Run| shown_apps(run).into_iter().find(|app| app["name"] == json!("hdtest"));
    let appeared = wait_until(4000, || ours(run).is_some_and(|app| app["windows"] == json!(1)));
    run.check("clicks", "the dock did not show the new window as a running app", appeared.is_some());
    let mut scene = json!({ "name": "clicks", "appearedAfterMs": appeared });
    if let Some(app) = ours(run) {
        let x = dock[0] + app["x"].as_i64().unwrap_or(0) as i32;
        let y = (dock[1] + dock[3]) / 2;
        let mut before = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut before);
            let _ = SetCursorPos(x, y);
        }
        // Long enough for the window preview to come up; the picture includes the room above the dock.
        wait_until(1000, || false);
        probe::capture([dock[0], dock[1] - 360, dock[2], dock[3]], &run.folder.join("dock-hover.bmp"));
        run.check("clicks", "resting on a running app did not show its window preview", preview_rect().is_some());

        click(x, y);
        let front = wait_until(3000, || unsafe { GetForegroundWindow() == window });
        run.check("clicks", "a click did not bring the window to the front", front.is_some());
        click(x, y);
        let minimized = wait_until(3000, || unsafe { IsIconic(window).as_bool() });
        run.check("clicks", "a second click did not minimize the window", minimized.is_some());
        click(x, y);
        let restored = wait_until(3000, || unsafe { !IsIconic(window).as_bool() && GetForegroundWindow() == window });
        run.check("clicks", "a third click did not bring the window back", restored.is_some());
        previews(run, &mut scene, window, (x, y));
        unsafe {
            let _ = SetCursorPos(before.x, before.y);
        }
        scene["frontAfterMs"] = json!(front);
        scene["minimizedAfterMs"] = json!(minimized);
        scene["restoredAfterMs"] = json!(restored);
    }
    unsafe {
        if IsWindow(Some(window)).as_bool() {
            let _ = DestroyWindow(window);
        }
    }
    let gone = wait_until(4000, || ours(run).is_none());
    run.check("clicks", "the app stayed on the dock after its window closed", gone.is_some());
    scene["goneAfterMs"] = json!(gone);
    run.scenes.push(scene);
    menus(run, dock);
    shapes(run, dock);
    marks(run, dock);
    one_more_window(run, dock);
    big_windows(run);
    clock(run, dock);
    tray(run, dock);
    status(run, dock);
    media(run, dock);
    claude(run, dock);
    system(run, dock);
    snipping(run, dock);
    panel_toggle(run, dock, "start", hotdock::panels::Panel::Start);
    panel_toggle(run, dock, "search", hotdock::panels::Panel::Search);
    panel_toggle(run, dock, "clock", hotdock::panels::Panel::Calendar);
    // The quick settings come from the same program as the calendar and count as it.
    panel_toggle(run, dock, "status", hotdock::panels::Panel::Calendar);
    drag_reorder(run, dock);
    drag_unpinned(run, dock);
    groups(run, dock);
}

/// Windows of unlike shapes side by side in the previews: a narrow one, a wide one and a
/// small one. Their pictures must keep their shapes and not be drawn larger than they are.
fn shapes(run: &mut Run, dock: [i32; 4]) {
    let windows: Vec<HWND> = [(140, 100, 240, 520), (420, 100, 760, 220), (420, 360, 180, 120)]
        .into_iter()
        .filter_map(|(x, y, width, height)| open_test_window_at(x, y, width, height))
        .collect();
    let ours = |run: &Run| shown_apps(run).into_iter().find(|app| app["name"] == json!("hdtest"));
    let appeared = wait_until(4000, || ours(run).is_some_and(|app| app["windows"] == json!(3)));
    run.check("shapes", "the dock did not show the three test windows", appeared.is_some());
    let mut before = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut before);
    }
    let mut scene = json!({ "name": "shapes" });
    if let Some(app) = ours(run) {
        let cell = (dock[0] + app["x"].as_i64().unwrap_or(0) as i32, (dock[1] + dock[3]) / 2);
        unsafe {
            let _ = SetCursorPos(cell.0, cell.1 - 700);
        }
        wait_until(450, || false);
        unsafe {
            let _ = SetCursorPos(cell.0, cell.1);
        }
        let shown = wait_until(2000, || preview_rect().is_some());
        run.check("shapes", "the previews did not come up", shown.is_some());
        wait_until(400, || false);
        if let Some((rect, _)) = preview_rect() {
            probe::capture([rect[0] - 20, rect[1] - 20, rect[2] + 20, rect[3] + 20], &run.folder.join("preview-shapes.bmp"));
            scene["panel"] = json!([rect[2] - rect[0], rect[3] - rect[1]]);
        }
    }
    unsafe {
        let _ = SetCursorPos(before.x, before.y);
        for window in windows {
            let _ = DestroyWindow(window);
        }
    }
    pump();
    let gone = wait_until(4000, || ours(run).is_none());
    run.check("shapes", "the app stayed on the dock after its windows closed", gone.is_some());
    run.scenes.push(scene);
}

/// What the dock shows under an app: a dot while it runs, an orange pulse when one of its
/// windows asks for attention, a wider dot and a plate while it is in front.
fn marks(run: &mut Run, dock: [i32; 4]) {
    use windows::Win32::UI::WindowsAndMessaging::{FlashWindowEx, FLASHWINFO, FLASHW_ALL, FLASHW_TIMERNOFG};
    let Some(window) = open_test_window() else {
        run.errors.push("marks: the test window could not be opened".into());
        return;
    };
    let ours = |run: &Run| shown_apps(run).into_iter().find(|app| app["name"] == json!("hdtest"));
    let marked = |run: &Run, mark: &str| ours(run).is_some_and(|app| app["mark"] == json!(mark));
    let mut scene = json!({ "name": "marks" });
    let mut before = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut before);
    }
    // Opened without coming to the front: it only runs.
    let running = wait_until(4000, || marked(run, "Running"));
    run.check("marks", "a window that is not in front is not marked as running", running.is_some());
    unsafe {
        let flash = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: window, dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG, uCount: 0, dwTimeout: 0 };
        let _ = FlashWindowEx(&flash);
    }
    let wanting = wait_until(4000, || marked(run, "Attention"));
    run.check("marks", "a flashing window is not marked as asking for attention", wanting.is_some());
    scene["attentionAfterMs"] = json!(wanting);
    if let Some(app) = ours(run) {
        let cell = (dock[0] + app["x"].as_i64().unwrap_or(0) as i32, (dock[1] + dock[3]) / 2);
        wait_until(500, || false);
        probe::capture([cell.0 - 150, dock[1] - 10, cell.0 + 150, dock[3]], &run.folder.join("mark-attention.bmp"));
        click(cell.0, cell.1);
        let active = wait_until(4000, || marked(run, "Active"));
        run.check("marks", "the app in front is not marked as active", active.is_some());
        scene["activeAfterMs"] = json!(active);
        // The pointer off the bar, so that the picture shows the mark and not the hover plate.
        unsafe {
            let _ = SetCursorPos(cell.0, cell.1 - 700);
        }
        wait_until(600, || false);
        probe::capture([cell.0 - 150, dock[1] - 10, cell.0 + 150, dock[3]], &run.folder.join("mark-active.bmp"));
    }
    unsafe {
        let _ = SetCursorPos(before.x, before.y);
        let _ = DestroyWindow(window);
    }
    pump();
    let gone = wait_until(4000, || ours(run).is_none());
    run.check("marks", "the app stayed on the dock after its window closed", gone.is_some());
    run.scenes.push(scene);
}

/// The date and time tile: it says what Windows says, and a picture of it.
fn clock(run: &mut Run, dock: [i32; 4]) {
    let Some(tile) = shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("clock")) else {
        run.errors.push("clock: the dock has no date and time tile".into());
        return;
    };
    // In the language the Preferences page chose (or Windows'), as the dock writes it.
    hotdock::words::set_language(saved_prefs_root()["prefs"]["prefs.lang"].as_u64().unwrap_or(0).min(2) as u8);
    let face = hotdock::clock::now();
    run.check("clock", &format!("the tile says {} {}, Windows says {} {}", tile["day"], tile["date"], face.day, face.date), tile["day"] == json!(face.day) && tile["date"] == json!(face.date));
    let x = dock[0] + tile["x"].as_i64().unwrap_or(0) as i32;
    probe::capture([x - 110, dock[1] - 6, x + 110, dock[3]], &run.folder.join("clock.bmp"));
    run.scenes.push(json!({ "name": "clock", "day": tile["day"], "date": tile["date"], "time": tile["time"], "windows": face.time }));
}

/// The media tile says what Windows' own media controls say (read here on a thread of its
/// own); and a picture of it. Nothing is played or paused.
fn media(run: &mut Run, dock: [i32; 4]) {
    let Some(tile) = shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("media")) else {
        run.errors.push("media: the dock has no media tile".into());
        return;
    };
    let windows_says = std::thread::spawn(|| {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        hotdock::media::look_once().map(|now| (now.title, now.artist, now.playing, now.cover.is_some()))
    })
    .join()
    .ok()
    .flatten();
    let shown = (tile["title"].as_str().map(str::to_owned), tile["artist"].as_str().map(str::to_owned));
    let expected = (windows_says.as_ref().map(|now| now.0.clone()), windows_says.as_ref().map(|now| now.1.clone()));
    run.check("media", "the tile does not say what Windows' media controls say", shown == expected);
    let x = dock[0] + tile["x"].as_i64().unwrap_or(0) as i32;
    probe::capture([x - 140, dock[1] - 6, x + 140, dock[3]], &run.folder.join("media.bmp"));
    // While something plays, the tile widens under the pointer and narrows after it left.
    let mut hover = json!(null);
    if windows_says.is_some() {
        let mut before = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut before);
        }
        let y = (dock[1] + dock[3]) / 2;
        let expanded = |run: &Run| shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("media")).is_some_and(|cell| cell["expanded"] == json!(true));
        glide((x, y - 200), (x - 60, y));
        let widened = wait_until(1500, || expanded(run));
        run.check("media", "the tile did not widen under the pointer", widened.is_some());
        wait_until(400, || false);
        let wide_x = shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("media")).and_then(|cell| cell["x"].as_i64()).unwrap_or(0) as i32 + dock[0];
        probe::capture([wide_x - 160, dock[1] - 6, wide_x + 160, dock[3]], &run.folder.join("media-wide.bmp"));
        unsafe {
            let _ = SetCursorPos(x, y - 300);
        }
        let narrowed = wait_until(2000, || !expanded(run));
        run.check("media", "the tile did not narrow after the pointer left", narrowed.is_some());
        hover = json!({ "widenedAfterMs": widened, "narrowedAfterMs": narrowed });
        unsafe {
            let _ = SetCursorPos(before.x, before.y);
        }
    }
    // With more than one app playing, the arrow beside the cover lists them. A media
    // session of the test's own (a window titled "HotDock test") makes sure there is more
    // than one. The list is only opened and closed: choosing would change what Burak sees.
    let fixture = media_session_of_our_own();
    let before_ours = shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("media")).and_then(|cell| cell["sources"].as_u64());
    if fixture.is_some() {
        wait_until(4000, || {
            let listed = shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("media")).and_then(|cell| cell["sources"].as_u64());
            listed.unwrap_or(0) >= 2 && listed != before_ours
        });
        // Windows may put the new session in front a moment later: let it settle.
        wait_until(800, || false);
    }
    let sessions = hotdock::media::session_count();
    let tile_now = shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("media")).unwrap_or(Value::Null);
    let listed = tile_now["sources"].as_u64().unwrap_or(0) as usize;
    run.check("media", "the tile does not count the apps playing as Windows does", (sessions >= 2 && listed == sessions) || (sessions < 2 && listed == 0));
    let mut picker = json!(null);
    if let Some(arrow) = tile_now["sourcesX"].as_i64().filter(|_| listed >= 2) {
        let y = (dock[1] + dock[3]) / 2;
        click(dock[0] + arrow as i32, y);
        let opened = wait_until(1500, || menu_rect().is_some());
        run.check("media", "the arrow did not open the list of apps", opened.is_some());
        if let Some(rect) = menu_rect() {
            probe::capture(rect, &run.folder.join("media-sources.bmp"));
        }
        // The tile meanwhile: its arrow turned down, its plate lit under the pointer.
        wait_until(400, || false);
        let tile_x = shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("media")).and_then(|cell| cell["x"].as_i64()).unwrap_or(0) as i32 + dock[0];
        probe::capture([tile_x - 160, dock[1] - 6, tile_x + 160, dock[3]], &run.folder.join("media-open.bmp"));
        press_key(VK_ESCAPE);
        let closed = wait_until(1500, || menu_rect().is_none());
        run.check("media", "the list of apps did not close", closed.is_some());
        picker = json!({ "openedAfterMs": opened, "closedAfterMs": closed });
    }
    if let Some((window, controls)) = fixture {
        let _ = controls.SetIsEnabled(false);
        unsafe {
            let _ = DestroyWindow(window);
        }
        wait_until(600, || false);
    }
    // Only whether something plays, not what (the report should not hold what Burak listens to).
    run.scenes.push(json!({
        "name": "media", "session": windows_says.is_some(), "playing": windows_says.as_ref().map(|now| now.2),
        "cover": windows_says.as_ref().map(|now| now.3), "tileAgrees": shown == expected, "hover": hover,
        "sessions": sessions, "listed": listed, "picker": picker
    }));
}

/// The Claude usage tile: it is there, it gets an answer (whatever it is: the usage, or
/// that Claude Code has to be opened), its numbers are percentages, and the sign-in never
/// shows up in the dock's log. The report holds the tile's state and whether the numbers
/// made sense, nothing else.
fn claude(run: &mut Run, dock: [i32; 4]) {
    let find = |run: &Run| shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("claude"));
    let Some(tile) = find(run) else {
        run.errors.push("claude: the dock has no Claude tile".into());
        return;
    };
    let answered = wait_until(20000, || find(run).is_some_and(|cell| cell["state"] != json!("waiting")));
    let tile = find(run).unwrap_or(tile);
    let state = tile["state"].as_str().unwrap_or_default().to_owned();
    run.check("claude", "the Claude tile got no answer", answered.is_some());
    run.check(
        "claude",
        &format!("the Claude tile is in an unknown state: {state}"),
        ["usage", "expired", "signedOut", "failed"].contains(&state.as_str()),
    );
    let in_range = |value: &Value| value.as_f64().is_some_and(|value| (0.0..=100.0).contains(&value));
    let numbers_fine = state != "usage" || (in_range(&tile["session"]) && in_range(&tile["weekly"]));
    run.check("claude", "the Claude tile shows numbers that are not percentages", numbers_fine);
    let x = dock[0] + tile["x"].as_i64().unwrap_or(0) as i32;
    probe::capture([x - 140, dock[1] - 6, x + 140, dock[3]], &run.folder.join("claude.bmp"));
    let log = std::fs::read_to_string(paths::log_file()).unwrap_or_default();
    let leaked = log.contains("sk-ant-") || log.to_lowercase().contains("bearer");
    run.check("claude", "the sign-in appears in the dock's log", !leaked);
    run.scenes.push(json!({
        "name": "claude", "state": state, "answeredAfterMs": answered, "numbersFine": numbers_fine,
        "resetsKnown": tile["resetsKnown"], "logClean": !leaked
    }));
}

/// The system tile: it shows readings, they are percentages, the memory and the GPU
/// temperature agree with what Windows and the graphics driver say, and it widens under
/// the pointer (bars) and narrows after.
fn system(run: &mut Run, dock: [i32; 4]) {
    let find = |run: &Run| shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("system"));
    if find(run).is_none() {
        run.errors.push("system: the dock has no system tile".into());
        return;
    }
    let read = wait_until(6000, || find(run).is_some_and(|cell| cell["cpu"].is_number()));
    run.check("system", "the system tile shows no readings", read.is_some());
    let tile = find(run).unwrap_or(Value::Null);
    let percent = |value: &Value| value.as_f64().is_some_and(|value| (0.0..=100.0).contains(&value));
    run.check("system", "the system tile shows numbers that are not percentages", percent(&tile["cpu"]) && percent(&tile["ram"]));
    let windows_says = hotdock::system::take_once();
    let ram_agrees = tile["ram"].as_f64().is_some_and(|ram| (ram - windows_says.ram as f64).abs() <= 5.0);
    run.check("system", "the memory shown differs from what Windows says", ram_agrees);
    let gpu_agrees = match (tile["gpu"].as_f64(), windows_says.gpu) {
        (Some(shown), Some(said)) => (shown - said as f64).abs() <= 8.0,
        (None, None) => true,
        _ => false,
    };
    run.check("system", "the GPU temperature shown differs from what the driver says", gpu_agrees);
    let x = dock[0] + tile["x"].as_i64().unwrap_or(0) as i32;
    probe::capture([x - 120, dock[1] - 6, x + 120, dock[3]], &run.folder.join("system.bmp"));

    let mut before = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut before);
    }
    let y = (dock[1] + dock[3]) / 2;
    let expanded = |run: &Run| find(run).is_some_and(|cell| cell["expanded"] == json!(true));
    glide((x, y - 200), (x, y));
    let widened = wait_until(1500, || expanded(run));
    run.check("system", "the system tile did not widen under the pointer", widened.is_some());
    wait_until(400, || false);
    let wide_x = find(run).and_then(|cell| cell["x"].as_i64()).unwrap_or(0) as i32 + dock[0];
    probe::capture([wide_x - 150, dock[1] - 6, wide_x + 150, dock[3]], &run.folder.join("system-wide.bmp"));
    unsafe {
        let _ = SetCursorPos(x, y - 300);
    }
    let narrowed = wait_until(2000, || !expanded(run));
    run.check("system", "the system tile did not narrow after the pointer left", narrowed.is_some());
    unsafe {
        let _ = SetCursorPos(before.x, before.y);
    }
    run.scenes.push(json!({
        "name": "system", "readAfterMs": read, "cpu": tile["cpu"], "ram": tile["ram"], "gpu": tile["gpu"],
        "windowsRam": windows_says.ram, "driverGpu": windows_says.gpu, "card": windows_says.gpu_name,
        "hover": { "widenedAfterMs": widened, "narrowedAfterMs": narrowed }
    }));
}

/// A media session of the test's own: a small window of ours that tells Windows it plays
/// "HotDock test". It goes when the window is closed.
fn media_session_of_our_own() -> Option<(HWND, windows::Media::SystemMediaTransportControls)> {
    use windows::Media::{MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls};
    use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
    let window = open_test_window_at(160, 160, 320, 200)?;
    let made = (|| -> windows::core::Result<SystemMediaTransportControls> {
        let interop = windows::core::factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        let controls: SystemMediaTransportControls = unsafe { interop.GetForWindow(window)? };
        controls.SetIsEnabled(true)?;
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetPlaybackStatus(MediaPlaybackStatus::Playing)?;
        let display = controls.DisplayUpdater()?;
        display.SetType(MediaPlaybackType::Music)?;
        display.MusicProperties()?.SetTitle(&windows::core::HSTRING::from("HotDock test"))?;
        display.Update()?;
        Ok(controls)
    })();
    match made {
        Ok(controls) => Some((window, controls)),
        Err(_) => {
            unsafe {
                let _ = DestroyWindow(window);
            }
            None
        }
    }
}

/// The program of the window on top at a point of the screen.
fn program_on_top(point: POINT) -> String {
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, WindowFromPoint, GA_ROOT};
    unsafe {
        let window = GetAncestor(WindowFromPoint(point), GA_ROOT);
        hotdock::tracker::program_of(window).unwrap_or_default().rsplit('\\').next().unwrap_or_default().to_lowercase()
    }
}

/// The screen snipping tool (Win+Shift+S) has to come over the bar, as it comes over the
/// Windows taskbar.
fn snipping(run: &mut Run, dock: [i32; 4]) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LWIN, VK_S, VK_SHIFT};
    let Some(cell) = shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("clock")) else { return };
    let point = POINT { x: dock[0] + cell["x"].as_i64().unwrap_or(0) as i32, y: (dock[1] + dock[3]) / 2 };
    let before = program_on_top(point);
    for (which, down) in [(VK_LWIN, true), (VK_SHIFT, true), (VK_S, true), (VK_S, false), (VK_SHIFT, false), (VK_LWIN, false)] {
        key(which, down);
    }
    let appeared = wait_until(4000, || program_on_top(point) != before);
    // A moment later as well: something might put the bar back over it.
    wait_until(800, || false);
    let after = program_on_top(point);
    probe::capture([point.x - 300, dock[1] - 60, point.x + 300, dock[3]], &run.folder.join("snipping.bmp"));
    press_escape();
    let gone = wait_until(3000, || program_on_top(point) == before);
    run.check("snipping", &format!("the snipping tool did not come over the bar (on top: {after})"), appeared.is_some() && after != before);
    run.check("snipping", "the snipping tool did not go away with Esc", gone.is_some());
    run.scenes.push(json!({ "name": "snipping", "before": before, "appearedAfterMs": appeared, "onTopAfter": after, "goneAfterMs": gone }));
}

/// The settings window a second start opens: it appears, its page loads in WebView2, and
/// closing it takes the window and its WebView2 processes away.
fn settings_window(run: &mut Run, dock_pid: Option<u32>, log_from: u64) {
    use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, FindWindowW, GetWindowRect, IsWindowVisible, PostMessageW, WM_CLOSE};
    let find = || unsafe { FindWindowW(w!("HotDockSettings"), None).ok().filter(|window| IsWindowVisible(*window).as_bool()) };
    let logged = |needle: &str| -> Option<String> {
        let text = log_since(log_from);
        text.lines().find(|line| line.contains(needle)).map(str::to_string)
    };
    let appeared = wait_until(5000, || find().is_some());
    let ready = wait_until(15000, || logged("Settings page ready after").is_some());
    let ready_line = logged("Settings page ready after");
    let runtime = logged("WebView2 runtime:");
    let failure = logged("Settings:");
    sleep(600);
    // From here on, input goes only to HotDock's own windows.
    if let (Some(pid), window) = (dock_pid, find()) {
        GUARD_SKIPPED.store(0, std::sync::atomic::Ordering::SeqCst);
        guard(pid, window);
    }
    let mut scene = json!({ "name": "settings", "appearedAfterMs": appeared, "readyAfterMs": ready, "ready": ready_line, "runtime": runtime, "failure": failure });
    run.check("settings", "the settings window did not open", appeared.is_some());
    run.check("settings", &format!("the settings page did not load ({failure:?})"), ready.is_some());
    if let Some(window) = find() {
        unsafe extern "system" fn count(_: HWND, found: LPARAM) -> windows::core::BOOL {
            unsafe { *(found.0 as *mut u32) += 1 };
            true.into()
        }
        let mut children = 0u32;
        let mut rect = windows::Win32::Foundation::RECT::default();
        unsafe {
            let _ = EnumChildWindows(Some(window), Some(count), LPARAM(&mut children as *mut u32 as isize));
            let _ = GetWindowRect(window, &mut rect);
        }
        // The dock shows the open settings window as an app (so it can be found again).
        let on_dock = wait_until(3000, || {
            std::fs::read_to_string(run.folder.join("dock.json")).ok().is_some_and(|text| {
                serde_json::from_str::<Value>(&text).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().any(|cell| {
                    cell["exe"].as_str().is_some_and(|exe| exe.to_lowercase().ends_with("hotdock.exe")) && cell["windows"].as_u64().unwrap_or(0) > 0
                })
            })
        });
        run.check("settings", "the open settings window is not on the dock", on_dock.is_some());
        scene["onDockAfterMs"] = json!(on_dock);
        if let Some(state) = probe::take().dock_rect {
            probe::capture(state, &run.folder.join("settings-on-dock.bmp"));
        }
        // The window with a bit of the desktop around it: the corners and the shadow.
        probe::capture([rect.left - 40, rect.top - 40, rect.right + 40, rect.bottom + 40], &run.folder.join("settings.bmp"));
        let processes = dock_pid.map(probe::webview_processes).unwrap_or_default();
        let scale = (rect.right - rect.left) as f32 / 1120.0;
        // "Start with Windows" on the Home page (where the window opens): the switch writes
        // the Run value for this very program, and takes it away again; the user's own state
        // comes back. When the value starts something else, it is left alone. Anything else
        // that would start a dock when Windows starts is reported (its name and command).
        let dock_exe = run.exe.clone();
        let ours = |command: &str| hotdock::startup::starts(command, &dock_exe);
        let startup_was = hotdock::startup::saved_command();
        let turned_off = hotdock::startup::approved_byte("HotDock").is_some_and(|byte| byte & 1 == 1);
        let mut startup_test = json!({
            "was": startup_was.as_ref().map(|command| if ours(command) { "this HotDock" } else { "something else" }),
            "command": startup_was,
            "state": hotdock::startup::describe_for(&run.exe),
        });
        // Turned off in Task Manager: switching it here would undo that, so it is left alone.
        if !turned_off && startup_was.as_ref().is_none_or(|command| ours(command)) {
            let was_on = startup_was.is_some();
            let switch = (rect.left + (1050.0 * scale) as i32, rect.top + (244.0 * scale) as i32);
            click(switch.0, switch.1);
            let flipped = wait_until(3000, || hotdock::startup::saved_command().is_some() != was_on);
            let now = hotdock::startup::saved_command();
            sleep(400);
            click(switch.0, switch.1);
            let back = wait_until(3000, || hotdock::startup::saved_command().is_some() == was_on);
            run.check("settings", "\"Start with Windows\" did not change what Windows starts", flipped.is_some());
            run.check("settings", "\"Start with Windows\" did not write this HotDock's path", was_on || now.as_ref().is_some_and(|command| ours(command) && command.ends_with(hotdock::startup::AUTOSTART)));
            run.check("settings", "\"Start with Windows\" could not be put back", back.is_some());
            startup_test["flippedAfterMs"] = json!(flipped);
            startup_test["backAfterMs"] = json!(back);
        }
        let entries: Vec<Value> = hotdock::startup::related_entries()
            .into_iter()
            .map(|(place, name, command)| {
                let approved = (place == "user").then(|| hotdock::startup::approved_byte(&name)).flatten();
                json!({
                    "place": place,
                    "name": name,
                    "programFound": hotdock::startup::program_found(&command),
                    "taskManager": approved.map(|byte| if byte & 1 == 1 { "off" } else { "on" }),
                    "command": command,
                })
            })
            .collect();
        startup_test["signIns"] = json!(sign_in_events());
        let startup_folder = std::env::var("APPDATA").map(|appdata| Path::new(&appdata).join(r"Microsoft\Windows\Start Menu\Programs\Startup")).ok();
        let shortcuts: Vec<String> = startup_folder
            .and_then(|folder| std::fs::read_dir(folder).ok())
            .map(|entries| entries.flatten().map(|entry| entry.file_name().to_string_lossy().to_string()).filter(|name| name.to_lowercase().contains("hotdock") || name.to_lowercase().contains("opentaskbar")).collect())
            .unwrap_or_default();
        let tasks: Vec<String> = std::process::Command::new("schtasks")
            .args(["/query", "/fo", "csv", "/nh"])
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).lines().filter(|line| line.to_lowercase().contains("hotdock") || line.to_lowercase().contains("opentaskbar")).map(str::to_string).collect())
            .unwrap_or_default();
        startup_test["others"] = json!({ "run": entries, "startupFolder": shortcuts, "tasks": tasks });
        scene["startup"] = startup_test;
        // "HotDock" off on the Home page: the Windows taskbar comes back with its full work
        // area and the dock goes out of sight; on again, the dock takes over as before.
        let dock_shown = || unsafe { FindWindowW(w!("HotDockBar"), None).ok().is_some_and(|dock| IsWindowVisible(dock).as_bool()) };
        let before = probe::take();
        let big = (rect.left + (1036.0 * scale) as i32, rect.top + (138.0 * scale) as i32);
        click(big.0, big.1);
        let aside = wait_until(4000, || taskbar::is_visible() && !dock_shown() && probe::take().work_area != before.work_area);
        let aside_area = probe::take().work_area;
        sleep(300);
        click(big.0, big.1);
        let back = wait_until(5000, || !taskbar::is_visible() && dock_shown() && probe::take().work_area == before.work_area);
        run.check("settings", "turning HotDock off on the Home page did not bring the Windows taskbar back", aside.is_some());
        run.check("settings", "turning HotDock on again did not take the taskbar over as before", back.is_some());
        scene["onOff"] = json!({ "asideAfterMs": aside, "asideWorkArea": aside_area, "backAfterMs": back, "workArea": before.work_area });
        sleep(500);
        // A Start menu shortcut, made from the Home page and taken away again (only when
        // the user has none: theirs stays as it is).
        if let Some(link) = hotdock::startup::shortcut_path(hotdock::startup::Place::StartMenu).filter(|link| !link.exists()) {
            let button = (rect.left + (1037.0 * scale) as i32, rect.top + (363.0 * scale) as i32);
            click(button.0, button.1);
            let made = wait_until(3000, || link.is_file());
            sleep(300);
            click(button.0, button.1);
            let gone = wait_until(3000, || !link.exists());
            run.check("settings", "the Home page did not make a Start menu shortcut", made.is_some());
            run.check("settings", "the Start menu shortcut could not be taken away again", gone.is_some());
            scene["shortcut"] = json!({ "madeAfterMs": made, "goneAfterMs": gone });
        }
        // The mouse reaches the page: a click on "Dock" in the side menu opens that page.
        click(rect.left + (73.0 * scale) as i32, rect.top + (203.0 * scale) as i32);
        let dock_page = wait_until(3000, || logged("Settings page shown: dock").is_some());
        sleep(300);
        probe::capture([rect.left, rect.top, rect.right, rect.bottom], &run.folder.join("settings-dock.bmp"));
        run.check("settings", "a click in the side menu did not reach the page", dock_page.is_some());
        // The Dock page's look reaches the dock: the dots change colour, then go back to the
        // user's own. The colour buttons sit further left when the user has a colour of their
        // own (its button comes before the "+").
        let saved_prefs = || -> Value {
            let text = std::fs::read_to_string(paths::data_dir().join("settings.json")).unwrap_or_default();
            serde_json::from_str::<Value>(&text).map(|value| value["prefs"].clone()).unwrap_or(Value::Null)
        };
        let saved_look = || -> (String, bool) {
            let prefs = saved_prefs();
            (prefs["dock.dot"].as_str().unwrap_or("orange").to_string(), prefs["dock.sepRight"].as_bool().unwrap_or(true))
        };
        let at = |x: f32, y: f32| (rect.left + (x * scale) as i32, rect.top + (y * scale) as i32);
        let (dot_was, _) = saved_look();
        let own_colour = saved_prefs()["dock.dotCustom"].as_str().is_some_and(|colour| !colour.is_empty());
        let shift = if own_colour { 36.0 } else { 0.0 };
        let button = |id: &str| -> (i32, i32) {
            // Where they are with the page's scrollbar showing (10 wide).
            let x = match id {
                "blue" => 978.0,
                "white" => 1014.0,
                "custom" => 1050.0,
                _ => 942.0,
            };
            at(x - shift, 571.0)
        };
        let (other, other_rgb) = if dot_was == "blue" { ("white", "dot: (245, 245, 247)") } else { ("blue", "dot: (10, 132, 255)") };
        let (x, y) = button(other);
        click(x, y);
        let dots_changed = wait_until(3000, || logged(other_rgb).is_some());
        sleep(300);
        if let Some(state) = probe::take().dock_rect {
            probe::capture(state, &run.folder.join("look-changed.bmp"));
        }
        let (x, y) = button(&dot_was);
        click(x, y);
        let look_back = wait_until(3000, || saved_look().0 == dot_was);
        run.check("look", "the dots did not change colour from the Dock page", dots_changed.is_some());
        run.check("look", &format!("the dock's look could not be put back ({dot_was})"), look_back.is_some());
        scene["look"] = json!({ "dotWas": dot_was, "ownColour": own_colour, "dotsChangedAfterMs": dots_changed, "backAfterMs": look_back });
        // HotDock's own colour picker (the "+"): a click in its square gives the dots a new
        // colour of their own; typing the old code puts it back. Only when the user already
        // has a colour of their own, since there is no taking one away.
        if let Some(own_was) = saved_prefs()["dock.dotCustom"].as_str().map(str::to_string).filter(|_| own_colour) {
            let own_now = || saved_prefs()["dock.dotCustom"].as_str().unwrap_or("").to_string();
            let (x, y) = at(1050.0, 571.0);
            click(x, y);
            sleep(300);
            let (x, y) = at(986.0, 340.0);
            click(x, y);
            let picked = wait_until(3000, || !own_now().eq_ignore_ascii_case(&own_was) && saved_prefs()["dock.dot"] == json!("custom"));
            let shown = picked.and_then(|_| {
                let hex = own_now();
                let part = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
                let (r, g, b) = (part(1)?, part(3)?, part(5)?);
                wait_until(3000, || logged(&format!("dot: ({r}, {g}, {b})")).is_some())
            });
            // The code field: emptied, then the old code typed (no "#" needed) and Enter.
            let (x, y) = at(964.0, 514.0);
            click(x, y);
            sleep(150);
            press_key(VK_END);
            for _ in 0..8 {
                press_key(VK_BACK);
            }
            for c in own_was.trim_start_matches('#').chars() {
                let key = match c.to_ascii_lowercase() {
                    d @ '0'..='9' => 0x30 + (d as u16 - '0' as u16),
                    l @ 'a'..='f' => 0x41 + (l as u16 - 'a' as u16),
                    _ => continue,
                };
                press_key(VIRTUAL_KEY(key));
                sleep(20);
            }
            press_key(VK_RETURN);
            let own_back = wait_until(3000, || own_now().eq_ignore_ascii_case(&own_was));
            if dot_was != "custom" {
                let (x, y) = button(&dot_was);
                click(x, y);
            }
            let dot_back = wait_until(3000, || saved_look().0 == dot_was);
            run.check("look", "a click in the colour picker did not give the dots a colour of their own", picked.is_some());
            run.check("look", "the colour from the picker did not reach the dock", shown.is_some());
            run.check("look", &format!("the user's own colour could not be typed back ({own_was})"), own_back.is_some() && dot_back.is_some());
            scene["picker"] = json!({ "pickedAfterMs": picked, "shownAfterMs": shown, "backAfterMs": own_back });
        }
        // The sliders, from the keyboard (a click on a row's name puts the keys on its
        // slider): glass, tiles, corner and the dots' strength all the way up, then all but
        // tiles all the way down, each bar captured; then each is put back to what it was, a
        // step at a time.
        let saved_number = |key: &str| -> Option<f64> {
            let text = std::fs::read_to_string(paths::data_dir().join("settings.json")).ok()?;
            let value: Value = serde_json::from_str(&text).ok()?;
            value["prefs"][key].as_f64()
        };
        // Each: its setting, its row, its lowest and highest value, its default and its step.
        let sliders = [
            ("dock.glass", 432.0, 0.0, 100.0, 50.0, 1.0),
            ("dock.tiles", 477.0, 0.0, 40.0, 12.0, 1.0),
            ("dock.corner", 522.0, 8.0, 28.0, 20.0, 1.0),
            ("dock.dotOpacity", 629.0, 10.0, 100.0, 100.0, 1.0),
            ("dock.tileGap", 690.0, 0.0, 16.0, 6.4, 0.4),
        ];
        let was: Vec<f64> = sliders.iter().map(|(key, _, _, _, default, _)| saved_number(key).unwrap_or(*default)).collect();
        let drawn_before = logged("dock's new look could not be drawn").is_none();
        let focus = |y: f32| {
            let (x, y) = at(320.0, y);
            click(x, y);
            sleep(150);
        };
        for (_, y, ..) in &sliders {
            focus(*y);
            press_key(VK_END);
            sleep(150);
        }
        let strong = wait_until(3000, || logged("glass: 255, tiles: 102, corner: 28.0").is_some() && logged("dot_opacity: 255,").is_some() && logged("tile_gap: 16.0").is_some());
        sleep(300);
        if let Some(state) = probe::take().dock_rect {
            probe::capture(state, &run.folder.join("look-strong.bmp"));
        }
        for (_, y, ..) in [sliders[0], sliders[2], sliders[3], sliders[4]] {
            focus(y);
            press_key(VK_HOME);
            sleep(150);
        }
        let light = wait_until(3000, || logged("glass: 0, tiles: 102, corner: 8.0").is_some() && logged("dot_opacity: 26,").is_some() && logged("tile_gap: 0.0").is_some());
        sleep(300);
        if let Some(state) = probe::take().dock_rect {
            probe::capture(state, &run.folder.join("look-light.bmp"));
        }
        // From whichever end is nearer, since every step is a change the dock draws.
        for ((_, y, min, max, _, size), was) in sliders.iter().zip(&was) {
            focus(*y);
            let (end, step, steps) = if was - min <= max - was { (VK_HOME, VK_RIGHT, (was - min) / size) } else { (VK_END, VK_LEFT, (max - was) / size) };
            press_key(end);
            for _ in 0..steps.round() as i32 {
                press_key(step);
                sleep(15);
            }
            sleep(150);
        }
        let sliders_back = wait_until(3000, || sliders.iter().zip(&was).all(|((key, ..), was)| saved_number(key).is_some_and(|now| (now - was).abs() < 0.01)));
        let drawn = drawn_before && logged("dock's new look could not be drawn").is_none();
        run.check("look", "the sliders did not reach the dock (all the way up)", strong.is_some());
        run.check("look", "the sliders did not reach the dock (all the way down)", light.is_some());
        run.check("look", "the dock could not be drawn with a look from the sliders", drawn);
        run.check("look", "the sliders could not be put back", sliders_back.is_some());
        scene["sliders"] = json!({ "was": was, "strongAfterMs": strong, "lightAfterMs": light, "backAfterMs": sliders_back });
        // Size and floating: the dock's window and the strip of the screen it keeps follow
        // (the work area ends at the dock's top); then the user's own size and edge setting
        // come back. Windows filling the screen move with the work area while this runs.
        let before = probe::take();
        let height = |state: &probe::Probe| state.dock_rect.map(|rect| rect[3] - rect[1]);
        let keeps_strip = |state: &probe::Probe| state.dock_rect.is_some_and(|rect| state.work_area[3] == rect[1]);
        let h0 = height(&before);
        let mut sizes = serde_json::Map::new();
        let mut size_ok = h0.is_some();
        let size_was = saved_prefs()["dock.size"].as_u64().unwrap_or(1).min(2) as usize;
        let attached_was = saved_prefs()["dock.attached"].as_bool().unwrap_or(true);
        let size_names = ["compact", "medium", "large"];
        let size_x = [924.0, 987.0, 1042.0];
        let steps: Vec<usize> = (0..3).filter(|size| *size != size_was).chain([size_was]).collect();
        for size in steps {
            let (name, x) = (size_names[size], size_x[size]);
            let bigger = (size != size_was).then_some(size > size_was);
            let (x, y) = at(x, 256.0);
            click(x, y);
            let changed = wait_until(3000, || {
                let now = probe::take();
                let h = height(&now);
                keeps_strip(&now) && match bigger {
                    Some(true) => h > h0,
                    Some(false) => h < h0,
                    None => h == h0,
                }
            });
            sleep(300);
            let now = probe::take();
            if bigger.is_some() {
                if let Some(rect) = now.dock_rect {
                    probe::capture([rect[0], rect[1] - 20, rect[2], rect[3]], &run.folder.join(format!("size-{name}.bmp")));
                }
            }
            size_ok &= changed.is_some();
            sizes.insert(name.into(), json!({ "afterMs": changed, "height": height(&now), "workArea": now.work_area }));
        }
        // Off the edge the window is taller (the bar floats above a gap); onto it, shorter.
        let attached = at(1050.0, 318.0);
        click(attached.0, attached.1);
        let floating = wait_until(3000, || {
            let now = probe::take();
            keeps_strip(&now) && if attached_was { height(&now) > h0 } else { height(&now) < h0 }
        });
        sleep(300);
        let now = probe::take();
        if let Some(rect) = now.dock_rect {
            probe::capture([rect[0], rect[1] - 20, rect[2], rect[3]], &run.folder.join("size-floating.bmp"));
        }
        sizes.insert("floating".into(), json!({ "afterMs": floating, "height": height(&now) }));
        click(attached.0, attached.1);
        let edge_again = wait_until(3000, || {
            let now = probe::take();
            height(&now) == h0 && now.work_area == before.work_area
        });
        run.check("look", &format!("the dock's size did not follow the Dock page ({sizes:?})"), size_ok);
        run.check("look", "the dock did not float when \"Ekrana yapışık\" was turned off", floating.is_some());
        run.check("look", "the dock did not come back to the screen's edge with the same work area", edge_again.is_some());
        sizes.insert("before".into(), json!({ "height": h0, "workArea": before.work_area }));
        sizes.insert("edgeAgainAfterMs".into(), json!(edge_again));
        scene["sizes"] = Value::Object(sizes);
        // The Widgets page's hover settings reach the dock: with "500 ms" the system tile
        // widens only after a moment; with widening turned off it stays narrow. Then the
        // user's own settings come back, whatever they were.
        let saved_hover = || -> Option<Value> {
            let text = std::fs::read_to_string(paths::data_dir().join("settings.json")).ok()?;
            let value: Value = serde_json::from_str(&text).ok()?;
            Some(value["prefs"]["widgets.hover.system"].clone())
        };
        let row = {
            let text = std::fs::read_to_string(paths::data_dir().join("settings.json")).unwrap_or_default();
            let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let claude = value["claude_usage"].as_bool().unwrap_or(false);
            let order = page_order(&value["prefs"]);
            order.iter().filter(|id| claude || id.as_str() != "claude").position(|id| id == "system")
        };
        let system_cell = |run: &Run| shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("system"));
        let system_wide = |run: &Run| system_cell(run).is_some_and(|cell| cell["expanded"] == json!(true));
        let mut hover = json!({ "row": row });
        if let (Some(row), Some(cell), Some(bar)) = (row, system_cell(run), probe::take().dock_rect) {
            let tile = (bar[0] + cell["x"].as_i64().unwrap_or(0) as i32, (bar[1] + bar[3]) / 2);
            let away = (tile.0, tile.1 - 300);
            let press = |x: f32, y: f32| {
                let (x, y) = at(x, y);
                click(x, y);
                sleep(250);
            };
            press(73.0, 291.0);
            let widgets_page = wait_until(3000, || logged("Settings page shown: widgets-dock").is_some());
            // The order reaches the dock: the last widget in the list is dragged above the one
            // before it (on the dock it then comes first of the two), and back again.
            let claude_on = saved_prefs_root()["claude_usage"].as_bool().unwrap_or(false);
            let shown: Vec<String> = page_order(&saved_prefs()).into_iter().filter(|id| claude_on || id != "claude").collect();
            let kind = |id: &str| match id {
                "apps" => "app",
                other => other,
            }
            .to_string();
            let x_of = |run: &Run, id: &str| shown_apps(run).into_iter().find(|cell| cell["kind"] == json!(kind(id))).and_then(|cell| cell["x"].as_i64());
            let mut order_test = json!({ "shown": shown });
            // The last two neighbours that are not separators.
            let pair = (1..shown.len()).rev().find(|&index| !shown[index].starts_with("sep:") && !shown[index - 1].starts_with("sep:"));
            if let Some(index) = pair {
                let (last, previous) = (shown[index].clone(), shown[index - 1].clone());
                let row_y = |index: usize| 126.0 + 52.0 * index as f32;
                let (row_x, last_y) = at(382.0, row_y(index));
                let current = || -> Vec<String> { page_order(&saved_prefs()).into_iter().filter(|id| claude_on || id != "claude").collect() };
                drag((row_x, last_y), (row_x, last_y - (60.0 * scale) as i32));
                let swapped = wait_until(3000, || {
                    let now = current();
                    now.len() == shown.len() && now[index - 1] == last && now[index] == previous && matches!((x_of(run, &last), x_of(run, &previous)), (Some(a), Some(b)) if a < b)
                });
                sleep(300);
                if let Some(bar) = probe::take().dock_rect {
                    probe::capture([bar[0], bar[1] - 20, bar[2], bar[3]], &run.folder.join("widgets-reordered.bmp"));
                }
                let (_, moved_y) = at(382.0, row_y(index - 1));
                drag((row_x, moved_y), (row_x, moved_y + (60.0 * scale) as i32));
                let back = wait_until(3000, || current() == shown && matches!((x_of(run, &previous), x_of(run, &last)), (Some(a), Some(b)) if a < b));
                run.check("widgets", &format!("dragging {last} above {previous} on the Widgets page did not reach the dock"), swapped.is_some());
                run.check("widgets", "the widget order could not be put back", back.is_some());
                // A separator added at the end widens the bar (the last tile moves), and goes
                // again with "Kaldır". Only while the button is in sight.
                let mut separator_test = Value::Null;
                if shown.len() <= 10 {
                    // What moves depends on where the dock is anchored, so the whole bar is
                    // compared: its window and every cell in it.
                    let layout = |run: &Run| (probe::take().dock_rect, shown_apps(run).iter().map(|cell| cell["x"].as_i64()).collect::<Vec<_>>());
                    let before = layout(run);
                    let (add_x, add_y) = at(447.0, 126.0 + 52.0 * (shown.len() - 1) as f32 + 58.0);
                    click(add_x, add_y);
                    let added = wait_until(3000, || current().len() == shown.len() + 1 && layout(run) != before);
                    sleep(300);
                    if let Some(bar) = probe::take().dock_rect {
                        probe::capture([bar[0], bar[1] - 20, bar[2], bar[3]], &run.folder.join("separator-added.bmp"));
                    }
                    let (remove_x, remove_y) = at(1062.0, 99.0);
                    click(remove_x, remove_y);
                    let removed = wait_until(3000, || current() == shown && layout(run) == before);
                    run.check("widgets", "a separator added on the Widgets page did not reach the dock", added.is_some());
                    run.check("widgets", "the added separator could not be taken away again", removed.is_some());
                    separator_test = json!({ "addedAfterMs": added, "removedAfterMs": removed });
                    // The show-desktop tile, from the Gallery's "Araçlar": it comes at the end
                    // of the bar, and goes again with "Dock'tan kaldır" (unless the user has it).
                    if !shown.iter().any(|id| id == "desktop") {
                        let desktop_shown = |run: &Run| shown_apps(run).iter().any(|cell| cell["kind"] == json!("desktop"));
                        press(116.0, 370.0);
                        // The Gallery with the widgets' pictures.
                        sleep(400);
                        probe::capture([rect.left, rect.top, rect.right, rect.bottom], &run.folder.join("settings-gallery.bmp"));
                        // "Araçlar" / "Tools", the last category (its count beside it).
                        press(935.0, 98.0);
                        press(394.0, 331.0);
                        let desktop_added = wait_until(3000, || desktop_shown(run) && current().last().map(String::as_str) == Some("desktop"));
                        sleep(300);
                        let desktop_x = shown_apps(run).iter().find(|cell| cell["kind"] == json!("desktop")).and_then(|cell| cell["x"].as_i64());
                        if let (Some(bar), Some(x)) = (probe::take().dock_rect, desktop_x) {
                            let x = bar[0] + x as i32;
                            probe::capture([x - 320, bar[1] - 6, x + 60, bar[3]], &run.folder.join("desktop-tile.bmp"));
                        }
                        press(116.0, 291.0);
                        press(1033.0, 99.0);
                        let desktop_removed = wait_until(3000, || !desktop_shown(run) && current() == shown);
                        sleep(300);
                        let after = layout(run);
                        run.check("widgets", "the show-desktop tile from the Gallery did not reach the dock", desktop_added.is_some());
                        run.check("widgets", "the show-desktop tile could not be taken away again", desktop_removed.is_some());
                        separator_test["desktop"] = json!({ "addedAfterMs": desktop_added, "removedAfterMs": desktop_removed, "sameBar": after == before, "before": format!("{before:?}"), "after": format!("{after:?}") });
                    }
                }
                order_test = json!({ "shown": shown, "swappedAfterMs": swapped, "backAfterMs": back, "separator": separator_test });
            }
            scene["widgetOrder"] = order_test;
            // This page is open, so the dock is being edited: every widget has its "−",
            // widgets move along the bar by dragging, a "−" takes one off.
            if widgets_page.is_some() {
                scene["dockEditing"] = dock_editing(run, &|x, y| at(x, y), &shown, claude_on);
            }
            // The media tile's settings: a colour for the progress line, and "Gizlensin"
            // (the tile leaves the bar while nothing plays) reach the dock; both go back to
            // the user's own. They sit low in the details, which are scrolled to their end.
            if let Some(media_at) = shown.iter().position(|id| id == "media") {
                press(382.0, 126.0 + 52.0 * media_at as f32);
                let (x, y) = at(820.0, 500.0);
                for _ in 0..8 {
                    wheel(x, y, false);
                }
                // The page scrolls smoothly: let it arrive.
                sleep(1500);
                let prefs_now = saved_prefs();
                let colour_was = prefs_now["widgets.media.colour"].as_str().unwrap_or("white").to_string();
                let idle_was = prefs_now["widgets.media.idle"].as_str().unwrap_or("keep").to_string();
                // With the details' scrollbar showing (10 wide). A colour of one's own adds a
                // dot before the "+", and the row, aligned right, moves one dot to the left.
                let own_line = prefs_now["widgets.media.colourCustom"].as_str().is_some_and(|colour| !colour.is_empty());
                let shift = if own_line { 36.0 } else { 0.0 };
                let colour_x = |id: &str| {
                    (match id {
                        "pink" => 910.0,
                        "blue" => 946.0,
                        "green" => 982.0,
                        "orange" => 1018.0,
                        "custom" => 1054.0,
                        _ => 874.0,
                    }) - shift
                };
                let (other, other_line) = if colour_was == "pink" { ("blue", "media_line: (255, 10, 132, 255)") } else { ("pink", "media_line: (255, 235, 106, 124)") };
                press(colour_x(other), 574.0);
                let line_changed = wait_until(3000, || logged(other_line).is_some());
                press(colour_x(&colour_was), 574.0);
                let line_back = wait_until(3000, || saved_prefs()["widgets.media.colour"].as_str().unwrap_or("white") == colour_was);
                let hide_was = idle_was == "hide";
                let (there, back_there) = if hide_was { (936.0, 1027.0) } else { (1027.0, 936.0) };
                press(there, 632.0);
                let idle_changed = wait_until(3000, || logged(&format!("media_idle_hide: {},", !hide_was)).is_some());
                press(back_there, 632.0);
                let idle_back = wait_until(3000, || saved_prefs()["widgets.media.idle"].as_str().unwrap_or("keep") == idle_was);
                run.check("widgets", "the media line's colour did not reach the dock", line_changed.is_some());
                run.check("widgets", "the media line's colour could not be put back", line_back.is_some());
                run.check("widgets", "\"Hiçbir şey çalmıyorken\" did not reach the dock", idle_changed.is_some());
                run.check("widgets", "\"Hiçbir şey çalmıyorken\" could not be put back", idle_back.is_some());
                scene["mediaSettings"] = json!({ "colourWas": colour_was, "idleWas": idle_was, "lineAfterMs": line_changed, "lineBackAfterMs": line_back, "idleAfterMs": idle_changed, "idleBackAfterMs": idle_back });
            }
            press(382.0, 126.0 + 52.0 * row as f32);
            // The buttons for the widening and narrowing delays, by setting: anında / 150 /
            // 300 / 500 ms and anında / 120 / 300 / 600 ms.
            let open_x = [842.0, 908.0, 974.0, 1042.0];
            let close_x = [841.0, 908.0, 974.0, 1042.0];
            let hover_was = saved_hover().filter(Value::is_object).unwrap_or(json!({}));
            let was_on = hover_was["on"].as_bool().unwrap_or(true);
            let was_open = hover_was["open"].as_u64().unwrap_or(0).min(3) as usize;
            let was_close = hover_was["close"].as_u64().unwrap_or(1).min(3) as usize;
            if !was_on {
                press(1054.0, 324.0);
            }
            press(open_x[3], 386.0);
            let slow_saved = wait_until(3000, || saved_hover().is_some_and(|set| set["open"] == json!(3)));
            // With this page open the dock is being edited, and then no tile widens: the
            // window goes down to the taskbar for each widening check, and comes back.
            let page_away = |run: &Run, away: bool| unsafe {
                use windows::Win32::UI::WindowsAndMessaging::SW_RESTORE;
                if away {
                    let _ = ShowWindow(window, SW_MINIMIZE);
                } else {
                    let _ = ShowWindow(window, SW_RESTORE);
                    let _ = SetForegroundWindow(window);
                }
                wait_until(2000, || edit_state(&run.folder)["editing"] == json!(!away));
                sleep(250);
            };
            page_away(run, true);
            glide(away, tile);
            sleep(200);
            let early = system_wide(run);
            let widened = wait_until(1500, || system_wide(run));
            unsafe {
                let _ = SetCursorPos(away.0, away.1);
            }
            let narrowed = wait_until(2000, || !system_wide(run));
            page_away(run, false);
            press(1054.0, 324.0);
            let off_saved = wait_until(3000, || saved_hover().is_some_and(|set| set["on"] == json!(false)));
            page_away(run, true);
            glide(away, tile);
            let stayed = wait_until(1000, || system_wide(run)).is_none();
            unsafe {
                let _ = SetCursorPos(away.0, away.1);
            }
            page_away(run, false);
            press(1054.0, 324.0);
            press(open_x[was_open], 386.0);
            press(close_x[was_close], 448.0);
            if !was_on {
                press(1054.0, 324.0);
            }
            let back = wait_until(3000, || {
                saved_hover().is_some_and(|set| set["on"] == json!(was_on) && set["open"] == json!(was_open) && set["close"] == json!(was_close))
            });
            run.check("hover", "the Widgets page did not open", widgets_page.is_some());
            run.check("hover", "the slower widening was not saved", slow_saved.is_some());
            run.check("hover", "the system tile widened before its 500 ms", !early);
            run.check("hover", "the system tile did not widen after its delay", widened.is_some());
            run.check("hover", "the system tile did not narrow", narrowed.is_some());
            run.check("hover", "widening could not be turned off", off_saved.is_some());
            run.check("hover", "the system tile widened though widening was off", stayed);
            run.check("hover", "the hover settings could not be put back", back.is_some());
            hover = json!({ "row": row, "early": early, "widenedAfterMs": widened, "narrowedAfterMs": narrowed, "stayedNarrow": stayed, "backAfterMs": back });
        } else {
            run.errors.push("hover: the system tile or its row on the Widgets page was not found".into());
        }
        scene["hover"] = hover;
        // A setting goes to the dock and into settings.json (half a second later): on the
        // Davranış page, "Dock'u kilitle" is turned on, checked, and turned off again.
        let saved_lock = || -> Option<bool> {
            let text = std::fs::read_to_string(paths::data_dir().join("settings.json")).ok()?;
            let value: Value = serde_json::from_str(&text).ok()?;
            value["prefs"]["behaviour.lock"].as_bool()
        };
        click(rect.left + (73.0 * scale) as i32, rect.top + (247.0 * scale) as i32);
        let behaviour = wait_until(3000, || logged("Settings page shown: behaviour").is_some());
        sleep(300);
        let was = saved_lock().unwrap_or(false);
        let lock = (rect.left + (1050.0 * scale) as i32, rect.top + (278.0 * scale) as i32);
        click(lock.0, lock.1);
        let saved = wait_until(3000, || saved_lock() == Some(!was));
        let lock_reached = wait_until(1000, || logged(&format!("lock: {},", !was)).is_some());
        probe::capture([rect.left, rect.top, rect.right, rect.bottom], &run.folder.join("settings-behaviour.bmp"));
        click(lock.0, lock.1);
        let restored = wait_until(3000, || saved_lock() == Some(was));
        run.check("settings", "a setting changed on a page was not saved", behaviour.is_some() && saved.is_some());
        run.check("settings", "\"Dock'u kilitle\" did not reach the dock", lock_reached.is_some());
        run.check("settings", "the setting could not be put back", restored.is_some());
        scene["savedAfterMs"] = json!(saved);
        // "Animasyonlar" off: the dock moves at once (motion 2); then as it was.
        let saved_motion = || saved_prefs()["behaviour.motion"].as_bool();
        let motion_was = saved_motion().unwrap_or(true);
        let motion_switch = (rect.left + (626.0 * scale) as i32, rect.top + (485.0 * scale) as i32);
        click(motion_switch.0, motion_switch.1);
        let still = if motion_was { wait_until(3000, || logged("motion: 2,").is_some()) } else { wait_until(3000, || saved_motion() == Some(true)) };
        sleep(300);
        click(motion_switch.0, motion_switch.1);
        let motion_back = wait_until(3000, || saved_motion() == Some(motion_was));
        run.check("settings", "\"Animasyonlar\" did not reach the dock", still.is_some());
        run.check("settings", "\"Animasyonlar\" could not be put back", motion_back.is_some());
        scene["motion"] = json!({ "was": motion_was, "afterMs": still, "backAfterMs": motion_back });
        // Hiding. "Hep": the bar slides away, the window becomes the strip along the edge and
        // no strip of the screen is kept; the pointer on the edge brings the bar back and it
        // goes again once the pointer left. "Akıllı": a window over the bar sends it away.
        // Then back to what it was (with the same work area if that was "Kapalı").
        let saved_hide = || -> Option<u64> {
            let text = std::fs::read_to_string(paths::data_dir().join("settings.json")).ok()?;
            let value: Value = serde_json::from_str(&text).ok()?;
            value["prefs"]["behaviour.hide"].as_u64()
        };
        let hide_was = saved_hide().unwrap_or(0).min(2) as usize;
        let shown_state = probe::take();
        let full = height(&shown_state);
        let hidden_now = |state: &probe::Probe| state.dock_rect.is_some_and(|rect| rect[3] - rect[1] <= 4);
        let mut hiding = json!({ "was": hide_was });
        if let (0, Some(bar)) = (hide_was, shown_state.dock_rect) {
            let modes = [at(518.0, 136.0), at(574.0, 136.0), at(624.0, 136.0)];
            let middle = ((bar[0] + bar[2]) / 2, bar[3]);
            let inside = ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
            // The docks on the other screens hide too, but each comes back only for the
            // pointer on its own screen's edge.
            let mirrors_before = mirror_windows();
            let all_away = |rects: &[[i32; 4]]| !rects.is_empty() && rects.iter().all(|rect| rect[3] - rect[1] <= 4);
            click(modes[2].0, modes[2].1);
            let always_hid = wait_until(4000, || {
                let now = probe::take();
                hidden_now(&now) && now.dock_rect.is_some_and(|rect| now.work_area[3] == rect[3])
            });
            let mirrors_hid = (!mirrors_before.is_empty()).then(|| wait_until(3000, || all_away(&mirror_windows()))).flatten();
            let gone = probe::take();
            unsafe {
                let _ = SetCursorPos(middle.0, middle.1 - 1);
            }
            let came = wait_until(2000, || height(&probe::take()) == full);
            sleep(300);
            let mirrors_stayed = all_away(&mirror_windows());
            if let Some(rect) = probe::take().dock_rect {
                probe::capture([rect[0], rect[1] - 20, rect[2], rect[3]], &run.folder.join("hiding-revealed.bmp"));
            }
            let mirror_came = mirrors_before.first().and_then(|other| {
                unsafe {
                    let _ = SetCursorPos((other[0] + other[2]) / 2, other[3] - 1);
                }
                wait_until(2000, || mirror_windows().iter().any(|rect| rect[3] - rect[1] == other[3] - other[1]))
            });
            unsafe {
                let _ = SetCursorPos(inside.0, inside.1);
            }
            let went_again = wait_until(3000, || hidden_now(&probe::take()));
            let mirrors_went = (!mirrors_before.is_empty()).then(|| wait_until(3000, || all_away(&mirror_windows()))).flatten();
            if !mirrors_before.is_empty() {
                run.check("hiding", "the docks on the other screens did not hide with \"Hep\"", mirrors_hid.is_some());
                run.check("hiding", "the pointer on the main screen's edge brought the other screens' docks back too", mirrors_stayed);
                run.check("hiding", "the pointer on another screen's edge did not bring its dock back", mirror_came.is_some());
                run.check("hiding", "the other screen's dock did not hide again after the pointer left", mirrors_went.is_some());
            }
            // Smart, with a window over the bar: the pointer brings the bar up, and once it
            // left the bar goes again because the window is still there.
            click(modes[1].0, modes[1].1);
            let cover = open_test_window_at(middle.0 - 300, middle.1 - 250, 600, 400);
            unsafe {
                let _ = SetCursorPos(middle.0, middle.1 - 1);
            }
            let smart_came = wait_until(2000, || height(&probe::take()) == full);
            unsafe {
                let _ = SetCursorPos(inside.0, inside.1);
            }
            let smart_hid = wait_until(4000, || hidden_now(&probe::take()));
            if let Some(cover) = cover {
                unsafe {
                    let _ = DestroyWindow(cover);
                }
            }
            click(modes[0].0, modes[0].1);
            let back = wait_until(3000, || {
                let now = probe::take();
                height(&now) == full && now.work_area == shown_state.work_area
            });
            // Written half a second after the last change.
            wait_until(3000, || saved_hide().unwrap_or(0) == 0);
            run.check("hiding", "the bar did not hide with \"Hep\" (or the screen strip stayed)", always_hid.is_some());
            run.check("hiding", "the pointer on the screen's edge did not bring the bar back", came.is_some());
            run.check("hiding", "the bar did not hide again after the pointer left", went_again.is_some());
            run.check("hiding", "\"Akıllı\": the pointer on the edge did not bring the bar back", smart_came.is_some());
            run.check("hiding", "\"Akıllı\" did not hide the bar under a window", smart_hid.is_some());
            run.check("hiding", "the bar did not come back with \"Kapalı\" and the same work area", back.is_some());
            hiding = json!({
                "was": hide_was, "hidAfterMs": always_hid, "hiddenRect": gone.dock_rect, "hiddenWorkArea": gone.work_area,
                "cameAfterMs": came, "wentAgainAfterMs": went_again, "smartCameAfterMs": smart_came, "smartHidAfterMs": smart_hid, "backAfterMs": back,
                "otherScreens": { "docks": mirrors_before.len(), "hidAfterMs": mirrors_hid, "stayedAway": mirrors_stayed, "cameAfterMs": mirror_came, "wentAfterMs": mirrors_went }
            });
        } else {
            run.errors.push(format!("hiding: not tried (hiding was {hide_was} before the test, or no dock)"));
        }
        scene["hiding"] = hiding;
        // App colours: with "Varsayılan renk" for apps not on the list, the dock takes those
        // colours while the test's own window fills the screen, and lets them go once it
        // closed. Then the setting goes back to what it was.
        let count_logged = |needle: &str| -> usize {
            log_since(log_from).lines().filter(|line| line.contains(needle)).count()
        };
        let prefs_now = saved_prefs();
        let rest_was = prefs_now["apps.rest"].as_u64().unwrap_or(0);
        let saved_rest = || saved_prefs()["apps.rest"].as_u64().unwrap_or(0);
        let mut colours = json!({ "restWas": rest_was });
        if prefs_now["apps.on"].as_bool().unwrap_or(true) && prefs_now["behaviour.hide"].as_u64().unwrap_or(0) != 1 {
            let rgb = |key: &str| -> (u8, u8, u8) {
                let text = prefs_now[key].as_str().unwrap_or("#1C1C20").trim_start_matches('#').to_string();
                let part = |at: usize| u8::from_str_radix(text.get(at..at + 2).unwrap_or("1C"), 16).unwrap_or(0x1C);
                (part(0), part(2), part(4))
            };
            let (bar, back) = (rgb("apps.restBar"), rgb("apps.restBack"));
            let expected = format!("App colours: Some(Paint {{ bar: {bar:?}, back: {back:?} }})");
            let press = |x: f32, y: f32| {
                let (x, y) = at(x, y);
                click(x, y);
                sleep(250);
            };
            press(73.0, 379.0);
            // Clear glass from the Themes page: the bar is drawn without the blur behind it
            // (or with it, if the user has clear glass); then the user's choice comes back.
            let clear_was = saved_prefs()["themes.glass"].as_u64() == Some(1);
            let (there, back_there) = if clear_was { (981.0, 1041.0) } else { (1041.0, 981.0) };
            press(there, 373.0);
            let glass_switched = wait_until(3000, || logged(&format!("clear: {},", !clear_was)).is_some());
            sleep(300);
            if let Some(bar) = probe::take().dock_rect {
                probe::capture(bar, &run.folder.join(if clear_was { "glass-frosted.bmp" } else { "glass-clear.bmp" }));
            }
            press(back_there, 373.0);
            let glass_back = wait_until(3000, || saved_prefs()["themes.glass"].as_u64() == Some(clear_was as u64));
            run.check("themes", "the Themes page's glass choice did not reach the dock", glass_switched.is_some());
            run.check("themes", "the glass choice could not be put back", glass_back.is_some());
            scene["glass"] = json!({ "clearWas": clear_was, "switchedAfterMs": glass_switched, "backAfterMs": glass_back });
            // The grain switch just below: on (a picture of it), or off if the user has it on;
            // then the user's choice comes back.
            let grain_was = saved_prefs()["themes.grain"].as_bool().unwrap_or(false);
            let grain_amount = saved_prefs()["themes.grainAmount"].as_f64().unwrap_or(6.0).clamp(1.0, 20.0);
            let grain_needle = if grain_was { "grain: 0,".to_string() } else { format!("grain: {},", (grain_amount * 255.0 / 100.0).round() as u8) };
            press(1046.0, 436.0);
            let grain_switched = wait_until(3000, || logged(&grain_needle).is_some());
            sleep(300);
            if let Some(bar) = probe::take().dock_rect {
                probe::capture(bar, &run.folder.join(if grain_was { "grain-off.bmp" } else { "grain-on.bmp" }));
            }
            press(1046.0, 436.0);
            let grain_back = wait_until(3000, || saved_prefs()["themes.grain"].as_bool().unwrap_or(false) == grain_was);
            run.check("themes", "the grain switch did not reach the dock", grain_switched.is_some());
            run.check("themes", "the grain switch could not be put back", grain_back.is_some());
            scene["grain"] = json!({ "was": grain_was, "switchedAfterMs": grain_switched, "backAfterMs": grain_back });
            press(73.0, 458.0);
            let page = wait_until(3000, || logged("Settings page shown: themes-apps").is_some());
            if rest_was == 0 {
                press(458.0, 461.0);
            }
            let rest_on = wait_until(3000, || saved_rest() == 1);
            let painted_before = count_logged(&expected);
            let any_before = count_logged("App colours:");
            let filler = open_test_window_at(200, 200, 800, 600);
            if let Some(filler) = filler {
                unsafe {
                    let _ = ShowWindow(filler, SW_MAXIMIZE);
                }
            }
            let painted = wait_until(3000, || count_logged(&expected) > painted_before);
            sleep(400);
            if let Some(bar) = probe::take().dock_rect {
                probe::capture([bar[0], bar[1] - 20, bar[2], bar[3]], &run.folder.join("app-colours.bmp"));
            }
            // A window ending a pixel short of the dock, as Steam's does: the line between
            // them takes the strip's colour.
            let mut short = None;
            if let Some(filler) = filler {
                use windows::Win32::Foundation::RECT;
                use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
                use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER, SW_RESTORE};
                unsafe {
                    let _ = ShowWindow(filler, SW_RESTORE);
                    sleep(300);
                    let (mut rect, mut frame) = (RECT::default(), RECT::default());
                    let _ = GetWindowRect(filler, &mut rect);
                    let _ = DwmGetWindowAttribute(filler, DWMWA_EXTENDED_FRAME_BOUNDS, &mut frame as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32);
                    let work = probe::primary_monitor().1;
                    let (left, top, right, bottom) = (frame.left - rect.left, frame.top - rect.top, rect.right - frame.right, rect.bottom - frame.bottom);
                    let _ = SetWindowPos(filler, None, work.left - left, work.top - top, work.right - work.left + left + right, work.bottom - 1 - work.top + top + bottom, SWP_NOACTIVATE | SWP_NOZORDER);
                }
                short = wait_until(3000, || logged("stops 1 pixel(s) short of the dock").is_some());
                sleep(500);
                if let Some(bar) = probe::take().dock_rect {
                    probe::capture([bar[0], bar[1] - 12, bar[0] + 400, bar[1] + 12], &run.folder.join("app-colours-gap.bmp"));
                }
            }
            run.check("colours", "the line under a window a pixel short of the dock was not covered", filler.is_none() || short.is_some());
            let any_painted = count_logged("App colours:");
            if let Some(filler) = filler {
                unsafe {
                    let _ = DestroyWindow(filler);
                }
            }
            let let_go = wait_until(3000, || count_logged("App colours:") > any_painted);
            if rest_was == 0 {
                press(341.0, 461.0);
            }
            let rest_back = wait_until(3000, || saved_rest() == rest_was);
            run.check("colours", "the App colours page did not open", page.is_some());
            run.check("colours", "\"Varsayılan renk\" was not saved", rest_on.is_some());
            run.check("colours", &format!("the dock did not take the default colours under a window filling the screen ({expected})"), painted.is_some());
            run.check("colours", "the dock kept the colours after the window closed", let_go.is_some());
            run.check("colours", "the App colours setting could not be put back", rest_back.is_some());
            colours = json!({ "restWas": rest_was, "paintedAfterMs": painted, "shortAfterMs": short, "letGoAfterMs": let_go, "before": any_before, "backAfterMs": rest_back });
            unsafe {
                let _ = SetForegroundWindow(window);
            }
            sleep(200);
        }
        scene["colours"] = colours;
        scene["screens"] = other_screen_docks(run, &at, &logged);
        unsafe {
            let _ = SetForegroundWindow(window);
        }
        sleep(200);
        // The Preferences page's clock: another format reaches the dock (its clock tile is
        // drawn anew), then the user's own comes back.
        {
            let (x, y) = at(63.0, 684.0);
            click(x, y);
            let page = wait_until(3000, || logged("Settings page shown: prefs").is_some());
            sleep(300);
            let clock_was = saved_prefs()["prefs.clock"].as_u64().unwrap_or(0).min(2);
            let button_x = [333.0, 420.0, 485.0];
            let other = if clock_was == 2 { 1 } else { 2 };
            let (x, y) = at(button_x[other], 251.0);
            click(x, y);
            let changed = wait_until(3000, || logged(&format!("clock: {other}.")).is_some());
            sleep(400);
            if let Some(bar) = probe::take().dock_rect {
                probe::capture(bar, &run.folder.join("clock-format.bmp"));
            }
            let (x, y) = at(button_x[clock_was as usize], 251.0);
            click(x, y);
            let back = wait_until(3000, || saved_prefs()["prefs.clock"].as_u64().unwrap_or(0) == clock_was);
            run.check("settings", "the Preferences page's clock format did not reach the dock", page.is_some() && changed.is_some());
            run.check("settings", "the clock format could not be put back", back.is_some());
            scene["clockFormat"] = json!({ "was": clock_was, "afterMs": changed, "backAfterMs": back });
        }
        // So do the keys: Esc closes the window.
        press_escape();
        let mut closed = wait_until(3000, || find().is_none());
        let esc_closed = closed.is_some();
        if closed.is_none() {
            unsafe {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            closed = wait_until(3000, || find().is_none());
        }
        guard(0, None);
        let skipped = GUARD_SKIPPED.swap(0, std::sync::atomic::Ordering::SeqCst);
        run.check("settings", &format!("{skipped} clicks or keys were not sent: another window was in front (the machine was in use?)"), skipped == 0);
        scene["inputSkipped"] = json!(skipped);
        run.check("settings", "Esc did not close the settings window", esc_closed);
        let edit_off = wait_until(3000, || edit_state(&run.folder)["editing"] == json!(false));
        run.check("settings", "the dock was still being edited after the settings window closed", edit_off.is_some());
        scene["clickReachedAfterMs"] = json!(dock_page);
        scene["escClosed"] = json!(esc_closed);
        let gone = wait_until(15000, || dock_pid.map(probe::webview_processes).unwrap_or_default().is_empty());
        run.check("settings", "the settings window did not close", closed.is_some());
        run.check("settings", "WebView2 processes stayed after the window closed", gone.is_some());
        scene["rect"] = json!([rect.left, rect.top, rect.right, rect.bottom]);
        scene["children"] = json!(children);
        scene["webviewProcesses"] = json!(processes.len());
        scene["closedAfterMs"] = json!(closed);
        scene["processesGoneAfterMs"] = json!(gone);
    }
    run.scenes.push(scene);
}

/// What the dock logged since `from` (the log's length when the test started looking),
/// across a turn of the log: past 2 MB it becomes log.old.txt and a new one starts.
fn log_since(from: u64) -> String {
    let current = std::fs::read(paths::log_file()).unwrap_or_default();
    if current.len() as u64 >= from {
        return String::from_utf8_lossy(&current[from as usize..]).into_owned();
    }
    let old = std::fs::read(paths::log_file().with_extension("old.txt")).unwrap_or_default();
    let mut text = String::from_utf8_lossy(&old[(from as usize).min(old.len())..]).into_owned();
    text.push_str(&String::from_utf8_lossy(&current));
    text
}

/// Every screen but the main one: where it is and its work area just now.
fn other_screens() -> Vec<([i32; 4], [i32; 4])> {
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut windows::Win32::Foundation::RECT, found: LPARAM) -> windows::core::BOOL {
        let found = unsafe { &mut *(found.0 as *mut Vec<([i32; 4], [i32; 4])>) };
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() && info.dwFlags & 1 == 0 {
            let (screen, work) = (info.rcMonitor, info.rcWork);
            found.push(([screen.left, screen.top, screen.right, screen.bottom], [work.left, work.top, work.right, work.bottom]));
        }
        true.into()
    }
    let mut found = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut found as *mut _ as isize));
    }
    found
}

/// The docks on the other screens, as their windows are: visible ones only.
fn mirror_windows() -> Vec<[i32; 4]> {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;
    let mut found = Vec::new();
    let mut after: Option<HWND> = None;
    unsafe {
        while let Ok(window) = FindWindowExW(None, after, w!("HotDockMirror"), windows::core::PCWSTR::null()) {
            if window.is_invalid() {
                break;
            }
            after = Some(window);
            let mut rect = windows::Win32::Foundation::RECT::default();
            if IsWindowVisible(window).as_bool() && GetWindowRect(window, &mut rect).is_ok() {
                found.push([rect.left, rect.top, rect.right, rect.bottom]);
            }
        }
    }
    found
}

/// The docks on the other screens (with the settings window open): each screen the dock is
/// on for has one along its bottom that keeps its strip of the screen, it shows the same
/// apps as the main dock, a right click on it opens the dock's menu on that screen, and
/// (with Burak's two screens) the Screens page turns it off and on again.
fn other_screen_docks(run: &mut Run, at: &dyn Fn(f32, f32) -> (i32, i32), logged: &dyn Fn(&str) -> Option<String>) -> Value {
    let prefs = saved_prefs_root()["prefs"].clone();
    let new_screens = prefs["screens.newScreens"].as_bool().unwrap_or(true);
    let on_for = |screen: &[i32; 4]| prefs[format!("screens.dock.{}_{}", screen[0], screen[1]).as_str()].as_bool().unwrap_or(new_screens);
    let screens = other_screens();
    let expected: Vec<([i32; 4], [i32; 4])> = screens.iter().copied().filter(|(screen, _)| on_for(screen)).collect();
    let mut result = json!({ "screens": screens.len(), "expected": expected.len() });
    if expected.is_empty() {
        return result;
    }
    let hiding = prefs["behaviour.hide"].as_u64().unwrap_or(0) != 0;
    let along = |screen: &[i32; 4], rect: &[i32; 4]| rect[0] == screen[0] && rect[2] == screen[2] && rect[3] == screen[3];
    let placed = wait_until(3000, || {
        let windows = mirror_windows();
        expected.iter().all(|(screen, _)| windows.iter().any(|rect| along(screen, rect)))
    });
    let windows = mirror_windows();
    run.check("screens", &format!("not every other screen has its dock ({windows:?} for {expected:?})"), placed.is_some());
    let fresh = other_screens();
    let strips_kept = hiding
        || expected.iter().all(|(screen, _)| {
            let work = fresh.iter().find(|(other, _)| other == screen).map(|(_, work)| *work);
            let rect = windows.iter().find(|rect| along(screen, rect));
            matches!((work, rect), (Some(work), Some(rect)) if work[3] == rect[1])
        });
    run.check("screens", &format!("a dock on another screen does not keep its strip of the screen ({fresh:?})"), strips_kept);
    // The same apps as the main dock, unless the page asks for only those on the screen.
    let app_like = |cell: &Value| cell["kind"] == json!("app") || cell["kind"] == json!("group");
    let count_apps = |cells: &Value| cells.as_array().map_or(0, |cells| cells.iter().filter(|cell| app_like(cell)).count());
    let main_apps = shown_apps(run).iter().filter(|cell| app_like(cell)).count();
    let mirrors: Value = std::fs::read_to_string(run.folder.join("mirrors.json")).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Value::Null);
    let mirror_apps: Vec<usize> = mirrors.as_array().map(|list| list.iter().map(|mirror| count_apps(&mirror["cells"])).collect()).unwrap_or_default();
    if prefs["screens.apps"].as_u64().unwrap_or(0) == 0 {
        run.check("screens", &format!("a dock on another screen shows other apps ({mirror_apps:?} against {main_apps})"), !mirror_apps.is_empty() && mirror_apps.iter().all(|count| *count == main_apps));
    }
    // A right click on its empty part: the dock's menu, above it on that screen.
    let mut menu_ok = None;
    if let Some(rect) = windows.iter().find(|rect| along(&expected[0].0, rect)).copied() {
        right_click(rect[0] + 12, (rect[1] + rect[3]) / 2);
        let menu = wait_until(2000, || menu_rect().is_some()).and_then(|_| menu_rect());
        if let Some(menu) = menu {
            probe::capture([rect[0], menu[1] - 20, rect[2].min(rect[0] + 900), rect[3]], &run.folder.join("screens-menu.bmp"));
        }
        press_escape();
        wait_until(1000, || menu_rect().is_none());
        menu_ok = Some(menu.is_some_and(|menu| menu[0] >= rect[0] && menu[2] <= rect[2] && menu[3] <= rect[1] + 4));
        run.check("screens", &format!("a right click on the other screen's dock did not open the menu above it ({menu:?}, dock {rect:?})"), menu_ok == Some(true));
        probe::capture([rect[0], rect[1] - 20, rect[2], rect[3]], &run.folder.join("screens-dock.bmp"));
    }
    // Off and on again from the Screens page, with Burak's layout (the map's places are known).
    let mut toggled = Value::Null;
    if screens.len() == 1 && screens[0].0 == [-1920, 147, 0, 1227] {
        let (screen, work_before) = screens[0];
        let press = |x: f32, y: f32| {
            let (x, y) = at(x, y);
            click(x, y);
            sleep(300);
        };
        press(73.0, 335.0);
        let page = wait_until(3000, || logged("Settings page shown: screens").is_some());
        press(398.0, 187.0);
        press(1050.0, 267.0);
        let off = wait_until(4000, || {
            let work = other_screens().first().map(|(_, work)| *work);
            !mirror_windows().iter().any(|rect| along(&screen, rect)) && work.is_some_and(|work| work[3] == screen[3])
        });
        press(1050.0, 267.0);
        let on = wait_until(4000, || {
            let work = other_screens().first().map(|(_, work)| *work);
            mirror_windows().iter().any(|rect| along(&screen, rect)) && work == Some(work_before)
        });
        run.check("screens", "the Screens page did not open", page.is_some());
        run.check("screens", "turning the dock off for the other screen did not take it away and give the strip back", off.is_some());
        run.check("screens", "turning the dock on again for the other screen did not bring it back", on.is_some());
        toggled = json!({ "offAfterMs": off, "onAfterMs": on });
    }
    result = json!({ "screens": screens.len(), "expected": expected.len(), "windows": windows, "placedAfterMs": placed, "mirrorApps": mirror_apps, "mainApps": main_apps, "menuAbove": menu_ok, "toggled": toggled });
    result
}

/// The Widgets page's list as the page shows it: the saved one (or the default), with the
/// apps among the widgets where they always were if the list does not place them, and the
/// separators where the Dock page's old switches had them if the list is from before they
/// were items of their own.
fn page_order(prefs: &Value) -> Vec<String> {
    let mut order: Vec<String> = prefs["widgets.dock"]
        .as_array()
        .map(|list| list.iter().filter_map(|id| id.as_str().map(str::to_string)).collect())
        .unwrap_or_else(|| ["sep:1", "media", "claude", "apps", "system", "sep:2", "tray", "status", "clock"].iter().map(|id| id.to_string()).collect());
    if !order.iter().any(|id| id == "apps") {
        let at = order.iter().position(|id| ["system", "tray", "status", "clock"].contains(&id.as_str())).unwrap_or(order.len());
        order.insert(at, "apps".to_string());
    }
    if prefs["widgets.sepModel"].as_bool() != Some(true) && !order.iter().any(|id| id.starts_with("sep:")) {
        if prefs["dock.sepRight"].as_bool() != Some(false) {
            if let Some(at) = order.iter().position(|id| id == "tray") {
                order.insert(at, "sep:2".to_string());
            }
        }
        if prefs["dock.sepLeft"].as_bool() != Some(false) {
            order.insert(0, "sep:1".to_string());
        }
    }
    order
}

/// The settings file as the dock last wrote it.
fn saved_prefs_root() -> Value {
    let text = std::fs::read_to_string(paths::data_dir().join("settings.json")).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

/// One notch of the mouse wheel at a point of the screen (up if `up`).
fn wheel(x: i32, y: i32, up: bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_WHEEL;
    unsafe {
        let _ = SetCursorPos(x, y);
    }
    wait_until(150, || false);
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_WHEEL, mouseData: if up { 120 } else { -120i32 as u32 }, ..Default::default() } },
    };
    unsafe {
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

/// The network and sound tile: it says what Windows says, and the wheel over it moves the
/// volume by 2 percent a notch. The volume is put back exactly as it was.
fn status(run: &mut Run, dock: [i32; 4]) {
    let Some(cell) = shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("status")) else {
        run.errors.push("status: the dock has no network and sound tile".into());
        return;
    };
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let x = dock[0] + cell["x"].as_i64().unwrap_or(0) as i32;
    let y = (dock[1] + dock[3]) / 2;
    probe::capture([x - 80, dock[1] - 6, x + 80, dock[3]], &run.folder.join("status.bmp"));
    let original = hotdock::status::speakers_level();
    let mut scene = json!({ "name": "status", "network": cell["network"], "internet": cell["internet"], "bars": cell["bars"], "volume": cell["volume"], "muted": cell["muted"], "exact": original });
    run.check("status", "the tile shows no volume though Windows has speakers", original.is_none() || cell["volume"].is_number());
    if let Some(original) = original {
        let shown = |run: &Run| {
            shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("status")).and_then(|cell| cell["volume"].as_f64())
        };
        let percent = (original * 100.0).round() as f64;
        run.check("status", &format!("the tile says {:?}%, Windows {percent}%", shown(run)), shown(run) == Some(percent));
        let mut before = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut before);
        }
        // Up first, unless it is nearly full.
        let up = percent <= 97.0;
        let expected = if up { percent + 2.0 } else { percent - 2.0 };
        wheel(x, y, up);
        let moved = wait_until(2000, || shown(run) == Some(expected));
        run.check("status", &format!("a notch of the wheel did not move the volume to {expected}% (it says {:?})", shown(run)), moved.is_some());
        scene["wheelAfterMs"] = json!(moved);
        hotdock::status::set_speakers_level(original);
        let back = wait_until(2000, || shown(run) == Some(percent));
        run.check("status", "the tile did not follow the volume being put back", back.is_some());
        let exact = hotdock::status::speakers_level();
        run.check("status", &format!("the volume was not put back exactly ({exact:?} instead of {original})"), exact.is_some_and(|exact| (exact - original).abs() < 0.0005));
        unsafe {
            let _ = SetCursorPos(before.x, before.y);
        }
    }
    run.scenes.push(scene);
}

/// What the test icon's app heard: the event of each message the dock sent it.
static TRAY_EVENTS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
const TRAY_CALLBACK: u32 = 0x8000 + 9;
const TRAY_TIP: &str = "HotDock test icon";

unsafe extern "system" fn tray_window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == TRAY_CALLBACK {
        // Version 4: the event in the low word.
        if let Ok(mut events) = TRAY_EVENTS.lock() {
            events.push((lparam.0 & 0xFFFF) as u32);
        }
        return LRESULT(0);
    }
    DefWindowProcW(window, message, wparam, lparam)
}

fn tray_events() -> Vec<u32> {
    TRAY_EVENTS.lock().map(|events| events.clone()).unwrap_or_default()
}

/// Where the notification area's panel is, while it is shown.
fn tray_panel_rect() -> Option<[i32; 4]> {
    unsafe {
        let panel = FindWindowW(w!("HotDockTrayPanel"), windows::core::PCWSTR::null()).ok()?;
        if !IsWindowVisible(panel).as_bool() {
            return None;
        }
        let mut rect = windows::Win32::Foundation::RECT::default();
        GetWindowRect(panel, &mut rect).ok()?;
        Some([rect.left, rect.top, rect.right, rect.bottom])
    }
}

fn tray_cell(run: &Run) -> Option<Value> {
    shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("tray"))
}

/// The notification area: an icon of our own reaches the dock, the arrow opens the panel
/// with it, clicks on it reach us as they would from the Windows taskbar, and it goes away
/// when removed.
fn tray(run: &mut Run, dock: [i32; 4]) {
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION, NOTIFYICONDATAW,
        NOTIFYICON_VERSION_4,
    };
    use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, IDI_APPLICATION, WM_CONTEXTMENU, WM_LBUTTONUP, WM_RBUTTONUP, WM_USER};
    let window = unsafe {
        let instance = GetModuleHandleW(None).ok();
        let class = WNDCLASSW {
            lpfnWndProc: Some(tray_window_proc),
            hInstance: instance.map(Into::into).unwrap_or_default(),
            lpszClassName: w!("HotDockTestTray"),
            ..Default::default()
        };
        RegisterClassW(&class);
        // Never shown, as the windows behind most tray icons.
        CreateWindowExW(WINDOW_EX_STYLE(0), w!("HotDockTestTray"), w!(""), Default::default(), 0, 0, 0, 0, None, None, instance.map(Into::into), None).ok()
    };
    let Some(window) = window else {
        run.errors.push("tray: the test window could not be opened".into());
        return;
    };
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 7,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: TRAY_CALLBACK,
        hIcon: unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default(),
        ..Default::default()
    };
    for (slot, unit) in data.szTip.iter_mut().zip(TRAY_TIP.encode_utf16()) {
        *slot = unit;
    }
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool();
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    let versioned = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) }.as_bool();
    run.check("tray", "Windows did not take the test icon", added);
    let mut scene = json!({ "name": "tray", "added": added, "versioned": versioned });
    let ours = |run: &Run| {
        tray_cell(run)
            .and_then(|cell| cell["icons"].as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .find(|icon| icon["tip"] == json!(TRAY_TIP))
    };
    let listed = wait_until(3000, || ours(run).is_some());
    run.check("tray", "the dock did not list the test icon", listed.is_some());
    scene["listedAfterMs"] = json!(listed);
    scene["tips"] = json!(tray_cell(run).and_then(|cell| cell["icons"].as_array().map(|icons| icons.iter().map(|icon| icon["tip"].clone()).collect::<Vec<_>>())));
    let mut before = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut before);
    }
    if let Some(tile) = tray_cell(run) {
        let at = (dock[0] + tile["x"].as_i64().unwrap_or(0) as i32, (dock[1] + dock[3]) / 2);
        probe::capture([at.0 - 60, dock[1] - 6, at.0 + 160, dock[3]], &run.folder.join("tray-tile.bmp"));
        click(at.0, at.1);
        let opened = wait_until(2000, || tray_panel_rect().is_some() && ours(run).is_some_and(|icon| icon["rect"].is_array()));
        run.check("tray", "the arrow did not open the panel with the test icon on it", opened.is_some());
        scene["panelAfterMs"] = json!(opened);
        if let Some(rect) = ours(run).and_then(|icon| icon["rect"].as_array().cloned()) {
            let number = |index: usize| rect.get(index).and_then(|value| value.as_i64()).unwrap_or(0) as i32;
            let centre = ((number(0) + number(2)) / 2, (number(1) + number(3)) / 2);
            if let Ok(mut events) = TRAY_EVENTS.lock() {
                events.clear();
            }
            click(centre.0, centre.1);
            let selected = wait_until(2000, || tray_events().contains(&WM_USER));
            run.check("tray", "a click on the icon did not reach its app", selected.is_some() && tray_events().contains(&WM_LBUTTONUP));
            // Resting there: the plate and the tip.
            wait_until(800, || false);
            if let Some(panel) = tray_panel_rect() {
                probe::capture([panel[0] - 120, panel[1] - 60, panel[2] + 120, dock[3]], &run.folder.join("tray-panel.bmp"));
                scene["panel"] = json!([panel[2] - panel[0], panel[3] - panel[1]]);
            }
            right_click(centre.0, centre.1);
            let menu = wait_until(2000, || tray_events().contains(&WM_CONTEXTMENU));
            run.check("tray", "a right click on the icon did not ask its app for its menu", menu.is_some() && tray_events().contains(&WM_RBUTTONUP));
            scene["events"] = json!(tray_events().iter().map(|event| format!("{event:#x}")).collect::<Vec<_>>());
        }
        press_escape();
        let closed = wait_until(2000, || tray_panel_rect().is_none());
        run.check("tray", "Esc did not close the panel", closed.is_some());
    }
    unsafe {
        let _ = SetCursorPos(before.x, before.y);
    }
    let deleted = unsafe { Shell_NotifyIconW(NIM_DELETE, &data) }.as_bool();
    let gone = wait_until(3000, || ours(run).is_none());
    run.check("tray", "the test icon stayed on the dock after it was removed", deleted && gone.is_some());
    unsafe {
        let _ = DestroyWindow(window);
    }
    run.scenes.push(scene);
}

/// Where the right-click menu is, while it is shown.
fn menu_rect() -> Option<[i32; 4]> {
    unsafe {
        let menu = FindWindowW(w!("HotDockMenu"), windows::core::PCWSTR::null()).ok()?;
        if !IsWindowVisible(menu).as_bool() {
            return None;
        }
        let mut rect = windows::Win32::Foundation::RECT::default();
        GetWindowRect(menu, &mut rect).ok()?;
        Some([rect.left, rect.top, rect.right, rect.bottom])
    }
}

fn right_click(x: i32, y: i32) {
    unsafe {
        let _ = SetCursorPos(x, y);
    }
    wait_until(150, || false);
    mouse(MOUSEEVENTF_RIGHTDOWN);
    wait_until(90, || false);
    mouse(MOUSEEVENTF_RIGHTUP);
}

/// The right-click menus: the one of an app, the one of the bar itself, and choosing an
/// entry with the keyboard.
fn menus(run: &mut Run, dock: [i32; 4]) {
    let Some(window) = open_test_window() else {
        run.errors.push("menus: the test window could not be opened".into());
        return;
    };
    let ours = |run: &Run| shown_apps(run).into_iter().find(|app| app["name"] == json!("hdtest"));
    let appeared = wait_until(4000, || ours(run).is_some_and(|app| app["windows"] == json!(1)));
    run.check("menus", "the dock did not show the test window", appeared.is_some());
    let mut scene = json!({ "name": "menus" });
    let mut before = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut before);
    }
    if let Some(app) = ours(run) {
        let cell = (dock[0] + app["x"].as_i64().unwrap_or(0) as i32, (dock[1] + dock[3]) / 2);
        // Opens the menu with a right click there and takes its picture.
        let open = |run: &mut Run, at: (i32, i32), what: &str| -> bool {
            right_click(at.0, at.1);
            let shown = wait_until(2000, || menu_rect().is_some());
            run.check("menus", &format!("{what}: no menu came up"), shown.is_some());
            wait_until(300, || false);
            if let Some(rect) = menu_rect() {
                probe::capture([rect[0] - 20, rect[1] - 20, rect[2] + 20, dock[3]], &run.folder.join(format!("menu-{what}.bmp")));
            }
            shown.is_some()
        };
        if open(run, cell, "app") {
            press_escape();
            run.check("menus", "app: Esc did not close the menu", wait_until(2000, || menu_rect().is_none()).is_some());
        }
        // An app with a jump list: Terminal's holds only its profiles, Explorer's the usual folders.
        let listed = ["Terminal", "File Explorer"]
            .iter()
            .find_map(|name| shown_apps(run).into_iter().find(|app| app["name"] == json!(name)));
        if let Some(app) = listed {
            if open(run, (dock[0] + app["x"].as_i64().unwrap_or(0) as i32, cell.1), "jumplist") {
                press_escape();
                run.check("menus", "jump list: Esc did not close the menu", wait_until(2000, || menu_rect().is_none()).is_some());
            }
        }
        // A free spot of the bar, well to the right of the apps.
        if open(run, (dock[2] - 300, cell.1), "bar") {
            press_escape();
            run.check("menus", "bar: Esc did not close the menu", wait_until(2000, || menu_rect().is_none()).is_some());
        }
        // The last entry of an app's menu closes its window.
        if open(run, cell, "choose") {
            press_key(VK_UP);
            wait_until(150, || false);
            press_key(VK_RETURN);
            let closed = wait_until(3000, || unsafe { !IsWindow(Some(window)).as_bool() });
            run.check("menus", "choosing \"Close window\" did not close the window", closed.is_some());
            run.check("menus", "the menu stayed after an entry was chosen", wait_until(1000, || menu_rect().is_none()).is_some());
            scene["closedAfterMs"] = json!(closed);
        }
    }
    unsafe {
        let _ = SetCursorPos(before.x, before.y);
        if IsWindow(Some(window)).as_bool() {
            let _ = DestroyWindow(window);
        }
    }
    let gone = wait_until(4000, || ours(run).is_none());
    run.check("menus", "the app stayed on the dock after its window closed", gone.is_some());
    run.scenes.push(scene);
}

/// Where the window-preview popup is, while it is shown: left, top, right, bottom and its DPI.
fn preview_rect() -> Option<([i32; 4], i32)> {
    unsafe {
        let popup = FindWindowW(w!("HotDockPreview"), windows::core::PCWSTR::null()).ok()?;
        if !IsWindowVisible(popup).as_bool() {
            return None;
        }
        let mut rect = windows::Win32::Foundation::RECT::default();
        GetWindowRect(popup, &mut rect).ok()?;
        Some(([rect.left, rect.top, rect.right, rect.bottom], GetDpiForWindow(popup) as i32))
    }
}

/// Moves the pointer in small steps, as a hand would.
fn glide(from: (i32, i32), to: (i32, i32)) {
    for step in 1..=10 {
        unsafe {
            let _ = SetCursorPos(from.0 + (to.0 - from.0) * step / 10, from.1 + (to.1 - from.1) * step / 10);
        }
        wait_until(15, || false);
    }
}

/// The window preview: it must stay while the pointer goes up to it, a click on it must bring
/// the window back, and its X must close the window.
fn previews(run: &mut Run, scene: &mut Value, window: HWND, cell: (i32, i32)) {
    let away = (cell.0, cell.1 - 700);
    // From the dock up into the preview; gives back the preview's place.
    let reach = |run: &mut Run, what: &str| -> Option<([i32; 4], i32)> {
        unsafe {
            let _ = SetCursorPos(away.0, away.1);
        }
        // Long enough for the dock to notice that the pointer left it.
        wait_until(450, || false);
        let closed = wait_until(1500, || preview_rect().is_none());
        run.check("previews", &format!("{what}: the preview stayed after the pointer left"), closed.is_some());
        unsafe {
            let _ = SetCursorPos(cell.0, cell.1);
        }
        let shown = wait_until(2000, || preview_rect().is_some());
        run.check("previews", &format!("{what}: the preview did not come up"), shown.is_some());
        let (rect, dpi) = preview_rect()?;
        glide(cell, ((rect[0] + rect[2]) / 2, (rect[1] + rect[3]) / 2));
        wait_until(700, || false);
        let stayed = preview_rect().is_some();
        run.check("previews", &format!("{what}: the preview closed while the pointer went up to it"), stayed);
        stayed.then_some((rect, dpi))
    };

    let size = |window: HWND| {
        let mut rect = windows::Win32::Foundation::RECT::default();
        unsafe {
            let _ = GetWindowRect(window, &mut rect);
        }
        [rect.right - rect.left, rect.bottom - rect.top]
    };
    // The window has only just been brought back by a click; let that finish first.
    wait_until(700, || false);
    let open_size = size(window);
    unsafe {
        let _ = ShowWindow(window, SW_MINIMIZE);
    }
    wait_until(600, || false);
    if let Some((rect, _)) = reach(run, "open") {
        probe::capture([rect[0] - 20, rect[1] - 20, rect[2] + 20, rect[3] + 20], &run.folder.join("preview.bmp"));
        click((rect[0] + rect[2]) / 2, (rect[1] + rect[3]) / 2 + 20);
        let back = wait_until(3000, || unsafe { !IsIconic(window).as_bool() && GetForegroundWindow() == window });
        run.check("previews", "a click on the preview did not bring the window back", back.is_some());
        run.check("previews", "the preview stayed after a click on it", wait_until(1000, || preview_rect().is_none()).is_some());
        wait_until(500, || false);
        run.check("previews", &format!("the window came back as {:?}, it was {open_size:?}", size(window)), size(window) == open_size);
        scene["previewOpenedAfterMs"] = json!(back);
    }
    if let Some((rect, dpi)) = reach(run, "close") {
        // The X sits in the card's top right corner.
        let inset = 22 * dpi / 96;
        glide(((rect[0] + rect[2]) / 2, (rect[1] + rect[3]) / 2), (rect[2] - inset, rect[1] + inset));
        wait_until(250, || false);
        probe::capture([rect[0] - 20, rect[1] - 20, rect[2] + 20, rect[3] + 20], &run.folder.join("preview-close.bmp"));
        click(rect[2] - inset, rect[1] + inset);
        let closed = wait_until(3000, || unsafe { !IsWindow(Some(window)).as_bool() });
        run.check("previews", "the X on the preview did not close the window", closed.is_some());
        run.check("previews", "the preview stayed after its only window closed", wait_until(1000, || preview_rect().is_none()).is_some());
        scene["previewClosedAfterMs"] = json!(closed);
    }
}

fn mouse(flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, ..Default::default() } },
    };
    unsafe {
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

/// Holds the left button at one point of the screen and lets go at another, moving there in steps.
fn drag(from: (i32, i32), to: (i32, i32)) {
    if !input_allowed(Some(from)) {
        return;
    }
    unsafe {
        let _ = SetCursorPos(from.0, from.1);
    }
    wait_until(120, || false);
    mouse(MOUSEEVENTF_LEFTDOWN);
    wait_until(80, || false);
    for step in 1..=24 {
        let x = from.0 + (to.0 - from.0) * step / 24;
        let y = from.1 + (to.1 - from.1) * step / 24;
        unsafe {
            let _ = SetCursorPos(x, y);
        }
        wait_until(14, || false);
    }
    wait_until(120, || false);
    mouse(MOUSEEVENTF_LEFTUP);
    wait_until(500, || false);
}

/// Dragging a pinned app to another place: the pins change order, and dragging it back restores it.
fn drag_reorder(run: &mut Run, dock: [i32; 4]) {
    let pinned = |run: &Run| -> Vec<(String, i32)> {
        shown_apps(run)
            .into_iter()
            .filter(|cell| cell["kind"] == json!("app") && cell["pinned"] == json!(true))
            .map(|cell| (cell["name"].as_str().unwrap_or("").to_owned(), cell["x"].as_i64().unwrap_or(0) as i32))
            .collect()
    };
    let before = pinned(run);
    if before.len() < 3 {
        return;
    }
    let y = (dock[1] + dock[3]) / 2;
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    // The first pin to the third place...
    drag((dock[0] + before[0].1, y), (dock[0] + before[2].1 + 4, y));
    let after = pinned(run);
    let names = |list: &[(String, i32)]| list.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>();
    let mut expected = names(&before);
    let first = expected.remove(0);
    expected.insert(2, first);
    run.check(
        "drag",
        &format!("after the drag the pins are {:?}, expected {:?}", names(&after), expected),
        names(&after) == expected,
    );
    // ...and back again, so the user's order is left as it was.
    if after.len() == before.len() {
        drag((dock[0] + after[2].1, y), (dock[0] + after[0].1 - 4, y));
    }
    let restored = pinned(run);
    run.check(
        "drag",
        &format!("after dragging back the pins are {:?}", names(&restored)),
        names(&restored) == names(&before),
    );
    unsafe {
        let _ = SetCursorPos(cursor.x, cursor.y);
    }
    run.scenes.push(json!({ "name": "drag", "before": names(&before), "after": names(&after), "restored": names(&restored) }));
}

/// An app that is not pinned moves too, as on the Windows taskbar, and keeps its place:
/// the test's own window is dragged to the front of the apps, closed and opened again, and
/// comes back at the front; then it is dragged back to the end.
fn drag_unpinned(run: &mut Run, dock: [i32; 4]) {
    let apps = |run: &Run| -> Vec<(String, i32)> {
        shown_apps(run)
            .into_iter()
            .filter(|cell| cell["kind"] == json!("app"))
            .map(|cell| (cell["name"].as_str().unwrap_or("").to_owned(), cell["x"].as_i64().unwrap_or(0) as i32))
            .collect()
    };
    let ours = |list: &[(String, i32)]| list.iter().position(|(name, _)| name == "hdtest");
    let Some(window) = open_test_window() else { return };
    let shown = wait_until(4000, || ours(&apps(run)).is_some());
    let before = apps(run);
    let (Some(_), Some(at)) = (shown, ours(&before)) else {
        unsafe {
            let _ = DestroyWindow(window);
        }
        return;
    };
    if before.len() < 3 {
        unsafe {
            let _ = DestroyWindow(window);
        }
        return;
    }
    let y = (dock[1] + dock[3]) / 2;
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    drag((dock[0] + before[at].1, y), (dock[0] + before[0].1 - 4, y));
    let moved = ours(&apps(run)) == Some(0);
    unsafe {
        let _ = DestroyWindow(window);
    }
    pump();
    let gone = wait_until(4000, || ours(&apps(run)).is_none());
    let again = open_test_window();
    let back = wait_until(4000, || ours(&apps(run)).is_some());
    let remembered = back.is_some() && ours(&apps(run)) == Some(0);
    // Back to the end, where a new app appears.
    let now = apps(run);
    if let (Some(first), Some(last)) = (now.first(), now.last()) {
        if ours(&now) == Some(0) {
            drag((dock[0] + first.1, y), (dock[0] + last.1 + 4, y));
        }
    }
    let at_end = ours(&apps(run)) == Some(apps(run).len().saturating_sub(1));
    if let Some(window) = again {
        unsafe {
            let _ = DestroyWindow(window);
        }
    }
    pump();
    unsafe {
        let _ = SetCursorPos(cursor.x, cursor.y);
    }
    run.check("dragUnpinned", "an app that is not pinned could not be dragged to the front", moved);
    run.check("dragUnpinned", "the app was not back where it had been dragged after it opened again", gone.is_some() && remembered);
    run.check("dragUnpinned", "the app could not be dragged back to the end", at_end);
    run.scenes.push(json!({ "name": "dragUnpinned", "before": before.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>(), "moved": moved, "remembered": remembered, "atEnd": at_end }));
}

/// Pictures of the widgets for the settings window's Gallery: the whole dock as it is, and
/// once more with each widget that widens widened under the pointer. Where every cell was
/// is written beside them (`shots`), so the tiles can be cut out afterwards.
fn gallery_shots(run: &mut Run) {
    let Some(dock) = probe::take().dock_rect else { return };
    let mut before = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut before);
        let _ = SetCursorPos(dock[0] + 40, dock[1] - 300);
    }
    wait_until(800, || false);
    let mut shots = json!({});
    probe::capture(dock, &run.folder.join("shot-normal.bmp"));
    shots["normal"] = json!(shown_apps(run));
    let y = (dock[1] + dock[3]) / 2;
    for kind in ["media", "claude", "system", "github"] {
        let cell = |run: &Run| shown_apps(run).into_iter().find(|cell| cell["kind"] == json!(kind));
        let Some(tile) = cell(run) else { continue };
        let x = dock[0] + tile["x"].as_i64().unwrap_or(0) as i32;
        glide((x, y - 200), (x, y));
        let widened = wait_until(1500, || cell(run).is_some_and(|cell| cell["expanded"] == json!(true)));
        wait_until(500, || false);
        if widened.is_some() {
            probe::capture(dock, &run.folder.join(format!("shot-{kind}-wide.bmp")));
            shots[kind] = json!(shown_apps(run));
        }
        unsafe {
            let _ = SetCursorPos(x, y - 300);
        }
        wait_until(2000, || cell(run).is_some_and(|cell| cell["expanded"] != json!(true)));
        wait_until(300, || false);
    }
    unsafe {
        let _ = SetCursorPos(before.x, before.y);
    }
    run.scenes.push(json!({ "name": "shots", "dock": dock, "shots": shots }));
}

/// The user's own windows that (nearly) fill the main screen while the dock is up: their
/// program's file name, class, whether maximized, window and visible frame, and the work
/// area, for App colours (a window must fill the work area for the dock to take its colour).
/// No titles are written.
fn big_windows(run: &mut Run) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowRect, IsZoomed};
    let mut list = Vec::new();
    for app in hotdock::tracker::snapshot() {
        let window = HWND(app.hwnd as _);
        unsafe {
            if IsIconic(window).as_bool() {
                continue;
            }
            let (mut rect, mut frame) = (RECT::default(), RECT::default());
            let _ = GetWindowRect(window, &mut rect);
            let _ = DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, &mut frame as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTOPRIMARY), &mut info);
            let work = info.rcWork;
            let (width, height) = (work.right - work.left, work.bottom - work.top);
            if (frame.right - frame.left) * 10 < width * 6 || (frame.bottom - frame.top) * 10 < height * 6 {
                continue;
            }
            let mut class = [0u16; 128];
            let length = GetClassNameW(window, &mut class).max(0) as usize;
            let file = app.exe.rsplit(['\\', '/']).next().unwrap_or("").to_string();
            let mut pid = 0u32;
            windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(window, Some(&mut pid));
            list.push(json!({
                "launchers": probe::launchers(pid, 3),
                "exe": file, "appId": app.app_id, "class": String::from_utf16_lossy(&class[..length]), "zoomed": IsZoomed(window).as_bool(),
                "rect": [rect.left, rect.top, rect.right, rect.bottom], "frame": [frame.left, frame.top, frame.right, frame.bottom],
                "work": [work.left, work.top, work.right, work.bottom],
            }));
        }
    }
    run.scenes.push(json!({ "name": "bigWindows", "windows": list }));
}

/// Groups of apps: one made from a pinned app's menu, a second app dragged onto it and held
/// there, its panel opened, renamed by typing, then broken up from its own menu. The user's
/// apps, pins and groups must be just as they were afterwards.
fn groups(run: &mut Run, dock: [i32; 4]) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_E, VK_S, VK_T};
    let y = (dock[1] + dock[3]) / 2;
    let sequence = |run: &Run| -> Vec<String> {
        shown_apps(run)
            .into_iter()
            .filter(|cell| cell["kind"] == json!("app") || cell["kind"] == json!("group"))
            .map(|cell| format!("{}:{}", cell["kind"].as_str().unwrap_or(""), cell["name"].as_str().unwrap_or("")))
            .collect()
    };
    let settings = || saved_prefs_root();
    // Where an app comes onto the bar next to groups at an end of the apps (new apps, and
    // apps taken out of a group): bars of apps (false) and groups (true), where it would
    // go, the tiles before and after the apps, and where it must go.
    let (no, yes) = (false, true);
    let rules: [(&[bool], usize, (bool, bool), usize); 9] = [
        (&[no, no, yes, yes], 4, (yes, yes), 2),
        (&[no, no, yes, yes], 3, (yes, yes), 2),
        (&[no, yes, no, yes], 2, (yes, yes), 2),
        (&[yes, yes, no, no], 1, (yes, yes), 2),
        (&[yes, no], 1, (yes, yes), 1),
        (&[no, no, yes], 3, (yes, no), 3),
        (&[no, yes], 2, (no, yes), 1),
        (&[no, yes, no], 2, (yes, yes), 2),
        (&[yes, no, no], 1, (no, yes), 1),
    ];
    for (bar, at, tiles, wanted) in rules {
        let got = hotdock::apps::edge_place(bar, at, tiles);
        run.check("groups", &format!("an app coming onto {bar:?} at {at} (tiles {tiles:?}) went to {got}, not {wanted}"), got == wanted);
    }
    // The test's own window, closed just before, is off the dock first.
    wait_until(4000, || !shown_apps(run).iter().any(|cell| cell["name"] == json!("hdtest")));
    let before = sequence(run);
    let pins_before = settings()["pins"].clone();
    let groups_before = settings()["groups"].clone();
    let known: Vec<u64> = groups_before.as_array().into_iter().flatten().filter_map(|group| group["id"].as_u64()).collect();
    let mut scene = json!({ "name": "groups", "before": before });
    // A pinned app with no window, and (for the drag) the pinned app with no window just
    // right of it.
    let cells = shown_apps(run);
    let quiet = |cell: &Value| cell["kind"] == json!("app") && cell["pinned"] == json!(true) && cell["windows"] == json!(0) && cell["name"] != json!("hdtest");
    // Two side by side if there are (the drags need them), else the first one alone.
    let pair = (0..cells.len().saturating_sub(1)).find(|&i| quiet(&cells[i]) && quiet(&cells[i + 1]));
    let Some(at) = pair.or_else(|| cells.iter().position(|cell| quiet(cell))) else {
        scene["skipped"] = json!("no pinned app without a window");
        run.scenes.push(scene);
        return;
    };
    let first = cells[at].clone();
    // Never an app with a window: the scene picks menu entries by place, and in an open
    // app's menu the last one closes its windows.
    let second = cells.get(at + 1).filter(|cell| quiet(cell)).cloned();
    let ours = |run: &Run| shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("group") && !known.contains(&cell["id"].as_u64().unwrap_or(0)));
    let x_of = |cell: &Value| dock[0] + cell["x"].as_i64().unwrap_or(0) as i32;
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }

    // "New group" is the last entry of a pinned app's menu while it has no window; it is
    // chosen only if it is (5).
    let log_from = std::fs::metadata(paths::log_file()).map(|m| m.len()).unwrap_or(0);
    right_click(x_of(&first), y);
    let menu = wait_until(2000, || menu_rect().is_some());
    scene["first"] = first["name"].clone();
    scene["menuAfterMs"] = json!(menu);
    wait_until(200, || false);
    if log_since(log_from).contains(", the last: 5.") {
        press_key(VK_UP);
        wait_until(150, || false);
        press_key(VK_RETURN);
    } else {
        press_key(VK_ESCAPE);
    }
    let made = wait_until(3000, || ours(run).is_some_and(|group| group["apps"] == json!([first["name"]])));
    run.check("groups", "\"New group\" in an app's menu did not make a group of it", menu.is_some() && made.is_some());
    scene["madeAfterMs"] = json!(made);
    if let Some(group) = ours(run) {
        let gx = x_of(&group);
        wait_until(300, || false);
        probe::capture([gx - 60, dock[1] - 6, gx + 60, dock[3]], &run.folder.join("group-tile.bmp"));
        // The app on its right, dragged onto the middle of the group and held there, goes
        // into it, as on iOS.
        if let Some(second) = &second {
            let sx = x_of(second);
            drag_and_hold((sx, y), (gx, y), 800);
            let added = wait_until(3000, || ours(run).is_some_and(|group| group["apps"] == json!([first["name"], second["name"]])));
            run.check("groups", "an app dragged onto the group and held there did not go into it", added.is_some());
            scene["addedAfterMs"] = json!(added);
            wait_until(300, || false);
            if let Some(group) = ours(run) {
                let gx = x_of(&group);
                probe::capture([gx - 60, dock[1] - 6, gx + 60, dock[3]], &run.folder.join("group-two.bmp"));
            }
        }
    }
    // A click opens its panel; Esc closes it.
    if let Some(group) = ours(run) {
        click(x_of(&group), y);
        let opened = wait_until(2000, || ours(run).is_some_and(|group| group["open"] == json!(true) && group["panel"].is_array()));
        run.check("groups", "a click on the group did not open its panel", opened.is_some());
        scene["panelAfterMs"] = json!(opened);
        wait_until(400, || false);
        if let Some(panel) = ours(run).and_then(|group| group["panel"].as_array().cloned()) {
            let number = |index: usize| panel.get(index).and_then(|value| value.as_i64()).unwrap_or(0) as i32;
            probe::capture([number(0) - 40, number(1) - 40, number(2) + 40, dock[3]], &run.folder.join("group-panel.bmp"));
            scene["panel"] = json!([number(2) - number(0), number(3) - number(1)]);
            scene["cells"] = ours(run).map(|group| group["cells"].clone()).unwrap_or(Value::Null);
        }
        press_escape();
        let closed = wait_until(2000, || ours(run).is_some_and(|group| group["open"] == json!(false)));
        run.check("groups", "Esc did not close the group's panel", closed.is_some());
    }
    // "Rename" (first in the group's menu): the name is typed over.
    if let Some(group) = ours(run) {
        right_click(x_of(&group), y);
        wait_until(2000, || menu_rect().is_some());
        press_key(VK_DOWN);
        wait_until(150, || false);
        press_key(VK_RETURN);
        let editing = wait_until(2000, || ours(run).is_some_and(|group| group["open"] == json!(true)));
        wait_until(300, || false);
        for key in [VK_T, VK_E, VK_S, VK_T] {
            press_key(key);
            wait_until(60, || false);
        }
        if let Some(group) = ours(run).filter(|group| group["panel"].is_array()) {
            let panel = group["panel"].as_array().cloned().unwrap_or_default();
            let number = |index: usize| panel.get(index).and_then(|value| value.as_i64()).unwrap_or(0) as i32;
            probe::capture([number(0) - 40, number(1) - 40, number(2) + 40, dock[3]], &run.folder.join("group-rename.bmp"));
        }
        press_key(VK_RETURN);
        let renamed = wait_until(3000, || ours(run).is_some_and(|group| group["name"] == json!("test")));
        run.check("groups", "the group's name could not be typed over", editing.is_some() && renamed.is_some());
        scene["renamedAfterMs"] = json!(renamed);
        press_escape();
        wait_until(1000, || ours(run).is_some_and(|group| group["open"] == json!(false)));
    }
    // "Gruptan çıkar" (last in a member's menu, in the panel): the app comes back on the
    // bar just after the group (where the group was, if that was its last app), or, in a
    // row of groups at an end of the apps next to the tiles, on the near side of that row.
    // Dragged onto the group and held, it goes back in; a group it emptied is gone.
    if let Some(group) = ours(run) {
        let members = group["apps"].as_array().map_or(0, Vec::len);
        let emptied = members < 2;
        let second = if emptied { first.clone() } else { second.clone().unwrap_or_else(|| first.clone()) };
        let bar_before = sequence(run);
        let tiles = edit_state(&run.folder)["tilesBesideApps"].clone();
        let tiles = (tiles[0].as_bool().unwrap_or(false), tiles[1].as_bool().unwrap_or(false));
        let group_item = format!("group:{}", group["name"].as_str().unwrap_or(""));
        let expected = bar_before.iter().position(|item| *item == group_item).map(|at| {
            let mut kinds: Vec<bool> = bar_before.iter().map(|item| item.starts_with("group:")).collect();
            if emptied {
                kinds.remove(at);
                hotdock::apps::edge_place(&kinds, at, tiles)
            } else {
                hotdock::apps::edge_place(&kinds, at + 1, tiles)
            }
        });
        let app_item = format!("app:{}", second["name"].as_str().unwrap_or(""));
        click(x_of(&group), y);
        wait_until(2000, || ours(run).is_some_and(|group| group["open"] == json!(true) && group["cells"].is_array()));
        wait_until(300, || false);
        let cell = ours(run).and_then(|group| group["cells"].as_array()?.iter().find(|cell| cell["name"] == second["name"]).cloned());
        let (mut came_out, mut placed, mut back, mut back_drag) = (None, None, None, Value::Null);
        if let Some(rect) = cell.and_then(|cell| cell["rect"].as_array().cloned()) {
            let number = |index: usize| rect.get(index).and_then(|value| value.as_i64()).unwrap_or(0) as i32;
            let log_from = std::fs::metadata(paths::log_file()).map(|m| m.len()).unwrap_or(0);
            right_click((number(0) + number(2)) / 2, (number(1) + number(3)) / 2);
            wait_until(2000, || menu_rect().is_some());
            wait_until(200, || false);
            // The last entry must be "Gruptan çıkar" (6); in an open app's menu it closes its
            // windows, so then nothing is chosen.
            if log_since(log_from).contains(", the last: 6.") {
                press_key(VK_UP);
                wait_until(150, || false);
                press_key(VK_RETURN);
            } else {
                press_key(VK_ESCAPE);
                run.errors.push("groups: the member's menu was not the expected one; nothing chosen".into());
            }
            came_out = wait_until(3000, || sequence(run).contains(&app_item));
            wait_until(300, || false);
            placed = sequence(run).iter().position(|item| *item == app_item);
            // Back into the group (the panel closes as the drag starts).
            let now = shown_apps(run);
            if let (false, Some(app), Some(group)) = (emptied, now.iter().find(|cell| cell["kind"] == json!("app") && cell["name"] == second["name"]), ours(run)) {
                back_drag = json!({
                    "from": x_of(app), "to": x_of(&group), "panelOpen": group["open"].clone(), "apps": group["apps"].clone(),
                    "under": window_at(x_of(app), y), "front": front_window(), "dockThread": dock_thread_state()
                });
                drag_and_hold((x_of(app), y), (x_of(&group), y), 800);
                back = wait_until(3000, || ours(run).is_some_and(|group| group["apps"] == json!([first["name"], second["name"]])));
                back_drag["after"] = ours(run).map(|group| group["apps"].clone()).unwrap_or(Value::Null);
            }
        }
        let group_gone = emptied && ours(run).is_none();
        run.check("groups", "\"Gruptan çıkar\" in the panel did not bring the app back on the bar", came_out.is_some());
        run.check("groups", &format!("the app taken out of the group came back at {placed:?}, not {expected:?} (bar {bar_before:?}, tiles {tiles:?})"), placed.is_some() && placed == expected);
        run.check("groups", "the app could not be dragged back into the group", emptied || back.is_some());
        run.check("groups", "the group its last app left stayed on the bar", !emptied || group_gone);
        scene["takenOut"] = json!({ "barBefore": bar_before, "tiles": [tiles.0, tiles.1], "emptied": emptied, "expected": expected, "placed": placed, "cameOutAfterMs": came_out, "backAfterMs": back, "backDrag": back_drag });
    }
    // "Ungroup" (last in the group's menu): its apps go back where it was.
    if let Some(group) = ours(run) {
        right_click(x_of(&group), y);
        wait_until(2000, || menu_rect().is_some());
        press_key(VK_UP);
        wait_until(150, || false);
        press_key(VK_RETURN);
        let gone = wait_until(3000, || ours(run).is_none());
        run.check("groups", "\"Ungroup\" did not break the group up", gone.is_some());
    }
    wait_until(500, || false);
    let after = sequence(run);
    run.check("groups", &format!("the apps are {after:?} afterwards, expected {before:?}"), after == before);
    run.check("groups", "the pinned apps changed", settings()["pins"] == pins_before);
    run.check("groups", "the user's groups changed", settings()["groups"] == groups_before || (groups_before.is_null() && settings()["groups"] == json!([])));
    unsafe {
        let _ = SetCursorPos(cursor.x, cursor.y);
    }
    scene["after"] = json!(after);
    run.scenes.push(scene);
}

/// The class of the top-level window at a point on the screen and whose it is (HotDock's,
/// this test's, or another program's).
fn window_at(x: i32, y: i32) -> Value {
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, WindowFromPoint, GA_ROOT};
    unsafe { describe_window(GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT)) }
}

/// What the dock's thread holds: the window with the mouse captured, the active one, the
/// focused one, and its flags (menu or move/size modes).
fn dock_thread_state() -> Value {
    use windows::Win32::UI::WindowsAndMessaging::{GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO};
    let Some(bar) = probe::dock_window() else { return Value::Null };
    unsafe {
        let thread = GetWindowThreadProcessId(bar, None);
        let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if GetGUIThreadInfo(thread, &mut info).is_err() {
            return Value::Null;
        }
        let name = |window: HWND| if window.is_invalid() { Value::Null } else { describe_window(window)["class"].clone() };
        json!({ "capture": name(info.hwndCapture), "active": name(info.hwndActive), "focus": name(info.hwndFocus), "flags": info.flags.0 })
    }
}

/// The window in front, described as `window_at` does.
fn front_window() -> Value {
    unsafe { describe_window(windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow()) }
}

fn describe_window(window: HWND) -> Value {
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowThreadProcessId};
    let mut class = [0u16; 128];
    let mut owner = 0u32;
    let length = unsafe {
        GetWindowThreadProcessId(window, Some(&mut owner));
        GetClassNameW(window, &mut class).max(0) as usize
    };
    let whose = if owner == std::process::id() {
        "test"
    } else if probe::processes().contains(&owner) {
        "hotdock"
    } else {
        "other"
    };
    json!({ "class": String::from_utf16_lossy(&class[..length]), "whose": whose })
}

/// Drags from one point to another, rests there for `hold` milliseconds, then lets go.
fn drag_and_hold(from: (i32, i32), to: (i32, i32), hold: u64) {
    unsafe {
        let _ = SetCursorPos(from.0, from.1);
    }
    wait_until(120, || false);
    mouse(MOUSEEVENTF_LEFTDOWN);
    wait_until(80, || false);
    for step in 1..=16 {
        let x = from.0 + (to.0 - from.0) * step / 16;
        unsafe {
            let _ = SetCursorPos(x, to.1);
        }
        wait_until(14, || false);
    }
    wait_until(hold, || false);
    mouse(MOUSEEVENTF_LEFTUP);
    wait_until(500, || false);
}

fn press_escape() {
    press_key(VK_ESCAPE);
}

/// Holds a key down or lets it go.
fn key(which: VIRTUAL_KEY, down: bool) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: which, dwFlags: if down { Default::default() } else { KEYEVENTF_KEYUP }, ..Default::default() },
        },
    };
    unsafe {
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

/// Shift and a click on a running app must open one more window of it. Tried on the
/// test itself: started by the dock, this program shows a window for a moment and ends.
fn one_more_window(run: &mut Run, dock: [i32; 4]) {
    let Some(window) = open_test_window() else {
        run.errors.push("oneMoreWindow: the test window could not be opened".into());
        return;
    };
    let ours = |run: &Run| shown_apps(run).into_iter().find(|app| app["name"] == json!("hdtest"));
    let windows = |run: &Run, count: i64| ours(run).is_some_and(|app| app["windows"].as_i64() == Some(count));
    let appeared = wait_until(4000, || windows(run, 1));
    run.check("oneMoreWindow", "the dock did not show the test window", appeared.is_some());
    let mut pointer = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pointer);
    }
    let mut scene = json!({ "name": "oneMoreWindow" });
    if let Some(app) = ours(run) {
        key(windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT, true);
        wait_until(80, || false);
        click(dock[0] + app["x"].as_i64().unwrap_or(0) as i32, (dock[1] + dock[3]) / 2);
        wait_until(80, || false);
        key(windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT, false);
        let opened = wait_until(6000, || windows(run, 2));
        run.check("oneMoreWindow", "Shift and a click did not open one more window", opened.is_some());
        // The second one ends by itself.
        let closed = wait_until(8000, || windows(run, 1));
        run.check("oneMoreWindow", "the extra window did not go away", closed.is_some());
        scene["openedAfterMs"] = json!(opened);
    }
    unsafe {
        let _ = SetCursorPos(pointer.x, pointer.y);
        let _ = DestroyWindow(window);
    }
    pump();
    let gone = wait_until(4000, || ours(run).is_none());
    run.check("oneMoreWindow", "the app stayed on the dock after its window closed", gone.is_some());
    run.scenes.push(scene);
}

fn press_key(which: VIRTUAL_KEY) {
    if !input_allowed(None) {
        return;
    }
    let key = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: which, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() },
        },
    };
    unsafe {
        SendInput(&[key(false), key(true)], std::mem::size_of::<INPUT>() as i32);
    }
}

/// The Start and Search buttons, several times over and at two speeds: a click opens the
/// panel, the next one closes it, and it stays closed.
fn panel_toggle(run: &mut Run, dock: [i32; 4], kind: &str, panel: hotdock::panels::Panel) {
    let is_open = || hotdock::panels::open() == Some(panel);
    let Some(button) = shown_apps(run).into_iter().find(|cell| cell["kind"] == json!(kind)) else {
        run.errors.push(format!("{kind}: the dock has no such button"));
        return;
    };
    let x = dock[0] + button["x"].as_i64().unwrap_or(0) as i32;
    let y = (dock[1] + dock[3]) / 2;
    let mut before = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut before);
    }
    let mut rounds = Vec::new();
    let mut placed = Vec::new();
    // How long the panel is left open, and how long closed, before the next click.
    for (round, (open_for, closed_for)) in [(700, 900), (250, 350), (120, 150), (700, 100)].into_iter().enumerate() {
        click(x, y);
        let opened = wait_until(4000, is_open);
        run.check(kind, &format!("round {round}: a click did not open the panel"), opened.is_some());
        wait_until(open_for, || false);
        // Where the panel is. It may lie over the button, and then a second click lands on
        // the panel and never reaches the dock.
        let mut place = windows::Win32::Foundation::RECT::default();
        unsafe {
            let _ = GetWindowRect(GetForegroundWindow(), &mut place);
        }
        let covers_button = x >= place.left && x < place.right && y >= place.top && y < place.bottom;
        run.check(kind, &format!("round {round}: the panel lies over its button on the bar"), !covers_button);
        placed.push(json!({ "panel": [place.left, place.top, place.right, place.bottom], "button": [x, y], "coversButton": covers_button }));
        click(x, y);
        let closed = wait_until(3000, || !is_open());
        run.check(kind, &format!("round {round}: a second click did not close the panel"), closed.is_some());
        let reopened = wait_until(closed_for, is_open);
        run.check(kind, &format!("round {round}: the panel opened again after the second click"), reopened.is_none());
        rounds.push(json!({ "openedAfterMs": opened, "closedAfterMs": closed, "reopened": reopened.is_some() }));
        if is_open() {
            press_escape();
            wait_until(600, || false);
        }
    }
    unsafe {
        let _ = SetCursorPos(before.x, before.y);
    }
    run.scenes.push(json!({ "name": kind, "rounds": rounds, "placed": placed, "dock": dock }));
}

fn scenes(run: &mut Run, baseline: &Probe) {
    let _ = std::fs::remove_file(paths::restarts_file());

    // 1. Start.
    let before = hotdock::tracker::snapshot();
    let Some(start_ms) = run.start_dock("start") else { return };
    let taskbars = run.settle("start", 8000);
    let state = probe::take();
    run.check_running("start", &state);
    // What the dock shows, as a picture of the screen and as a list.
    let pictured = state.dock_rect.is_some_and(|rect| probe::capture(rect, &run.folder.join("dock.bmp")));
    run.check("start", "no picture of the dock could be taken", pictured);
    let shown: Value = std::fs::read_to_string(run.folder.join("dock.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    run.check("start", "the dock shows no apps", shown.as_array().is_some_and(|apps| !apps.is_empty()));
    // Starting the dock must not open anything else (the earlier HotDock opened Windows Settings).
    let opened: Vec<String> = hotdock::tracker::snapshot()
        .into_iter()
        .filter(|window| !before.iter().any(|known| known.hwnd == window.hwnd))
        .map(|window| window.app_id.unwrap_or(window.exe))
        .collect();
    run.check("start", &format!("starting the dock opened other windows: {opened:?}"), opened.is_empty());
    run.scenes.push(json!({
        "name": "start", "windowAfterMs": start_ms, "state": state, "taskbars": taskbars, "apps": shown
    }));

    // 2. A second start hands over to the running one and leaves.
    let first_pid = state.dock_pid;
    // The settings window it opens logs from here on.
    let log_from = std::fs::metadata(paths::log_file()).map(|m| m.len()).unwrap_or(0);
    match process::spawn(&run.exe, &[]) {
        Ok((_, handle)) => {
            let (exited, mut code) = unsafe { (WaitForSingleObject(handle, 5000) == WAIT_OBJECT_0, 0u32) };
            unsafe {
                let _ = GetExitCodeProcess(handle, &mut code);
                let _ = CloseHandle(handle);
            }
            sleep(300);
            let now = probe::take();
            run.check("secondStart", "the second copy did not leave", exited);
            run.check("secondStart", "the running dock changed", now.dock_pid == first_pid && now.processes.len() == 2);
            run.scenes.push(json!({ "name": "secondStart", "exited": exited, "exitCode": code, "processes": now.processes }));
        }
        Err(e) => run.errors.push(format!("secondStart: {e}")),
    }

    // 2a. That second start opened the settings window on its Home page.
    settings_window(run, first_pid, log_from);

    // 2b. The dock at work, on a window of our own: it shows up as a running app, a click
    // brings it to the front, a second click minimizes it, and it goes when the window does.
    clicks(run);

    // The docks from here on do not show the Claude tile (unless the user turned it on).
    std::env::remove_var("HOTDOCK_CLAUDE");

    // 3. Abrupt ends: the watchdog restores the taskbar and starts HotDock again...
    for round in 1..=watchdog::MAX_RESTARTS + 1 {
        let scene = format!("kill{round}");
        let Some(pid) = probe::dock_pid() else {
            run.errors.push(format!("{scene}: no dock to end"));
            return;
        };
        let killed = process::kill(pid);
        run.check(&scene, "the dock could not be ended", killed);
        let last = round > watchdog::MAX_RESTARTS;
        if !last {
            let mut taskbar_ms = None;
            let begun = Instant::now();
            let back = wait_until(15000, || {
                if taskbar_ms.is_none() && taskbar::is_visible() {
                    taskbar_ms = Some(begun.elapsed().as_millis() as u64);
                }
                probe::shown_dock_pid().is_some_and(|new| new != pid)
            });
            run.check(&scene, "HotDock was not started again", back.is_some());
            let taskbars = if back.is_some() { run.settle(&scene, 4000) } else { Value::Null };
            let state = probe::take();
            if back.is_some() {
                run.check_running(&scene, &state);
            }
            run.scenes.push(json!({
                "name": scene, "taskbarBackAfterMs": taskbar_ms, "dockBackAfterMs": back, "state": state,
                "taskbars": taskbars
            }));
        } else {
            // ...but not a fourth time within five minutes.
            let taskbar_ms = wait_until(5000, taskbar::is_visible);
            run.check(&scene, "Windows taskbar did not come back", taskbar_ms.is_some());
            let reappeared = wait_until(6000, || probe::dock_window().is_some());
            run.check(&scene, "HotDock was started again past the restart limit", reappeared.is_none());
            let state = run.check_restored(&scene, baseline);
            run.scenes.push(json!({
                "name": scene, "taskbarBackAfterMs": taskbar_ms, "restartedPastLimit": reappeared.is_some(), "state": state
            }));
        }
    }

    // The Gallery's pictures: a dock with the Claude and GitHub tiles' made-up numbers and
    // the media that plays now, each widget pictured as it is and widened; then it closes.
    let _ = std::fs::remove_file(paths::restarts_file());
    std::env::set_var("HOTDOCK_CLAUDE", "sample");
    std::env::set_var("HOTDOCK_GITHUB", "sample");
    // The track Windows has in front, shown as playing, with a cover of HotDock's colours
    // rather than the app's picture.
    let (title, artist) = hotdock::media::current_track().unwrap_or_else(|| ("Song title".into(), "Artist".into()));
    std::env::set_var("HOTDOCK_MEDIA", format!("sample:{title}|{artist}"));
    let started = run.start_dock("shots");
    std::env::remove_var("HOTDOCK_CLAUDE");
    std::env::remove_var("HOTDOCK_GITHUB");
    std::env::remove_var("HOTDOCK_MEDIA");
    if started.is_some() {
        wait_until(3000, || false);
        gallery_shots(run);
        instance::signal(instance::EXIT_EVENT);
        let closed = wait_until(8000, || probe::dock_window().is_none());
        run.check("shots", "the dock for the pictures did not close", closed.is_some());
        wait_until(1500, || false);
    }

    // 4. A normal exit. This dock shows the Claude tile with made-up numbers (nothing is
    // asked), so that the tile's look can be checked whatever the sign-in.
    let _ = std::fs::remove_file(paths::restarts_file());
    std::env::set_var("HOTDOCK_CLAUDE", "sample");
    std::env::set_var("HOTDOCK_MEDIA", "idle");
    std::env::set_var("HOTDOCK_GITHUB", "sample");
    let started = run.start_dock("cleanExit");
    std::env::remove_var("HOTDOCK_CLAUDE");
    std::env::remove_var("HOTDOCK_MEDIA");
    std::env::remove_var("HOTDOCK_GITHUB");
    if started.is_none() {
        return;
    }
    run.settle("cleanExit", 3000);
    let mut claude_hover = json!(null);
    // This dock follows no media either: the media tile as it is with nothing playing.
    if let (Some(dock), Some(tile)) =
        (probe::take().dock_rect, shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("media")))
    {
        let x = dock[0] + tile["x"].as_i64().unwrap_or(0) as i32;
        probe::capture([x - 140, dock[1] - 6, x + 140, dock[3]], &run.folder.join("media-idle.bmp"));
        run.check("cleanExit", "the media tile shows a track with nothing followed", tile["title"].is_null());
    }
    if let (Some(dock), Some(tile)) =
        (probe::take().dock_rect, shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("claude")))
    {
        let x = dock[0] + tile["x"].as_i64().unwrap_or(0) as i32;
        probe::capture([x - 140, dock[1] - 6, x + 140, dock[3]], &run.folder.join("claude-sample.bmp"));
        run.check("cleanExit", "the sample Claude tile shows no numbers", tile["state"] == json!("usage"));
        // It widens under the pointer to show the week, and narrows after the pointer left.
        let mut before = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut before);
        }
        let y = (dock[1] + dock[3]) / 2;
        let claude_now = |run: &Run| shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("claude"));
        let expanded = |run: &Run| claude_now(run).is_some_and(|cell| cell["expanded"] == json!(true));
        glide((x, y - 200), (x, y));
        let widened = wait_until(1500, || expanded(run));
        run.check("cleanExit", "the Claude tile did not widen under the pointer", widened.is_some());
        wait_until(400, || false);
        let wide_x = claude_now(run).and_then(|cell| cell["x"].as_i64()).unwrap_or(0) as i32 + dock[0];
        probe::capture([wide_x - 160, dock[1] - 6, wide_x + 160, dock[3]], &run.folder.join("claude-wide.bmp"));
        unsafe {
            let _ = SetCursorPos(x, y - 300);
        }
        let narrowed = wait_until(2000, || !expanded(run));
        run.check("cleanExit", "the Claude tile did not narrow after the pointer left", narrowed.is_some());
        unsafe {
            let _ = SetCursorPos(before.x, before.y);
        }
        claude_hover = json!({ "widenedAfterMs": widened, "narrowedAfterMs": narrowed });
    }
    // The GitHub tile with a made-up calendar (no key, no network): its grid and numbers,
    // widening under the pointer. And the encryption the key is kept with, tried with a
    // made-up value.
    let mut github = json!({ "sealing": hotdock::github::sealing_works() });
    run.check("github", "a value did not come back from the encryption the key is kept with", github["sealing"] == json!(true));
    if let (Some(dock), Some(tile)) =
        (probe::take().dock_rect, shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("github")))
    {
        let x = dock[0] + tile["x"].as_i64().unwrap_or(0) as i32;
        probe::capture([x - 130, dock[1] - 6, x + 130, dock[3]], &run.folder.join("github-sample.bmp"));
        run.check("github", "the sample GitHub tile shows no calendar", tile["state"] == json!("shown") && tile["weeks"] == json!(hotdock::github::WEEKS));
        let mut before = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut before);
        }
        let y = (dock[1] + dock[3]) / 2;
        let now = |run: &Run| shown_apps(run).into_iter().find(|cell| cell["kind"] == json!("github"));
        let expanded = |run: &Run| now(run).is_some_and(|cell| cell["expanded"] == json!(true));
        glide((x, y - 200), (x, y));
        let widened = wait_until(1500, || expanded(run));
        wait_until(400, || false);
        let wide_x = now(run).and_then(|cell| cell["x"].as_i64()).unwrap_or(0) as i32 + dock[0];
        probe::capture([wide_x - 160, dock[1] - 6, wide_x + 160, dock[3]], &run.folder.join("github-wide.bmp"));
        unsafe {
            let _ = SetCursorPos(x, y - 300);
        }
        let narrowed = wait_until(2000, || !expanded(run));
        unsafe {
            let _ = SetCursorPos(before.x, before.y);
        }
        run.check("github", "the GitHub tile did not widen under the pointer", widened.is_some());
        run.check("github", "the GitHub tile did not narrow after the pointer left", narrowed.is_some());
        github = json!({ "sealing": github["sealing"], "today": tile["today"], "week": tile["week"], "streak": tile["streak"], "widenedAfterMs": widened, "narrowedAfterMs": narrowed });
    } else {
        run.errors.push("github: the sample GitHub tile is not on the dock".into());
    }
    run.scenes.push(json!({ "name": "github", "github": github }));
    let running = probe::take();
    run.check_running("cleanExit", &running);
    let signalled = instance::signal(instance::EXIT_EVENT);
    run.check("cleanExit", "the exit signal had no listener", signalled);
    // How many taskbars are on screen from the signal on, every change.
    let begun = Instant::now();
    let mut timeline = vec![(0u64, taskbar::visible_count().0)];
    let gone = wait_until(8000, || {
        let now = taskbar::visible_count().0;
        if timeline.last().is_some_and(|last| last.1 != now) {
            timeline.push((begun.elapsed().as_millis() as u64, now));
        }
        probe::dock_window().is_none() && probe::processes().is_empty()
    });
    run.check("cleanExit", "HotDock did not close", gone.is_some());
    wait_until(4000, || {
        let now = taskbar::visible_count().0;
        if timeline.last().is_some_and(|last| last.1 != now) {
            timeline.push((begun.elapsed().as_millis() as u64, now));
        }
        false
    });
    let state = run.check_restored("cleanExit", baseline);
    let restarted = wait_until(3000, || probe::dock_window().is_some());
    run.check("cleanExit", "the watchdog restarted HotDock after a normal exit", restarted.is_none());
    run.scenes.push(json!({
        "name": "cleanExit", "closedAfterMs": gone, "state": state, "timeline": timeline, "claudeHover": claude_hover
    }));
    run.check("cleanExit", "the sign-in safety net was left in place after a normal exit", !hotdock::startup::rescue_armed());

    session_end(run, baseline);
}

/// Windows ends the session (sign out, restart, shut down): the dock puts the taskbar
/// back at once, keeps its journal and the sign-in safety net, and the watchdog neither
/// restores nor restarts when Windows then ends the process. At the next sign-in, with no
/// dock starting, `hotdock --after-sign-in` puts the taskbar back and takes the net away.
fn session_end(run: &mut Run, baseline: &Probe) {
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, ENDSESSION_LOGOFF, SMTO_ABORTIFHUNG, WM_ENDSESSION, WM_QUERYENDSESSION};
    let scene = "sessionEnd";
    let _ = std::fs::remove_file(paths::restarts_file());
    if run.start_dock(scene).is_none() {
        return;
    }
    run.settle(scene, 3000);
    let running = probe::take();
    run.check_running(scene, &running);
    run.check(scene, "no sign-in safety net while the dock runs", hotdock::startup::rescue_armed());
    let (Some(window), Some(pid)) = (probe::dock_window(), probe::dock_pid()) else {
        run.errors.push(format!("{scene}: no dock window"));
        return;
    };
    let mut answer = 0usize;
    let agreed = unsafe { SendMessageTimeoutW(window, WM_QUERYENDSESSION, WPARAM(0), LPARAM(ENDSESSION_LOGOFF as isize), SMTO_ABORTIFHUNG, 5000, Some(&mut answer)) }.0 != 0 && answer != 0;
    run.check(scene, "the dock did not agree to the session ending", agreed);
    let begun = Instant::now();
    let handled = unsafe { SendMessageTimeoutW(window, WM_ENDSESSION, WPARAM(1), LPARAM(ENDSESSION_LOGOFF as isize), SMTO_ABORTIFHUNG, 8000, Some(&mut answer)) }.0 != 0;
    let ended_ms = begun.elapsed().as_millis() as u64;
    run.check(scene, "the dock did not answer the session ending", handled);
    run.check(scene, &format!("the dock took {ended_ms} ms over the session ending"), ended_ms < 2000);
    let ended = probe::take();
    let journal = hotdock::journal::read();
    run.check(
        scene,
        &format!("{} of {} Windows taskbars on screen after the session ending", ended.taskbars_visible, baseline.taskbars_visible),
        ended.taskbars_visible == baseline.taskbars_visible,
    );
    run.check(
        scene,
        &format!("taskbar state {} after the session ending, {} before", ended.taskbar_state, baseline.taskbar_state),
        ended.taskbar_state == baseline.taskbar_state,
    );
    run.check(scene, "the journal was not kept (marked) for the next sign-in", journal.as_ref().is_some_and(|j| j.session_ended));
    run.check(scene, "the sign-in safety net is gone at the session ending", hotdock::startup::rescue_armed());
    // Windows ends the process now. The watchdog was told all is well: it leaves quietly.
    let killed = process::kill(pid);
    run.check(scene, "the dock could not be ended", killed);
    let quiet = wait_until(4000, || probe::processes().is_empty());
    run.check(scene, &format!("processes left after the session ending: {:?}", probe::processes()), quiet.is_some());
    let restarted = wait_until(2000, || probe::dock_window().is_some());
    run.check(scene, "the watchdog started HotDock again at the session ending", restarted.is_none());
    run.check(scene, "the watchdog cleared the kept journal", hotdock::journal::exists());

    // The next sign-in, without a dock: the safety net's command (told not to wait).
    let log_from = std::fs::metadata(paths::log_file()).map(|m| m.len()).unwrap_or(0);
    let mut signed_in = None;
    let sign_in_begun = Instant::now();
    match process::spawn(&run.exe, &[hotdock::startup::AFTER_SIGN_IN, "0"]) {
        Ok((_, handle)) => unsafe {
            if WaitForSingleObject(handle, 15000) == WAIT_OBJECT_0 {
                signed_in = Some(sign_in_begun.elapsed().as_millis() as u64);
            }
            let _ = CloseHandle(handle);
        },
        Err(e) => run.errors.push(format!("{scene}: the sign-in check did not start: {e}")),
    }
    run.check(scene, "the sign-in check did not finish", signed_in.is_some());
    let said = log_since(log_from);
    run.check(scene, "the sign-in check did not put the taskbar back", said.contains("Sign-in check: no dock came"));
    let state = run.check_restored("signIn", baseline);
    run.check("signIn", "the sign-in safety net is still in place", !hotdock::startup::rescue_armed());
    run.scenes.push(json!({
        "name": scene,
        "endedInMs": ended_ms,
        "afterEnd": ended,
        "journalKept": journal.map(|j| j.session_ended),
        "signInDoneAfterMs": signed_in,
        "state": state,
    }));
}

/// What Windows' own logs say about the last sign-ins and shutdowns: which startup
/// commands Explorer ran (only HotDock's, and the keys it went through), and why the
/// machine went down. Newest first. All of it stays on this machine, in the report.
fn sign_in_events() -> Value {
    let shell = events(
        "Microsoft-Windows-Shell-Core/Operational",
        "*[System[(EventID=9705 or EventID=9706 or EventID=9707 or EventID=9708)]]",
        400,
    );
    let related = |event: &Value| {
        let id = event["id"].as_u64().unwrap_or(0);
        let text = event["data"].to_string().to_lowercase();
        let key = text.contains("\\run") || text.contains("runonce");
        ((id == 9705 || id == 9706) && key) || text.contains("hotdock") || text.contains("opentaskbar")
    };
    let shell: Vec<Value> = shell.into_iter().filter(related).take(40).collect();
    let system: Vec<Value> = events("System", "*[System[(EventID=1074 or EventID=6005 or EventID=6006 or EventID=6008 or EventID=41 or EventID=42 or EventID=1)]]", 30)
        .into_iter()
        .map(|mut event| {
            // The shutdown record's last fields name the user and the machine: not needed.
            if let Some(data) = event["data"].as_array_mut() {
                data.truncate(5);
            }
            event
        })
        .take(16)
        .collect();
    json!({ "shell": shell, "system": system })
}

/// Events from a Windows log (newest first) as time, id and their data fields.
fn events(log: &str, query: &str, count: u32) -> Vec<Value> {
    let Ok(output) = std::process::Command::new("wevtutil")
        .args(["qe", log, &format!("/q:{query}"), &format!("/c:{count}"), "/rd:true", "/f:xml"])
        .output()
    else {
        return vec![json!({ "error": "wevtutil could not be run" })];
    };
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    if !output.status.success() {
        return vec![json!({ "error": String::from_utf8_lossy(&output.stderr).trim().to_string() })];
    }
    let between = |text: &str, start: &str, end: &str| -> Option<String> {
        let from = text.find(start)? + start.len();
        let to = text[from..].find(end)? + from;
        Some(text[from..to].to_string())
    };
    text.split("<Event ")
        .skip(1)
        .map(|event| {
            let id = between(event, "<EventID", "</EventID>").and_then(|part| part.rsplit('>').next().and_then(|n| n.trim().parse::<u64>().ok()));
            let time = between(event, "SystemTime='", "'");
            let mut data = Vec::new();
            let mut rest = event;
            while let Some(at) = rest.find("<Data") {
                rest = &rest[at..];
                let Some(close) = rest.find('>') else { break };
                if rest[..close].ends_with('/') {
                    rest = &rest[close + 1..];
                    continue;
                }
                let body = &rest[close + 1..];
                let Some(end) = body.find("</Data>") else { break };
                data.push(body[..end].replace("&amp;", "&").replace("&quot;", "\"").replace("&apos;", "'"));
                rest = &body[end..];
            }
            json!({ "time": time, "id": id, "data": data })
        })
        .collect()
}

/// What the dock wrote about its widgets' places and whether it is being edited.
fn edit_state(folder: &Path) -> Value {
    std::fs::read_to_string(folder.join("edit.json")).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Value::Null)
}

/// The dock while the Widgets page is open: every widget and separator has a "−"; the
/// last widget dragged on the dock past the one before it changes places with it (and
/// back); a separator added on the page goes again with its "−" on the dock. The user's
/// order is the same at the end.
fn dock_editing(run: &mut Run, at: &dyn Fn(f32, f32) -> (i32, i32), shown: &[String], claude_on: bool) -> Value {
    let scene = "dockEditing";
    let on = wait_until(3000, || edit_state(&run.folder)["editing"] == json!(true));
    run.check(scene, "the dock was not being edited with the Widgets page open", on.is_some());
    let (Some(bar), Some(_)) = (probe::take().dock_rect, on) else {
        return json!({ "editingAfterMs": on });
    };
    let widgets = |run: &Run| edit_state(&run.folder)["widgets"].as_array().cloned().unwrap_or_default();
    let all = widgets(run);
    let unbadged: Vec<String> = all.iter().filter(|item| item["badge"].is_null()).filter_map(|item| item["id"].as_str().map(str::to_string)).collect();
    run.check(scene, &format!("widgets without a \"−\" while editing: {unbadged:?}"), unbadged.is_empty() && !all.is_empty());
    sleep(300);
    probe::capture([bar[0], bar[1] - 20, bar[2], bar[3]], &run.folder.join("dock-editing.bmp"));
    let current = || -> Vec<String> { page_order(&saved_prefs_root()["prefs"]).into_iter().filter(|id| claude_on || id != "claude").collect() };
    let middle_y = (bar[1] + bar[3]) / 2;
    let centre = |item: &Value| bar[0] + (item["left"].as_f64().unwrap_or(0.0) + item["width"].as_f64().unwrap_or(0.0) / 2.0) as i32;
    // The last two widgets side by side on the bar (no separator, not the apps).
    let tiles: Vec<Value> = all.iter().filter(|item| item["id"].as_str().is_some_and(|id| !id.starts_with("sep:"))).cloned().collect();
    let pair = (1..tiles.len()).rev().find(|&index| {
        let (a, b) = (tiles[index - 1]["id"].as_str().unwrap_or(""), tiles[index]["id"].as_str().unwrap_or(""));
        let (ia, ib) = (shown.iter().position(|id| id == a), shown.iter().position(|id| id == b));
        matches!((ia, ib), (Some(ia), Some(ib)) if ib == ia + 1)
    });
    let mut result = json!({ "editingAfterMs": on, "widgets": all.len() });
    if let Some(index) = pair {
        let (previous, last) = (tiles[index - 1].clone(), tiles[index].clone());
        let (previous_id, last_id) = (previous["id"].as_str().unwrap_or("").to_string(), last["id"].as_str().unwrap_or("").to_string());
        let from = centre(&last);
        let to = centre(&previous) - 15;
        drag((from, middle_y), (to, middle_y));
        let swapped = wait_until(3000, || {
            let now = current();
            let (a, b) = (now.iter().position(|id| *id == last_id), now.iter().position(|id| *id == previous_id));
            matches!((a, b), (Some(a), Some(b)) if a + 1 == b)
        });
        sleep(400);
        probe::capture([bar[0], bar[1] - 20, bar[2], bar[3]], &run.folder.join("dock-edit-moved.bmp"));
        // And back: the moved one is dragged past the other again.
        let moved = widgets(run);
        let find = |id: &str| moved.iter().find(|item| item["id"] == json!(id)).cloned();
        let mut back = None;
        if let (Some(now_last), Some(now_previous)) = (find(&last_id), find(&previous_id)) {
            let from = centre(&now_last);
            let to = centre(&now_previous) + 15;
            drag((from, middle_y), (to, middle_y));
            back = wait_until(3000, || current() == shown);
        }
        run.check(scene, &format!("dragging {last_id} past {previous_id} on the dock did not change their order"), swapped.is_some());
        run.check(scene, "the widget order could not be dragged back on the dock", back.is_some());
        result["moved"] = json!({ "widget": last_id, "past": previous_id, "afterMs": swapped, "backAfterMs": back });
    }
    // A separator from the page's "Ayraç ekle" goes again with its "−" on the dock.
    if shown.len() <= 10 {
        let (add_x, add_y) = at(447.0, 126.0 + 52.0 * (shown.len() - 1) as f32 + 58.0);
        click(add_x, add_y);
        let added = wait_until(3000, || current().len() == shown.len() + 1);
        let added_id = current().last().cloned().unwrap_or_default();
        sleep(400);
        let badge = wait_until(2000, || widgets(run).iter().any(|item| item["id"] == json!(added_id) && !item["badge"].is_null()));
        let spot = widgets(run).into_iter().find(|item| item["id"] == json!(added_id)).and_then(|item| {
            let badge = item["badge"].as_array()?.clone();
            let (left, top, size) = (badge.first()?.as_f64()?, badge.get(1)?.as_f64()?, badge.get(2)?.as_f64()?);
            Some((bar[0] + (left + size / 2.0) as i32, bar[1] + (top + size / 2.0) as i32))
        });
        let mut removed = None;
        if let Some((x, y)) = spot {
            click(x, y);
            removed = wait_until(3000, || current() == shown);
        }
        run.check(scene, "a separator added on the page did not get a \"−\" on the dock", added.is_some() && badge.is_some());
        run.check(scene, "the separator's \"−\" on the dock did not take it off", removed.is_some());
        if removed.is_none() && current().len() == shown.len() + 1 {
            // Put the user's list back the page's way.
            let (remove_x, remove_y) = at(1062.0, 99.0);
            click(remove_x, remove_y);
        }
        result["removed"] = json!({ "separator": added_id, "addedAfterMs": added, "removedAfterMs": removed });
    }
    // Another program in front: the dock is no longer being edited (the user is elsewhere);
    // the settings window in front again: it is.
    let settings = unsafe { FindWindowW(w!("HotDockSettings"), None) }.ok();
    if let (Some(settings), Some(other)) = (settings, open_test_window()) {
        unsafe {
            let _ = SetForegroundWindow(other);
        }
        let off = wait_until(2000, || edit_state(&run.folder)["editing"] == json!(false));
        unsafe {
            let _ = DestroyWindow(other);
        }
        pump();
        unsafe {
            let _ = SetForegroundWindow(settings);
        }
        let again = wait_until(2000, || edit_state(&run.folder)["editing"] == json!(true));
        run.check(scene, "the dock stayed in editing with another program in front", off.is_some());
        run.check(scene, "the dock was not being edited again with the settings window in front", again.is_some());
        result["behind"] = json!({ "offAfterMs": off, "backAfterMs": again });
    }
    result
}

/// `hotdock.exe --install` and, from the installed copy, `--uninstall --quiet`, as Windows'
/// list of installed apps runs it: into a test folder under a test name
/// (`HOTDOCK_INSTALL_TEST`), so the user's own installation, settings, starting with
/// Windows and desktop stay as they are. The program is copied, a Start menu shortcut and
/// the listing appear; then all of it goes again.
fn install_cli(run: &mut Run) {
    let scene = "install";
    if !probe::processes().is_empty() {
        run.errors.push(format!("{scene}: not tried, a HotDock still runs"));
        return;
    }
    let folder = std::env::temp_dir().join("HotDock install test");
    let _ = std::fs::remove_dir_all(&folder);
    std::env::set_var("HOTDOCK_INSTALL_TEST", &folder);
    let run_and_wait = |exe: &Path, arguments: &[&str]| -> Option<u32> {
        let (_, handle) = process::spawn(exe, arguments).ok()?;
        let mut code = 0u32;
        unsafe {
            let ended = WaitForSingleObject(handle, 15000) == WAIT_OBJECT_0;
            let _ = GetExitCodeProcess(handle, &mut code);
            let _ = CloseHandle(handle);
            ended.then_some(code)
        }
    };
    let copy = folder.join("hotdock.exe");
    let link = hotdock::startup::shortcut_path(hotdock::startup::Place::StartMenu).map(|path| path.with_file_name("HotDock install test.lnk"));
    let installed = run_and_wait(&run.exe, &["--install"]);
    let same = std::fs::metadata(&copy).ok().map(|meta| meta.len()) == std::fs::metadata(&run.exe).ok().map(|meta| meta.len());
    let listed = hotdock::install::listed();
    let linked = link.as_ref().is_some_and(|link| link.is_file());
    run.check(scene, &format!("--install did not finish well ({installed:?})"), installed == Some(0));
    run.check(scene, "the program was not copied into the folder", same);
    run.check(scene, "HotDock was not listed among the installed apps", listed);
    run.check(scene, "no Start menu shortcut was made", linked);
    let uninstalled = if copy.is_file() { run_and_wait(&copy, &["--uninstall", "--quiet"]) } else { None };
    let gone = wait_until(9000, || !folder.exists() && !hotdock::install::listed() && !link.as_ref().is_some_and(|link| link.exists()));
    run.check(scene, &format!("--uninstall did not finish well ({uninstalled:?})"), uninstalled == Some(0));
    run.check(scene, "the folder, the listing or the shortcut stayed after uninstalling", gone.is_some());
    // Never leave the test's own pieces behind.
    if gone.is_none() {
        hotdock::install::uninstall(true);
        let _ = std::fs::remove_dir_all(&folder);
    }
    std::env::remove_var("HOTDOCK_INSTALL_TEST");
    run.scenes.push(json!({ "name": scene, "copied": same, "listed": listed, "shortcut": linked, "goneAfterMs": gone }));
}
