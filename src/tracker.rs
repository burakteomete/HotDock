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
}

/// Program paths by process id: asking Windows for them on every look would be wasteful.
static PATHS: Mutex<Option<HashMap<u32, String>>> = Mutex::new(None);

fn process_path(pid: u32) -> Option<String> {
    if let Ok(mut cache) = PATHS.lock() {
        if let Some(path) = cache.get_or_insert_with(HashMap::new).get(&pid) {
            return Some(path.clone());
        }
    }
    let path = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length);
        let _ = CloseHandle(process);
        result.ok()?;
        String::from_utf16_lossy(&buffer[..length as usize])
    };
    if let Ok(mut cache) = PATHS.lock() {
        let cache = cache.get_or_insert_with(HashMap::new);
        // Process ids are reused; do not let the cache grow without end.
        if cache.len() > 512 {
            cache.clear();
        }
        cache.insert(pid, path.clone());
    }
    Some(path)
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
    if pid == 0 || pid == std::process::id() {
        return BOOL(1);
    }
    if let Some(exe) = process_path(pid) {
        list.push(AppWindow { hwnd: window.0 as isize, exe });
    }
    BOOL(1)
}

/// The open application windows, front to back.
pub fn snapshot() -> Vec<AppWindow> {
    let mut list: Vec<AppWindow> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(consider), LPARAM(&mut list as *mut _ as isize));
    }
    list
}
