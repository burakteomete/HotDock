//! A look at the machine from outside the dock: what the test program checks.

use serde::Serialize;
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
};

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Probe {
    pub taskbar_visible: bool,
    /// Taskbars on screen, over all monitors.
    pub taskbars_visible: usize,
    pub taskbars: usize,
    pub taskbar_state: u32,
    /// Left, top, right, bottom of the primary monitor.
    pub monitor: [i32; 4],
    /// The part of it Windows leaves to applications.
    pub work_area: [i32; 4],
    pub dock_pid: Option<u32>,
    pub dock_visible: bool,
    pub dock_rect: Option<[i32; 4]>,
    /// Every running hotdock.exe (the dock and its watchdog).
    pub processes: Vec<u32>,
    pub journal: bool,
}

fn array(rect: RECT) -> [i32; 4] {
    [rect.left, rect.top, rect.right, rect.bottom]
}

pub fn dock_window() -> Option<HWND> {
    unsafe { FindWindowW(crate::dock::WINDOW_CLASS, w!("HotDock")).ok().filter(|w| !w.is_invalid()) }
}

pub fn dock_pid() -> Option<u32> {
    let window = dock_window()?;
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid));
    }
    (pid != 0).then_some(pid)
}

pub fn processes() -> Vec<u32> {
    let mut found = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return found;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let length = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
                let name = String::from_utf16_lossy(&entry.szExeFile[..length]);
                if name.eq_ignore_ascii_case("hotdock.exe") {
                    found.push(entry.th32ProcessID);
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

pub fn primary_monitor() -> (RECT, RECT) {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    (info.rcMonitor, info.rcWork)
}

pub fn take() -> Probe {
    let (monitor, work) = primary_monitor();
    let window = dock_window();
    let mut rect = RECT::default();
    let dock_rect = window.and_then(|w| unsafe { GetWindowRect(w, &mut rect).ok().map(|_| array(rect)) });
    let (taskbars_visible, taskbars) = crate::taskbar::visible_count();
    Probe {
        taskbar_visible: crate::taskbar::is_visible(),
        taskbars_visible,
        taskbars,
        taskbar_state: crate::taskbar::state(),
        monitor: array(monitor),
        work_area: array(work),
        dock_pid: dock_pid(),
        dock_visible: window.map(|w| unsafe { IsWindowVisible(w).as_bool() }).unwrap_or(false),
        dock_rect,
        processes: processes(),
        journal: crate::journal::exists(),
    }
}
