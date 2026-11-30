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

/// The process of a dock that is up: its window is on screen, the taskbar is taken over.
pub fn shown_dock_pid() -> Option<u32> {
    let window = dock_window()?;
    unsafe { IsWindowVisible(window).as_bool() }.then(dock_pid).flatten()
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
    all_processes().into_iter().filter(|(_, _, name)| name.eq_ignore_ascii_case("hotdock.exe")).map(|(pid, _, _)| pid).collect()
}

/// The WebView2 processes a process started: its browser processes and their children.
pub fn webview_processes(of: u32) -> Vec<u32> {
    let all = all_processes();
    let webview = |name: &str| name.eq_ignore_ascii_case("msedgewebview2.exe");
    let browsers: Vec<u32> = all.iter().filter(|(_, parent, name)| *parent == of && webview(name)).map(|(pid, _, _)| *pid).collect();
    all.iter()
        .filter(|(pid, parent, name)| webview(name) && (browsers.contains(pid) || browsers.contains(parent)))
        .map(|(pid, _, _)| *pid)
        .collect()
}

/// The programs that started a process (its parent, and theirs, up to `depth`) and installed
/// it beside themselves: an ancestor counts only if the process's program lies in the
/// ancestor's own folder, outside Windows' folder. Steam's windows belong to
/// `steamwebhelper.exe` (in `Steam\bin\cef\…`), started by `Steam\steam.exe`; Explorer,
/// which starts almost everything, never counts. File names, lower case.
pub fn launchers(pid: u32, depth: usize) -> Vec<String> {
    launcher_paths(pid, depth)
        .into_iter()
        .filter_map(|path| path.rsplit_once('\\').map(|(_, name)| name.to_lowercase()))
        .collect()
}

/// The program that started `pid`'s program as a helper of its own (see `launchers`): the
/// nearest such ancestor's full path, if it is another program.
pub fn host_program(pid: u32, depth: usize) -> Option<String> {
    let own = program_path(pid)?.to_lowercase();
    launcher_paths(pid, depth).into_iter().find(|path| path.to_lowercase() != own)
}

/// The full paths of `launchers`, nearest first.
fn launcher_paths(pid: u32, depth: usize) -> Vec<String> {
    let all = all_processes();
    let Some(program) = program_path(pid) else { return Vec::new() };
    let program = program.to_lowercase();
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()).to_lowercase();
    let mut paths = Vec::new();
    let mut current = pid;
    for _ in 0..depth {
        let Some(&(_, parent, _)) = all.iter().find(|(id, _, _)| *id == current) else { break };
        if parent == 0 || parent == current {
            break;
        }
        let Some(original) = program_path(parent) else { break };
        let path = original.to_lowercase();
        if let Some((folder, _)) = path.rsplit_once('\\') {
            let beside = program.starts_with(&format!("{folder}\\"));
            if beside && !folder.starts_with(&system) {
                paths.push(original);
            }
        }
        current = parent;
    }
    paths
}

/// The full path of a process's program.
fn program_path(pid: u32) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length);
        let _ = CloseHandle(process);
        result.ok()?;
        Some(String::from_utf16_lossy(&buffer[..length as usize]))
    }
}

/// Every process: id, parent's id, program name.
fn all_processes() -> Vec<(u32, u32, String)> {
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
                found.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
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

/// Saves what is on screen inside `rect` (left, top, right, bottom) as a 24-bit BMP.
pub fn capture(rect: [i32; 4], path: &std::path::Path) -> bool {
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };
    let (width, height) = (rect[2] - rect[0], rect[3] - rect[1]);
    if width <= 0 || height <= 0 {
        return false;
    }
    let row = ((width * 3 + 3) / 4 * 4) as usize;
    let mut pixels = vec![0u8; row * height as usize];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: height,
            biPlanes: 1,
            biBitCount: 24,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let rows = unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let previous = SelectObject(memory, bitmap.into());
        let _ = BitBlt(memory, 0, 0, width, height, Some(screen), rect[0], rect[1], SRCCOPY);
        SelectObject(memory, previous);
        let rows = GetDIBits(
            screen,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr() as *mut std::ffi::c_void),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        rows
    };
    if rows == 0 {
        return false;
    }
    let mut file = Vec::with_capacity(54 + pixels.len());
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&((54 + pixels.len()) as u32).to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&54u32.to_le_bytes());
    file.extend_from_slice(&40u32.to_le_bytes());
    file.extend_from_slice(&width.to_le_bytes());
    file.extend_from_slice(&height.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&24u16.to_le_bytes());
    file.extend_from_slice(&[0; 24]);
    file.extend_from_slice(&pixels);
    std::fs::write(path, file).is_ok()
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
