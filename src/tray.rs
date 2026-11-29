//! The notification area (the "system tray"): the small icons apps keep next to the clock.
//!
//! Apps hand their icons to the first window of class `Shell_TrayWnd` that Windows finds,
//! which is normally Explorer's taskbar. While the dock runs it keeps a hidden window of
//! that class ahead of Explorer's, so the icons come here. Every message is also passed on,
//! unchanged, to Explorer's own taskbar: it stays as complete as ever, its notifications
//! still work, and however HotDock ends, the icons are all still there.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CopyIcon, EnumWindows, EVENT_OBJECT_REORDER, EVENT_SYSTEM_FOREGROUND, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    FindWindowW, InSendMessage, IsWindow, PostMessageW, RegisterClassExW,
    RegisterWindowMessageW, SendMessageTimeoutW, SendNotifyMessageW, SetPropW, SetWindowPos, HICON,
    HWND_BOTTOM, HWND_TOPMOST, SMTO_ABORTIFHUNG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, WM_COMMAND, WM_CONTEXTMENU, WM_COPYDATA, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_USER, WNDCLASSEXW,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::log;

/// The class apps look for.
const CLASS: PCWSTR = w!("Shell_TrayWnd");
/// A property on HotDock's window of that class, so that it is never taken for Explorer's.
pub const MARK: PCWSTR = w!("HotDockTray");

/// What a WM_COPYDATA to the taskbar carries: 0 is for app bars, 1 for notification icons.
const COPY_NOTIFY: usize = 1;
/// The notification icon messages come in a fixed layout that starts with this number.
const SIGNATURE: u32 = 0x3475_3423;

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 0x01;
const NIF_ICON: u32 = 0x02;
const NIF_TIP: u32 = 0x04;
const NIF_STATE: u32 = 0x08;
const NIF_GUID: u32 = 0x20;
const NIS_HIDDEN: u32 = 0x01;
const NIN_SELECT: u32 = WM_USER;

/// Where things are in that layout: two numbers (the signature and what to do), then the
/// icon's own description, with handles stored in 32 bits whatever the app's own size.
const WINDOW_AT: usize = 12;
const ID_AT: usize = 16;
const FLAGS_AT: usize = 20;
const CALLBACK_AT: usize = 24;
const ICON_AT: usize = 28;
const TIP_AT: usize = 32;
const TIP_CHARS: usize = 128;
const STATE_AT: usize = 288;
const STATE_MASK_AT: usize = 292;
const VERSION_AT: usize = 808;
const GUID_AT: usize = 944;

#[repr(C)]
struct CopyData {
    kind: usize,
    size: u32,
    bytes: *const u8,
}

/// One app's icon.
struct Icon {
    /// HotDock's own number for it, for the panel to point at.
    serial: u64,
    /// The app window that hears about clicks, and the app's number for the icon.
    window: isize,
    id: u32,
    /// Apps may name an icon by a GUID instead.
    guid: Option<[u8; 16]>,
    callback: u32,
    version: u32,
    tip: String,
    hidden: bool,
    /// A copy of the picture: the app may destroy its own at any time.
    picture: isize,
    process: u32,
}

/// An icon as the panel shows it.
pub struct Shown {
    pub serial: u64,
    pub tip: String,
    /// The picture at the size asked for, ready to draw (BGRA, premultiplied).
    pub pixels: Option<Vec<u8>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Press {
    Left,
    Double,
    Right,
}

thread_local! {
    static ICONS: RefCell<Vec<Icon>> = const { RefCell::new(Vec::new()) };
}

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static DOCK: AtomicIsize = AtomicIsize::new(0);
static CHANGED_MESSAGE: AtomicU32 = AtomicU32::new(0);
static CHANGE_POSTED: AtomicBool = AtomicBool::new(false);
static ANNOUNCED_AT: AtomicU64 = AtomicU64::new(0);
static SERIAL: AtomicU64 = AtomicU64::new(1);
static EXPLORER: AtomicIsize = AtomicIsize::new(0);
/// How often Explorer's window got ahead, noticed at once (by the order of windows
/// changing) or only by the timer; and when the apps are to be asked again.
static CAUGHT_AT_ONCE: AtomicU32 = AtomicU32::new(0);
static CAUGHT_LATE: AtomicU32 = AtomicU32::new(0);
static LAST_CATCH: AtomicU64 = AtomicU64::new(0);
static ASK_AGAIN_AT: AtomicU64 = AtomicU64::new(0);
static HOOKS: [AtomicIsize; 2] = [AtomicIsize::new(0), AtomicIsize::new(0)];

/// Creates the hidden window over `place` (the bar) and asks every app to hand its icons
/// over again. `changed_message` is posted to `dock` when the icons change.
pub fn create(dock: HWND, changed_message: u32, place: RECT) -> bool {
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return false };
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
        // Never shown; where the bar is, for apps that ask the taskbar's window where it is.
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS,
            w!(""),
            WS_POPUP,
            place.left,
            place.top,
            place.right - place.left,
            place.bottom - place.top,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            log::error("The notification area's window could not be created.");
            return false;
        };
        let _ = SetPropW(window, MARK, Some(HANDLE(1 as _)));
        DOCK.store(dock.0 as isize, Ordering::SeqCst);
        CHANGED_MESSAGE.store(changed_message, Ordering::SeqCst);
        WINDOW.store(window.0 as isize, Ordering::SeqCst);
        // Explorer puts its taskbar on top now and then (while Start is open, for one);
        // whenever the order of windows changes, the dock's goes back ahead at once.
        for (hook, event) in HOOKS.iter().zip([EVENT_OBJECT_REORDER, EVENT_SYSTEM_FOREGROUND]) {
            let handle = SetWinEventHook(event, event, None, Some(order_changed), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
            hook.store(handle.0 as isize, Ordering::SeqCst);
        }
    }
    announce();
    log::info("Notification area set up; apps asked for their icons.");
    true
}

/// Gives the icons back to Explorer alone: its taskbar has them all already.
pub fn close() {
    for hook in &HOOKS {
        let handle = hook.swap(0, Ordering::SeqCst);
        if handle != 0 {
            unsafe {
                let _ = UnhookWinEvent(HWINEVENTHOOK(handle as _));
            }
        }
    }
    let window = WINDOW.swap(0, Ordering::SeqCst);
    if window != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(window as _));
        }
    }
    ICONS.with(|icons| {
        if let Ok(mut icons) = icons.try_borrow_mut() {
            for icon in icons.drain(..) {
                forget_picture(icon.picture);
            }
        }
    });
}

/// Keeps the hidden window over the bar.
pub fn place(rect: RECT) {
    let window = WINDOW.load(Ordering::SeqCst);
    if window != 0 {
        unsafe {
            let _ = SetWindowPos(
                HWND(window as _),
                None,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }
}

/// Tells every app that the taskbar (re)started, which is when apps hand their icons over.
/// Not Explorer's own taskbar windows, though: told so, they set about something of their
/// own a few seconds later, and the taskbar on another monitor could stay hidden after the
/// dock closed. (Explorer's other windows hear it, so its own icons come too.)
pub fn announce() {
    unsafe {
        ANNOUNCED_AT.store(GetTickCount64(), Ordering::SeqCst);
        let message = RegisterWindowMessageW(w!("TaskbarCreated"));
        let mut windows: Vec<HWND> = Vec::new();
        let _ = EnumWindows(Some(collect), LPARAM(&mut windows as *mut _ as isize));
        for window in windows {
            if crate::taskbar::owner_of(window) == std::process::id() || crate::taskbar::as_tray(window).is_some() {
                continue;
            }
            let _ = SendNotifyMessageW(window, message, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> windows::core::BOOL {
    (*(list.0 as *mut Vec<HWND>)).push(window);
    windows::core::BOOL(1)
}

/// Runs `send` with the hidden window behind Explorer's. What the dock itself sends "to the
/// taskbar" (its own app bar messages) is sent by Windows to the first window of the class,
/// and has to reach Explorer itself: passed on by the hidden window, the strip of the
/// screen the dock keeps did not change.
pub fn aside<R>(send: impl FnOnce() -> R) -> R {
    let ours = WINDOW.load(Ordering::SeqCst);
    if ours == 0 {
        return send();
    }
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    unsafe {
        let _ = SetWindowPos(HWND(ours as _), Some(HWND_BOTTOM), 0, 0, 0, 0, flags);
        if FindWindowW(CLASS, PCWSTR::null()).ok().is_some_and(|first| first.0 as isize == ours) {
            log::warn("The hidden taskbar window is still found first; the dock's message may not reach Explorer.");
        }
    }
    let answer = send();
    unsafe {
        let _ = SetWindowPos(HWND(ours as _), Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
    }
    answer
}

/// Puts the hidden window ahead of Explorer's again if it has fallen behind. Returns
/// whether it had.
pub fn come_first() -> bool {
    let ours = WINDOW.load(Ordering::SeqCst);
    if ours == 0 {
        return false;
    }
    unsafe {
        let first = FindWindowW(CLASS, PCWSTR::null()).ok();
        if first.is_some_and(|first| first.0 as isize == ours) {
            return false;
        }
        let _ = SetWindowPos(HWND(ours as _), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    true
}

/// The order of windows changed somewhere (or Explorer showed its taskbar): if Explorer's
/// window got ahead, the dock's goes back at once. Not more than ten times a second, in
/// case Explorer answers in kind.
pub fn order_changed_now() {
    let now = unsafe { GetTickCount64() };
    if now.saturating_sub(LAST_CATCH.load(Ordering::SeqCst)) < 100 || !come_first() {
        return;
    }
    LAST_CATCH.store(now, Ordering::SeqCst);
    let count = CAUGHT_AT_ONCE.fetch_add(1, Ordering::SeqCst) + 1;
    if count <= 10 || count % 100 == 0 {
        log::info(&format!("Explorer's taskbar got ahead of the dock's notification area; back at once ({count} times so far)."));
    }
}

unsafe extern "system" fn order_changed(_hook: HWINEVENTHOOK, _event: u32, _window: HWND, _object: i32, _child: i32, _thread: u32, _time: u32) {
    order_changed_now();
}

/// Run now and then. If Explorer's window was found ahead here, it may have been so for a
/// while, and icons handed over meanwhile went to it alone: once things are calm again
/// (two seconds without this), the apps are asked again, not more than once in ten seconds.
pub fn keep_first() {
    let now = unsafe { GetTickCount64() };
    if come_first() {
        let count = CAUGHT_LATE.fetch_add(1, Ordering::SeqCst) + 1;
        if count <= 10 || count % 100 == 0 {
            log::info(&format!("Explorer's taskbar got ahead of the dock's notification area; noticed late ({count} times so far)."));
        }
        ASK_AGAIN_AT.store(now + 2000, Ordering::SeqCst);
    }
    let due = ASK_AGAIN_AT.load(Ordering::SeqCst);
    if due != 0 && now >= due && now.saturating_sub(ANNOUNCED_AT.load(Ordering::SeqCst)) > 10_000 {
        ASK_AGAIN_AT.store(0, Ordering::SeqCst);
        log::info("Asking the apps for their icons again.");
        announce();
    }
}

/// Drops the icons of apps whose window is gone (an app that ended without saying so).
pub fn prune() {
    let removed = ICONS.with(|icons| {
        let Ok(mut icons) = icons.try_borrow_mut() else { return false };
        let before = icons.len();
        icons.retain(|icon| {
            let alive = unsafe { IsWindow(Some(HWND(icon.window as _))).as_bool() };
            if !alive {
                forget_picture(icon.picture);
            }
            alive
        });
        icons.len() != before
    });
    if removed {
        changed();
    }
}

/// The icons the panel shows, in the order they came, with pictures `size` pixels square.
pub fn shown(size: u32) -> Vec<Shown> {
    ICONS.with(|icons| {
        icons
            .borrow()
            .iter()
            .filter(|icon| !icon.hidden && icon.picture != 0)
            .map(|icon| Shown {
                serial: icon.serial,
                tip: icon.tip.clone(),
                pixels: crate::icons::of_handle(HICON(icon.picture as _), size),
            })
            .collect()
    })
}

/// The shown icons' numbers and tips, for the test program.
pub fn listed() -> Vec<(u64, String)> {
    ICONS.with(|icons| {
        icons
            .borrow()
            .iter()
            .filter(|icon| !icon.hidden && icon.picture != 0)
            .map(|icon| (icon.serial, icon.tip.clone()))
            .collect()
    })
}

/// The dock has seen the latest change.
pub fn acknowledge() {
    CHANGE_POSTED.store(false, Ordering::SeqCst);
}

/// What the app hears, in the form it asked for (version 4, or the older one).
fn tell(icon: (isize, u32, u32, u32), event: u32, at: POINT) {
    let (window, id, callback, version) = icon;
    let (wparam, lparam) = if version >= 4 {
        let place = (at.x as u16 as usize) | ((at.y as u16 as usize) << 16);
        (place, ((event & 0xFFFF) | ((id & 0xFFFF) << 16)) as isize)
    } else {
        (id as usize, event as isize)
    };
    unsafe {
        let _ = SendNotifyMessageW(HWND(window as _), callback, WPARAM(wparam), LPARAM(lparam));
    }
}

/// The process of the app behind an icon.
pub fn process_of(serial: u64) -> Option<u32> {
    ICONS.with(|icons| icons.borrow().iter().find(|icon| icon.serial == serial).map(|icon| icon.process))
}

fn find_serial(serial: u64) -> Option<((isize, u32, u32, u32), u32)> {
    ICONS.with(|icons| {
        let icons = icons.borrow();
        let icon = icons.iter().find(|icon| icon.serial == serial)?;
        (icon.callback != 0).then_some(((icon.window, icon.id, icon.callback, icon.version), icon.process))
    })
}

/// A click on an icon, passed to its app as the Windows taskbar passes it. `at` is the
/// pointer on the screen.
pub fn press(serial: u64, press: Press, at: POINT) {
    let Some((icon, process)) = find_serial(serial) else { return };
    unsafe {
        // So that the app may bring its window or menu to the front.
        let _ = AllowSetForegroundWindow(process);
    }
    match press {
        Press::Left => {
            tell(icon, WM_LBUTTONDOWN, at);
            tell(icon, WM_LBUTTONUP, at);
            if icon.3 >= 3 {
                tell(icon, NIN_SELECT, at);
            }
        }
        Press::Double => {
            tell(icon, WM_LBUTTONDBLCLK, at);
            tell(icon, WM_LBUTTONUP, at);
        }
        Press::Right => {
            tell(icon, WM_RBUTTONDOWN, at);
            tell(icon, WM_RBUTTONUP, at);
            if icon.3 >= 3 {
                tell(icon, WM_CONTEXTMENU, at);
            }
        }
    }
}

/// The pointer came onto an icon: some apps freshen their tip then.
pub fn hover(serial: u64, at: POINT) {
    if let Some((icon, _)) = find_serial(serial) {
        tell(icon, WM_MOUSEMOVE, at);
    }
}

fn changed() {
    let dock = DOCK.load(Ordering::SeqCst);
    if dock != 0 && !CHANGE_POSTED.swap(true, Ordering::SeqCst) {
        unsafe {
            let _ = PostMessageW(Some(HWND(dock as _)), CHANGED_MESSAGE.load(Ordering::SeqCst), WPARAM(0), LPARAM(0));
        }
    }
}

fn forget_picture(picture: isize) {
    if picture != 0 {
        unsafe {
            let _ = DestroyIcon(HICON(picture as _));
        }
    }
}

/// Explorer's own taskbar window, where everything is passed on to.
fn explorer() -> Option<HWND> {
    let known = EXPLORER.load(Ordering::SeqCst);
    if known != 0 && unsafe { IsWindow(Some(HWND(known as _))).as_bool() } {
        return Some(HWND(known as _));
    }
    let found = crate::taskbar::primary()?;
    EXPLORER.store(found.0 as isize, Ordering::SeqCst);
    Some(found)
}

/// Passes a message on to Explorer's taskbar as it came: sent and answered, or posted.
fn forward(message: u32, wparam: WPARAM, lparam: LPARAM, sent: bool) -> LRESULT {
    let Some(explorer) = explorer() else { return LRESULT(0) };
    unsafe {
        if !sent {
            let _ = PostMessageW(Some(explorer), message, wparam, lparam);
            return LRESULT(0);
        }
        let mut answer = 0usize;
        if SendMessageTimeoutW(explorer, message, wparam, lparam, SMTO_ABORTIFHUNG, 3000, Some(&mut answer)).0 == 0 {
            return LRESULT(0);
        }
        LRESULT(answer as isize)
    }
}

/// Reads the fixed layout of a notification icon message.
struct Notice<'a>(&'a [u8]);

impl Notice<'_> {
    fn number(&self, at: usize) -> u32 {
        self.0.get(at..at + 4).map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])).unwrap_or(0)
    }

    /// A handle stored in 32 bits, widened as Windows widens them.
    fn handle(&self, at: usize) -> isize {
        self.number(at) as i32 as isize
    }

    fn text(&self, at: usize, chars: usize) -> String {
        let Some(bytes) = self.0.get(at..(at + chars * 2).min(self.0.len())) else { return String::new() };
        let units: Vec<u16> = bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).take_while(|unit| *unit != 0).collect();
        String::from_utf16_lossy(&units)
    }

    fn guid(&self) -> Option<[u8; 16]> {
        let bytes: [u8; 16] = self.0.get(GUID_AT..GUID_AT + 16)?.try_into().ok()?;
        bytes.iter().any(|byte| *byte != 0).then_some(bytes)
    }
}

fn find(icons: &[Icon], window: isize, id: u32, guid: Option<[u8; 16]>) -> Option<usize> {
    match guid {
        Some(guid) => icons.iter().position(|icon| icon.guid == Some(guid)),
        None => icons.iter().position(|icon| icon.window == window && icon.id == id),
    }
}

/// Takes in what an app says about one of its icons. Returns whether it was understood.
fn notice(bytes: &[u8]) -> bool {
    let notice = Notice(bytes);
    if notice.number(0) != SIGNATURE {
        return false;
    }
    let message = notice.number(4);
    let flags = notice.number(FLAGS_AT);
    let window = notice.handle(WINDOW_AT);
    let id = notice.number(ID_AT);
    let guid = if flags & NIF_GUID != 0 { notice.guid() } else { None };
    ICONS.with(|icons| {
        let Ok(mut icons) = icons.try_borrow_mut() else { return false };
        let found = find(&icons, window, id, guid);
        match message {
            // An icon that is already here is changed; one that is not (the app added it
            // before HotDock started and only now changes it) is taken in.
            NIM_ADD | NIM_MODIFY => {
                let index = match found {
                    Some(index) => index,
                    None => {
                        if window == 0 || !unsafe { IsWindow(Some(HWND(window as _))).as_bool() } {
                            return false;
                        }
                        // Which program, so that a missing icon can be told apart later
                        // (only the program's file name goes to the log).
                        let program = crate::tracker::program_of(HWND(window as _)).unwrap_or_default();
                        let name = program.rsplit('\\').next().unwrap_or_default().to_owned();
                        log::info(&format!("Notification icon taken in: {name} (version {}).", notice.number(VERSION_AT)));
                        icons.push(Icon {
                            serial: SERIAL.fetch_add(1, Ordering::SeqCst),
                            window,
                            id,
                            guid,
                            callback: 0,
                            version: 0,
                            tip: String::new(),
                            hidden: false,
                            picture: 0,
                            process: crate::taskbar::owner_of(HWND(window as _)),
                        });
                        icons.len() - 1
                    }
                };
                let icon = &mut icons[index];
                if window != 0 && window != icon.window {
                    icon.window = window;
                    icon.process = crate::taskbar::owner_of(HWND(window as _));
                }
                if flags & NIF_MESSAGE != 0 {
                    icon.callback = notice.number(CALLBACK_AT);
                }
                if flags & NIF_ICON != 0 {
                    forget_picture(icon.picture);
                    let handle = notice.handle(ICON_AT);
                    icon.picture = if handle == 0 {
                        0
                    } else {
                        unsafe { CopyIcon(HICON(handle as _)) }.map(|copy| copy.0 as isize).unwrap_or(0)
                    };
                }
                if flags & NIF_TIP != 0 {
                    icon.tip = notice.text(TIP_AT, TIP_CHARS);
                }
                if flags & NIF_STATE != 0 && notice.number(STATE_MASK_AT) & NIS_HIDDEN != 0 {
                    icon.hidden = notice.number(STATE_AT) & NIS_HIDDEN != 0;
                }
                true
            }
            NIM_DELETE => match found {
                Some(index) => {
                    let icon = icons.remove(index);
                    forget_picture(icon.picture);
                    true
                }
                None => false,
            },
            NIM_SETVERSION => match found {
                Some(index) => {
                    icons[index].version = notice.number(VERSION_AT);
                    true
                }
                None => false,
            },
            _ => false,
        }
    })
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_COPYDATA => {
            // Explorer first, so that its taskbar knows all that HotDock does.
            let answer = forward(message, wparam, lparam, true);
            let data = lparam.0 as *const CopyData;
            if data.is_null() || (*data).kind != COPY_NOTIFY {
                return answer;
            }
            let data = &*data;
            let bytes = if data.bytes.is_null() { &[][..] } else { std::slice::from_raw_parts(data.bytes, data.size as usize) };
            let understood = notice(bytes);
            if understood {
                changed();
            }
            // Explorer may refuse an icon it has had since before HotDock started; the app
            // must not think it failed.
            LRESULT((understood || answer.0 != 0) as isize)
        }
        // What other programs ask of the taskbar window directly, Explorer answers.
        WM_COMMAND | 0x0400..=0xBFFF => forward(message, wparam, lparam, InSendMessage().as_bool()),
        _ => DefWindowProcW(window, message, wparam, lparam),
    }
}
