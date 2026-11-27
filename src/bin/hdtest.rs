//! hdtest: starts HotDock, ends it in every way that matters and checks that the Windows
//! taskbar always comes back. Writes `report.json` into the folder given as its argument.
//!
//! The scenes: start; a second start; three abrupt ends (the watchdog must restore the
//! taskbar and start HotDock again each time); a fourth (taskbar restored, no restart);
//! a normal exit. Run it only while no HotDock is running.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hotdock::probe::{self, Probe};
use hotdock::{instance, paths, process, taskbar, watchdog};
use serde_json::{json, Value};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

/// How long after a (re)start the Windows taskbars may still be seen. Switching the taskbar
/// to auto-hide keeps Explorer busy for a few hundred milliseconds, and until it is done the
/// taskbar on a second monitor cannot be hidden. After that none may show up again.
const SETTLE_LIMIT_MS: u64 = 1500;

/// Watches the Windows taskbars (all monitors) for a while. Returns every moment (ms) the
/// number on screen changed, and the last moment any of them was visible.
fn watch_taskbars(for_ms: u64) -> (Vec<(u64, usize)>, u64) {
    let start = Instant::now();
    let mut last = taskbar::visible_count().0;
    let mut changes = vec![(0, last)];
    let mut last_visible = 0u64;
    loop {
        let at = start.elapsed().as_millis() as u64;
        let now = taskbar::visible_count().0;
        if now != last {
            changes.push((at, now));
            last = now;
        }
        if now > 0 {
            last_visible = at;
        }
        if at >= for_ms {
            return (changes, last_visible);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn wait_until(limit_ms: u64, mut condition: impl FnMut() -> bool) -> Option<u64> {
    let start = Instant::now();
    loop {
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
        let up = wait_until(8000, || probe::dock_window().is_some());
        self.check(scene, "the dock window never appeared", up.is_some());
        up
    }

    /// Watches the first seconds after a (re)start, when Windows tries to show its taskbars again.
    fn settle(&mut self, scene: &str, for_ms: u64) -> Value {
        let (changes, last_visible) = watch_taskbars(for_ms);
        self.check(
            scene,
            &format!("a Windows taskbar was still on screen {last_visible} ms after the start: {changes:?}"),
            last_visible <= SETTLE_LIMIT_MS,
        );
        json!({ "allHiddenAfterMs": last_visible, "changes": changes })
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
    let folder = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let _ = std::fs::create_dir_all(&folder);
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default()
        .join("hotdock.exe");
    let mut run = Run { exe, scenes: Vec::new(), errors: Vec::new() };
    let baseline = probe::take();

    if !run.exe.exists() {
        run.errors.push("hotdock.exe is not next to hdtest.exe".into());
    } else if baseline.dock_pid.is_some() || !baseline.processes.is_empty() {
        run.errors.push("a HotDock is already running".into());
    } else if instance::old_hotdock_runs() {
        run.errors.push("the earlier HotDock is running".into());
    } else if !baseline.taskbar_visible {
        run.errors.push("the Windows taskbar is not visible to begin with".into());
    } else {
        scenes(&mut run, &baseline);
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

fn scenes(run: &mut Run, baseline: &Probe) {
    let _ = std::fs::remove_file(paths::restarts_file());

    // 1. Start.
    let Some(start_ms) = run.start_dock("start") else { return };
    let taskbars = run.settle("start", 8000);
    let state = probe::take();
    run.check_running("start", &state);
    run.scenes.push(json!({ "name": "start", "windowAfterMs": start_ms, "state": state, "taskbars": taskbars }));

    // 2. A second start hands over to the running one and leaves.
    let first_pid = state.dock_pid;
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
                probe::dock_pid().is_some_and(|new| new != pid)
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

    // 4. A normal exit.
    let _ = std::fs::remove_file(paths::restarts_file());
    if run.start_dock("cleanExit").is_none() {
        return;
    }
    run.settle("cleanExit", 3000);
    let running = probe::take();
    run.check_running("cleanExit", &running);
    let signalled = instance::signal(instance::EXIT_EVENT);
    run.check("cleanExit", "the exit signal had no listener", signalled);
    let gone = wait_until(8000, || probe::dock_window().is_none() && probe::processes().is_empty());
    run.check("cleanExit", "HotDock did not close", gone.is_some());
    let state = run.check_restored("cleanExit", baseline);
    let restarted = wait_until(3000, || probe::dock_window().is_some());
    run.check("cleanExit", "the watchdog restarted HotDock after a normal exit", restarted.is_none());
    run.scenes.push(json!({ "name": "cleanExit", "closedAfterMs": gone, "state": state }));
}
