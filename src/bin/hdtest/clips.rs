//! Short clips of the dock for the README, made instead of the test when
//! `hdtest-mode.txt` next to hdtest.exe says "clips": a tour along the widgets and a
//! window's preview, App colours under a window that fills the screen, and moving a widget
//! while the dock is being edited.
//!
//! The dock shows made-up numbers (no account of anyone's), the pointer stays away from the
//! user's own open apps (their previews would show their windows), and the only window
//! shown is one of this program's. Each clip is written as `clip-<name>.hdclip`: the screen
//! inside a rectangle about thirty times a second, the pointer drawn in, keeping only the
//! blocks that changed since the frame before. tools/clip.py makes pictures of them.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC, DeleteObject, EndPaint,
    FillRect, GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, PAINTSTRUCT,
    SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DrawIconEx, FindWindowW, GetClientRect, GetCursorInfo, GetIconInfo,
    PostMessageW, RegisterClassW, SetCursorPos, ShowWindow, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, HICON, ICONINFO,
    SW_MAXIMIZE, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WM_CLOSE, WM_PAINT, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};

use super::{edit_state, guard, key, log_since, menu_rect, mouse, page_order, paths, press_key, probe, pump, right_click, saved_prefs_root, shown_apps, wait_until, Run};
use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};

/// The demo window's colours (and the dock's under it, with App colours): a dark app.
const DEMO_BACK: (u8, u8, u8) = (0x1B, 0x22, 0x36);
const DEMO_SIDE: (u8, u8, u8) = (0x22, 0x2B, 0x42);
const DEMO_CARD: (u8, u8, u8) = (0x2B, 0x36, 0x52);
const DOCK_BAR: &str = "#1B2236";
const DOCK_BACK: &str = "#141A2A";

/// Frames a second the recorder aims for, and the blocks it compares.
const FPS: u64 = 30;
const TILE_W: usize = 64;
const TILE_H: usize = 32;

/// `hero_only`: just the main picture, no clips (a quarter of a minute, the pointer still).
pub fn run(run: &mut Run, hero_only: bool) {
    use hotdock::instance;
    // The dock for the clips: the Claude and GitHub tiles with made-up numbers, a made-up
    // track playing, and the demo window's colours for App colours.
    std::env::set_var("HOTDOCK_CLAUDE", "sample");
    std::env::set_var("HOTDOCK_GITHUB", "sample");
    // The track Windows has in front (or a made-up one), with a cover of HotDock's colours
    // rather than the album's.
    let (title, artist) = hotdock::media::current_track().unwrap_or_else(|| ("Song title".into(), "Artist".into()));
    std::env::set_var("HOTDOCK_MEDIA", format!("sample:{title}|{artist}"));
    std::env::set_var(
        "HOTDOCK_APP_COLOURS",
        json!([{ "exe": "hdtest.exe", "bar": DOCK_BAR, "back": DOCK_BACK }]).to_string(),
    );
    let started = run.start_dock("clips");
    for name in ["HOTDOCK_CLAUDE", "HOTDOCK_GITHUB", "HOTDOCK_MEDIA", "HOTDOCK_APP_COLOURS"] {
        std::env::remove_var(name);
    }
    if started.is_none() {
        return;
    }
    // Keys and clicks reach only HotDock's windows and this program's.
    guard(probe::shown_dock_pid().unwrap_or(0), None);
    wait_until(3500, || false);
    let mut scene = json!({ "name": "clips" });
    match probe::take().dock_rect {
        Some(dock) => {
            if hero_only {
                scene["hero"] = hero(run);
            } else {
                // The user's windows out of the way (Win+M), so that the desktop is behind
                // the dock; Win+Shift+M brings them back.
                minimize_all(true);
                rest(1500);
                scene["tour"] = tour(run, dock);
                scene["colours"] = colours(run, dock);
                scene["editing"] = editing(run, dock);
                minimize_all(false);
                rest(800);
            }
        }
        None => run.errors.push("clips: no dock".into()),
    }
    guard(0, None);
    instance::signal(instance::EXIT_EVENT);
    let closed = wait_until(8000, || probe::dock_window().is_none());
    run.check("clips", "the dock for the clips did not close", closed.is_some());
    run.scenes.push(scene);
}

/// The README's main picture: the main screen with this dock on it, the windows out of the
/// way for a moment (Win+D, and again to bring them back).
fn hero(run: &mut Run) -> Value {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_D, VK_LWIN};
    let show_desktop = || {
        for (which, down) in [(VK_LWIN, true), (VK_D, true), (VK_D, false), (VK_LWIN, false)] {
            key(which, down);
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    let (screen, _) = probe::primary_monitor();
    unsafe {
        let _ = SetCursorPos(screen.right - 4, screen.top + 300);
    }
    show_desktop();
    rest(1800);
    let taken = probe::capture([screen.left, screen.top, screen.right, screen.bottom], &run.folder.join("hero.bmp"));
    show_desktop();
    rest(1200);
    run.check("clips", "the main screen could not be pictured", taken);
    json!({ "taken": taken, "screen": [screen.left, screen.top, screen.right, screen.bottom] })
}

/// Win+M (minimise every window) or Win+Shift+M (bring them back).
fn minimize_all(down: bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LWIN, VK_M, VK_SHIFT};
    let keys: &[_] = if down { &[VK_LWIN, VK_M] } else { &[VK_LWIN, VK_SHIFT, VK_M] };
    for which in keys {
        key(*which, true);
        std::thread::sleep(Duration::from_millis(30));
    }
    for which in keys.iter().rev() {
        key(*which, false);
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// The bar's cells: their kind, name, left edge and width (screen pixels) and windows.
fn cells(run: &Run, dock: [i32; 4]) -> Vec<(String, String, i32, i32, i64)> {
    shown_apps(run)
        .into_iter()
        .map(|cell| {
            (
                cell["kind"].as_str().unwrap_or("").to_string(),
                cell["name"].as_str().unwrap_or("").to_string(),
                dock[0] + cell["left"].as_f64().unwrap_or(0.0) as i32,
                cell["width"].as_f64().unwrap_or(0.0) as i32,
                cell["windows"].as_i64().unwrap_or(0),
            )
        })
        .collect()
}

/// The bar from its first cell to its last, with room for its glass around them.
fn bar_span(run: &Run, dock: [i32; 4]) -> (i32, i32) {
    let all = cells(run, dock);
    let left = all.iter().map(|cell| cell.2).min().unwrap_or(dock[0]);
    let right = all.iter().map(|cell| cell.2 + cell.3).max().unwrap_or(dock[2]);
    ((left - 28).max(dock[0]), (right + 28).min(dock[2]))
}

fn centre_of(run: &Run, dock: [i32; 4], kind: &str) -> Option<i32> {
    cells(run, dock).into_iter().find(|cell| cell.0 == kind).map(|cell| cell.2 + cell.3 / 2)
}

/// Moves the pointer from where it is to `to` in `ms`, slow at both ends, as a hand would.
fn glide_to(to: (i32, i32), ms: u64) {
    let mut from = windows::Win32::Foundation::POINT::default();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut from);
    }
    let start = Instant::now();
    let total = Duration::from_millis(ms.max(1));
    loop {
        let t = (start.elapsed().as_secs_f64() / total.as_secs_f64()).min(1.0);
        let eased = 0.5 - 0.5 * (std::f64::consts::PI * t).cos();
        let x = from.x as f64 + (to.0 - from.x) as f64 * eased;
        let y = from.y as f64 + (to.1 - from.y) as f64 * eased;
        unsafe {
            let _ = SetCursorPos(x.round() as i32, y.round() as i32);
        }
        pump();
        if t >= 1.0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}

/// Rests with this program's windows answering Windows.
fn rest(ms: u64) {
    wait_until(ms, || false);
}

/// Presses at `from`, glides to `to` and lets go there.
fn drag_slowly(from: (i32, i32), to: (i32, i32), ms: u64) {
    glide_to(from, 250);
    rest(150);
    mouse(MOUSEEVENTF_LEFTDOWN);
    rest(120);
    glide_to(to, ms);
    rest(220);
    mouse(MOUSEEVENTF_LEFTUP);
}

/// Along the widgets (each widens under the pointer), over to the demo window's app (its
/// preview), and on to the system and GitHub tiles.
fn tour(run: &mut Run, dock: [i32; 4]) -> Value {
    let Some(demo) = open_demo(160, 140, 960, 600) else {
        run.errors.push("clips: the demo window could not be opened".into());
        return Value::Null;
    };
    let ours = |run: &Run| cells(run, dock).into_iter().find(|cell| cell.1 == "hdtest" && cell.4 > 0);
    let shown = wait_until(4000, || ours(run).is_some());
    rest(600);
    let y = (dock[1] + dock[3]) / 2;
    let above = dock[1] - 130;
    let (left, right) = bar_span(run, dock);
    let (Some(media), Some(claude), Some(app), Some(system), Some(github)) = (
        centre_of(run, dock, "media"),
        centre_of(run, dock, "claude"),
        ours(run).map(|cell| cell.2 + cell.3 / 2),
        centre_of(run, dock, "system"),
        centre_of(run, dock, "github"),
    ) else {
        destroy(demo);
        run.errors.push(format!("clips: the tour's tiles are not all on the dock (demo shown after {shown:?} ms)"));
        return Value::Null;
    };
    unsafe {
        let _ = SetCursorPos(media - 120, dock[1] - 420);
    }
    rest(300);
    let recorder = Recorder::start([left, dock[1] - 300, right, dock[3]], run.folder.join("clip-tour.hdclip"));
    rest(700);
    glide_to((media, y), 900);
    rest(1500);
    glide_to((claude, y), 700);
    rest(1500);
    glide_to((claude, above), 350);
    glide_to((app, above), 900);
    glide_to((app, y), 350);
    rest(1800);
    glide_to((app, dock[1] - 360), 600);
    glide_to((system, above), 800);
    glide_to((system, y), 350);
    rest(1500);
    glide_to((github, y), 600);
    rest(1500);
    glide_to((github + 60, dock[1] - 420), 700);
    rest(700);
    let made = recorder.finish();
    destroy(demo);
    made
}

/// A dark window fills the screen: the dock takes its colours; it closes: they go.
fn colours(run: &mut Run, dock: [i32; 4]) -> Value {
    if saved_prefs_root()["prefs"]["apps.on"].as_bool() == Some(false) {
        return json!({ "skipped": "App colours are off" });
    }
    let log_from = std::fs::metadata(paths::log_file()).map(|m| m.len()).unwrap_or(0);
    let painted = |needle: &str| log_since(log_from).lines().filter(|line| line.contains(needle)).count();
    let (left, right) = bar_span(run, dock);
    unsafe {
        let _ = SetCursorPos((left + right) / 2, dock[1] - 700);
    }
    rest(400);
    let recorder = Recorder::start([left, dock[1] - 260, right, dock[3]], run.folder.join("clip-colours.hdclip"));
    rest(1300);
    let Some(demo) = open_demo(300, 200, 1000, 640) else {
        recorder.finish();
        return Value::Null;
    };
    unsafe {
        let _ = ShowWindow(demo, SW_MAXIMIZE);
    }
    let took = wait_until(3000, || painted("App colours: Some(") > 0);
    rest(2200);
    destroy(demo);
    let let_go = wait_until(3000, || painted("App colours: None") > 0);
    rest(1600);
    let mut made = recorder.finish();
    run.check("clips", "the dock did not take the demo window's colours", took.is_some());
    run.check("clips", "the dock kept the demo window's colours after it closed", let_go.is_some());
    made["tookAfterMs"] = json!(took);
    made
}

/// "Edit dock" from the bar's menu; a widget dragged past its neighbour and back; the
/// settings window closed, and the "−" badges go.
fn editing(run: &mut Run, dock: [i32; 4]) -> Value {
    let before = page_order(&saved_prefs_root()["prefs"]);
    let y = (dock[1] + dock[3]) / 2;
    let Some(clock) = centre_of(run, dock, "clock") else { return Value::Null };
    right_click(clock, y);
    let menu = wait_until(2000, || menu_rect().is_some());
    rest(200);
    if menu.is_some() {
        press_key(VK_DOWN);
        rest(120);
        press_key(VK_DOWN);
        rest(120);
        press_key(VK_RETURN);
    }
    let on = wait_until(8000, || edit_state(&run.folder)["editing"] == json!(true));
    if on.is_none() {
        run.errors.push("clips: \"Edit dock\" did not start editing the dock".into());
        close_settings();
        return Value::Null;
    }
    rest(900);
    let widgets = |run: &Run| edit_state(&run.folder)["widgets"].as_array().cloned().unwrap_or_default();
    let centre = |run: &Run, id: &str| {
        widgets(run).into_iter().find(|item| item["id"] == json!(id)).map(|item| {
            dock[0] + (item["left"].as_f64().unwrap_or(0.0) + item["width"].as_f64().unwrap_or(0.0) / 2.0) as i32
        })
    };
    let (left, right) = bar_span(run, dock);
    unsafe {
        let _ = SetCursorPos((left + right) / 2, dock[1] - 500);
    }
    rest(300);
    let recorder = Recorder::start([left, dock[1] - 70, right, dock[3]], run.folder.join("clip-editing.hdclip"));
    rest(900);
    let mut moved = json!(null);
    if let (Some(system), Some(github)) = (centre(run, "system"), centre(run, "github")) {
        drag_slowly((github, y), (system - 20, y), 1100);
        let swapped = wait_until(2000, || {
            let now = page_order(&saved_prefs_root()["prefs"]);
            now.iter().position(|id| id == "github") < now.iter().position(|id| id == "system")
        });
        rest(900);
        if let (Some(system), Some(github)) = (centre(run, "system"), centre(run, "github")) {
            drag_slowly((github, y), (system + 20, y), 1100);
        }
        let back = wait_until(2000, || page_order(&saved_prefs_root()["prefs"]) == before);
        rest(900);
        moved = json!({ "swappedAfterMs": swapped, "backAfterMs": back });
    }
    glide_to(((left + right) / 2, dock[1] - 500), 600);
    rest(300);
    close_settings();
    wait_until(3000, || edit_state(&run.folder)["editing"] == json!(false));
    rest(1300);
    let mut made = recorder.finish();
    made["moved"] = moved;
    let after = page_order(&saved_prefs_root()["prefs"]);
    run.check("clips", &format!("the widgets are {after:?} after the editing clip, not {before:?}"), after == before);
    made
}

fn close_settings() {
    unsafe {
        if let Ok(settings) = FindWindowW(w!("HotDockSettings"), None) {
            let _ = PostMessageW(Some(settings), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

fn destroy(window: HWND) {
    unsafe {
        let _ = DestroyWindow(window);
    }
    pump();
}

/// A window of this program's that looks like a dark app: a side bar and a few cards.
fn open_demo(x: i32, y: i32, width: i32, height: i32) -> Option<HWND> {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(demo_proc),
            hInstance: instance.into(),
            lpszClassName: w!("HotDockDemoWindow"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("HotDockDemoWindow"),
            w!("Demo window"),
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
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const i32 as *const _, 4);
        let caption = colorref(DEMO_BACK);
        let _ = DwmSetWindowAttribute(window, DWMWA_CAPTION_COLOR, &caption as *const COLORREF as *const _, 4);
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        pump();
        Some(window)
    }
}

fn colorref((r, g, b): (u8, u8, u8)) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

unsafe extern "system" fn demo_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message != WM_PAINT {
        return DefWindowProcW(window, message, wparam, lparam);
    }
    let mut paint = PAINTSTRUCT::default();
    let dc = BeginPaint(window, &mut paint);
    let mut area = RECT::default();
    let _ = GetClientRect(window, &mut area);
    let fill = |rect: RECT, colour: (u8, u8, u8)| {
        let brush = CreateSolidBrush(colorref(colour));
        FillRect(dc, &rect, brush);
        let _ = DeleteObject(brush.into());
    };
    fill(area, DEMO_BACK);
    let side = (area.right / 5).max(120);
    fill(RECT { left: 0, top: 0, right: side, bottom: area.bottom }, DEMO_SIDE);
    let gap = (area.right / 40).max(16);
    let card_w = ((area.right - side - 4 * gap) / 3).max(40);
    for column in 0..3 {
        let left = side + gap + column * (card_w + gap);
        fill(RECT { left, top: gap * 3, right: left + card_w, bottom: gap * 3 + card_w * 2 / 3 }, DEMO_CARD);
    }
    fill(RECT { left: side + gap, top: gap * 4 + card_w * 2 / 3, right: area.right - gap, bottom: area.bottom - gap }, DEMO_SIDE);
    let _ = EndPaint(window, &paint);
    LRESULT(0)
}

/// Records the screen inside a rectangle on a thread of its own until `finish`.
struct Recorder {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Value>>,
}

impl Recorder {
    fn start(rect: [i32; 4], path: PathBuf) -> Recorder {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::spawn(move || record(rect, &path, &flag));
        Recorder { stop, thread: Some(thread) }
    }

    fn finish(mut self) -> Value {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.take().and_then(|thread| thread.join().ok()).unwrap_or(Value::Null)
    }
}

/// The file: "HDCLIP1\0", then width, height, block width and block height (u32, little
/// endian); then each frame: its time (ms since the start) and how many blocks follow
/// (u32 each), and each block: its column and row (u16 each) and its pixels, top row first,
/// four bytes a pixel (blue, green, red, unused).
fn record(rect: [i32; 4], path: &Path, stop: &AtomicBool) -> Value {
    let (width, height) = ((rect[2] - rect[0]).max(1), (rect[3] - rect[1]).max(1));
    let (w, h) = (width as usize, height as usize);
    let Ok(file) = File::create(path) else { return json!({ "error": "the clip file could not be made" }) };
    let mut out = BufWriter::with_capacity(16 << 20, file);
    let mut header = b"HDCLIP1\0".to_vec();
    for value in [w as u32, h as u32, TILE_W as u32, TILE_H as u32] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    let _ = out.write_all(&header);
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let (columns, rows) = (w.div_ceil(TILE_W), h.div_ceil(TILE_H));
    let mut now = vec![0u8; w * h * 4];
    let mut before = vec![0u8; w * h * 4];
    let (mut frames, mut late, mut bytes) = (0u64, 0u64, header.len() as u64);
    let start = Instant::now();
    let period = Duration::from_micros(1_000_000 / FPS);
    let mut next = start;
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        while !stop.load(Ordering::SeqCst) {
            let at = start.elapsed().as_millis() as u32;
            let previous = SelectObject(memory, bitmap.into());
            let _ = BitBlt(memory, 0, 0, width, height, Some(screen), rect[0], rect[1], SRCCOPY);
            draw_pointer(memory, rect);
            SelectObject(memory, previous);
            GetDIBits(screen, bitmap, 0, height as u32, Some(now.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
            // The blocks that changed (all of them in the first frame).
            let mut changed = Vec::new();
            for row in 0..rows {
                for column in 0..columns {
                    let (x0, y0) = (column * TILE_W, row * TILE_H);
                    let (x1, y1) = ((x0 + TILE_W).min(w), (y0 + TILE_H).min(h));
                    let differs = frames == 0
                        || (y0..y1).any(|y| {
                            let span = (y * w + x0) * 4..(y * w + x1) * 4;
                            now[span.clone()] != before[span]
                        });
                    if differs {
                        changed.push((column, row, x0, y0, x1, y1));
                    }
                }
            }
            let mut frame = Vec::with_capacity(8 + changed.len() * (4 + TILE_W * TILE_H * 4));
            frame.extend_from_slice(&at.to_le_bytes());
            frame.extend_from_slice(&(changed.len() as u32).to_le_bytes());
            for (column, row, x0, y0, x1, y1) in changed {
                frame.extend_from_slice(&(column as u16).to_le_bytes());
                frame.extend_from_slice(&(row as u16).to_le_bytes());
                for y in y0..y1 {
                    frame.extend_from_slice(&now[(y * w + x0) * 4..(y * w + x1) * 4]);
                }
            }
            let _ = out.write_all(&frame);
            bytes += frame.len() as u64;
            // Never more than this on the user's disk: a moving wallpaper changes everything.
            if bytes > 1_500_000_000 {
                break;
            }
            std::mem::swap(&mut now, &mut before);
            frames += 1;
            next += period;
            let current = Instant::now();
            if current < next {
                std::thread::sleep(next - current);
            } else {
                late += 1;
                next = current;
            }
        }
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
    }
    let _ = out.flush();
    let seconds = start.elapsed().as_secs_f64();
    json!({
        "file": path.file_name().map(|name| name.to_string_lossy().into_owned()),
        "rect": rect, "frames": frames, "seconds": (seconds * 100.0).round() / 100.0,
        "late": late, "megabytes": (bytes as f64 / 1_048_576.0 * 10.0).round() / 10.0
    })
}

/// The pointer, drawn where it is (screen captures leave it out).
unsafe fn draw_pointer(dc: windows::Win32::Graphics::Gdi::HDC, rect: [i32; 4]) {
    let mut cursor = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
    if GetCursorInfo(&mut cursor).is_err() || cursor.flags != CURSOR_SHOWING || cursor.hCursor.is_invalid() {
        return;
    }
    let icon = HICON(cursor.hCursor.0);
    let mut parts = ICONINFO::default();
    if GetIconInfo(icon, &mut parts).is_err() {
        return;
    }
    let x = cursor.ptScreenPos.x - parts.xHotspot as i32 - rect[0];
    let y = cursor.ptScreenPos.y - parts.yHotspot as i32 - rect[1];
    let _ = DrawIconEx(dc, x, y, icon, 0, 0, 0, None, DI_NORMAL);
    if !parts.hbmMask.is_invalid() {
        let _ = DeleteObject(parts.hbmMask.into());
    }
    if !parts.hbmColor.is_invalid() {
        let _ = DeleteObject(parts.hbmColor.into());
    }
}
