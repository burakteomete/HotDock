//! Which application windows are open: the ones a taskbar would show a button for.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;

use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_APPWINDOW,
    WS_EX_TOOLWINDOW,
};

#[derive(Clone, Debug, PartialEq)]
pub struct AppWindow {
    pub hwnd: isize,
    /// Full path of the program the window belongs to.
    pub exe: String,
    /// Its application id, if the window or its (packaged) program has one.
    pub app_id: Option<String>,
}

/// What was found out about a window the last time: asking again on every look would be wasteful.
static KNOWN: Mutex<Option<HashMap<isize, (u32, String, Option<String>)>>> = Mutex::new(None);

/// The program path and application id behind a window of process `pid`.
fn identify(window: HWND, pid: u32) -> Option<(String, Option<String>)> {
    if let Ok(mut known) = KNOWN.lock() {
        if let Some((owner, exe, app_id)) = known.get_or_insert_with(HashMap::new).get(&(window.0 as isize)) {
            if *owner == pid {
                return Some((exe.clone(), app_id.clone()));
            }
        }
    }
    let (exe, process_id) = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length);
        let process_id = crate::appid::of_process(process);
        let _ = CloseHandle(process);
        result.ok()?;
        (String::from_utf16_lossy(&buffer[..length as usize]), process_id)
    };
    // The window's own id wins; a packaged program's id covers windows that carry none.
    let own_id = crate::appid::of_window(window);
    // A helper's window that names an app Windows does not list (Steam's window belongs to
    // `steamwebhelper.exe` and calls itself "Valve.Steam.Client"): it is the program that
    // started the helper from its own folder (`steam.exe`), for its name, icon, pin and
    // colours. Games started by Steam carry no id of their own and stay themselves.
    let exe = match &own_id {
        Some(id) if crate::appid::display_name(id).is_none() => crate::probe::host_program(pid, 3).unwrap_or(exe),
        _ => exe,
    };
    let app_id = own_id.or(process_id);
    if let Ok(mut known) = KNOWN.lock() {
        known
            .get_or_insert_with(HashMap::new)
            .insert(window.0 as isize, (pid, exe.clone(), app_id.clone()));
    }
    Some((exe, app_id))
}

/// Full path of the program a window belongs to.
pub fn program_of(window: HWND) -> Option<String> {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length);
        let _ = CloseHandle(process);
        result.ok()?;
        Some(String::from_utf16_lossy(&buffer[..length as usize]))
    }
}

/// Shell surfaces that look like application windows but are not.
const NOT_APPS: [&str; 6] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
];

unsafe extern "system" fn consider(window: HWND, param: LPARAM) -> BOOL {
    let list = &mut *(param.0 as *mut Vec<AppWindow>);
    if !IsWindowVisible(window).as_bool() || GetWindowTextLengthW(window) == 0 {
        return BOOL(1);
    }
    let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
    if style & WS_EX_TOOLWINDOW.0 != 0 {
        return BOOL(1);
    }
    let owned = GetWindow(window, GW_OWNER).is_ok_and(|owner| !owner.is_invalid());
    if owned && style & WS_EX_APPWINDOW.0 == 0 {
        return BOOL(1);
    }
    // Windows on another virtual desktop, and suspended Store apps, exist but are "cloaked".
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4);
    if cloaked != 0 {
        return BOOL(1);
    }
    let mut name = [0u16; 64];
    let length = GetClassNameW(window, &mut name) as usize;
    let class = String::from_utf16_lossy(&name[..length]);
    if NOT_APPS.contains(&class.as_str()) {
        return BOOL(1);
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(window, Some(&mut pid));
    // HotDock's own windows are not apps, except the settings window, so it can be found
    // again on the dock when other windows cover it.
    if pid == 0 || (pid == std::process::id() && class != "HotDockSettings") {
        return BOOL(1);
    }
    if let Some((exe, app_id)) = identify(window, pid) {
        list.push(AppWindow { hwnd: window.0 as isize, exe, app_id });
    }
    BOOL(1)
}

/// The open application windows, front to back.
pub fn snapshot() -> Vec<AppWindow> {
    let mut list: Vec<AppWindow> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(consider), LPARAM(&mut list as *mut _ as isize));
    }
    // Forget windows that are gone, so a reused handle is looked at afresh.
    if let Ok(mut known) = KNOWN.lock() {
        if let Some(known) = known.as_mut() {
            known.retain(|window, _| list.iter().any(|open| open.hwnd == *window));
        }
    }
    list
}
