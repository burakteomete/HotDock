//! The panel that opens above a group's button: the group's name and how many apps it
//! holds, then its apps in a grid, each with its icon, its name and a dot while it runs.
//! A click opens an app; dragging one moves it in the group (the first four are what the
//! button shows); a click on the name renames the group.

use super::*;

use std::cell::RefCell;
use std::time::Duration;

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::UI::Composition::{ContainerVisual as Container, ShapeVisual as Shape};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, PtInRect, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetForegroundWindow, KillTimer, LoadCursorW, RegisterClassExW, SetForegroundWindow, SetTimer, SetWindowPos,
    ShowWindow, CS_DBLCLKS, HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WA_INACTIVE, WM_ACTIVATE, WM_CHAR, WM_KEYDOWN,
    WM_LBUTTONDOWN as LEFT_DOWN, WM_LBUTTONUP as LEFT_UP, WM_MOUSEMOVE, WM_RBUTTONUP as RIGHT_UP, WM_TIMER, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::gfx::{self, color, v2, v3, Gfx};

const CLASS: PCWSTR = w!("HotDockGroupPanel");
const WM_MOUSELEAVE_: u32 = 0x02A3;
/// While a menu of the panel's is up: how often it looks whether the menu is gone.
const MENU_TIMER: usize = 1;
const MENU_CHECK_MS: u32 = 100;

/// Sizes at 100% scale.
const EDGE: f32 = 14.0;
/// The name is a little smaller than a heading, and the count smaller than the name.
const TITLE_SIZE: f32 = 12.5;
const COUNT_SIZE: f32 = 10.5;
const TITLE_HEIGHT: f32 = 20.0;
const TITLE_GAP: f32 = 6.0;
const CELL_WIDTH: f32 = 78.0;
/// The apps' icons are as large as on the dock; the cells are as tall as they need to be:
/// room above the icon, the icon, room for the dot, the name and room under it.
const ICON_TOP: f32 = 9.0;
const NAME_GAP: f32 = 10.0;
const NAME_HEIGHT: f32 = 15.0;
const CELL_BOTTOM: f32 = 7.0;
const DOT: f32 = 4.0;
const NAME_SIZE: f32 = 11.5;
const CORNER: f32 = 18.0;
const CELL_CORNER: f32 = 12.0;
const COLUMNS: usize = 4;
/// How far the pointer moves with the button held before an app is being dragged.
const DRAG_SLACK: f32 = 5.0;

/// An app once it is on the panel.
struct Placed {
    entry: Entry,
    visual: Container,
}

/// Renaming: the name as typed so far, and whether it is still all selected (the first key
/// typed replaces it).
struct Editing {
    text: String,
    selected: bool,
}

/// An app being dragged on the panel: which (in `cells`), and from its top left corner to
/// the pointer.
struct Moving {
    index: usize,
    grab: (f32, f32),
}

#[derive(Default)]
struct GroupState {
    popup: isize,
    gfx: Option<Gfx>,
    _target: Option<windows::UI::Composition::Desktop::DesktopWindowTarget>,
    root: Option<Container>,
    plate: Option<Shape>,
    folder: Option<apps::Folder>,
    cells: Vec<Placed>,
    columns: usize,
    grid_top: f32,
    /// How large the apps' icons are (the dock's own size), in pixels.
    icon: u32,
    title: RECT,
    hot: Option<usize>,
    tracking: bool,
    shown: bool,
    place: RECT,
    anchor_x: i32,
    dock_top: i32,
    dpi: u32,
    editing: Option<Editing>,
    /// Where the button went down on an app (which, and where), until it is let go.
    pressed: Option<(usize, POINT)>,
    moving: Option<Moving>,
    /// An app's menu is up: the panel stays open while it is.
    menu: bool,
}

thread_local! {
    static STATE: RefCell<GroupState> = RefCell::new(GroupState::default());
}

/// Creates the (hidden) panel window. `gfx` is what the dock draws with.
pub(super) fn create(gfx: &Gfx) -> bool {
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return false };
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
        let Ok(popup) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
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
        ) else {
            return false;
        };
        gfx::allow_glass(popup);
        let Ok((target, root)) = gfx.attach(popup) else { return false };
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.popup = popup.0 as isize;
            state.gfx = Some(gfx.clone());
            state._target = Some(target);
            state.root = Some(root);
        });
        true
    }
}

/// The group whose panel is up, if one is.
pub(super) fn shown_id() -> Option<u32> {
    STATE.with(|state| state.try_borrow().ok().filter(|state| state.shown).and_then(|state| state.folder.as_ref().map(|folder| folder.id)))
}

pub(super) fn is_shown() -> bool {
    shown_id().is_some()
}

/// Each app's name and place on the screen while the panel is up, and the panel's own place
/// (for the test program).
pub(super) fn cells() -> Option<(RECT, Vec<(String, [i32; 4])>)> {
    STATE.with(|state| {
        let state = state.try_borrow().ok()?;
        if !state.shown {
            return None;
        }
        let scale = state.dpi as f32 / 96.0;
        let list = (0..state.cells.len())
            .map(|index| {
                let (left, top) = slot(&state, index, scale);
                let (left, top) = (state.place.left + left as i32, state.place.top + top as i32);
                let (width, height) = cell_size(&state, scale);
                let (width, height) = (width as i32, height as i32);
                (state.cells[index].entry.name.clone(), [left, top, left + width, top + height])
            })
            .collect();
        Some((state.place, list))
    })
}

/// How wide and tall a cell is, in pixels.
fn cell_size(state: &GroupState, scale: f32) -> (f32, f32) {
    let px = |units: f32| (units * scale).round();
    (px(CELL_WIDTH), px(ICON_TOP) + state.icon as f32 + px(NAME_GAP) + px(NAME_HEIGHT) + px(CELL_BOTTOM))
}

/// Where the cell at `index` goes, from the panel's top left corner.
fn slot(state: &GroupState, index: usize, scale: f32) -> (f32, f32) {
    let columns = state.columns.max(1);
    let px = |units: f32| (units * scale).round();
    let (width, height) = cell_size(state, scale);
    (px(EDGE) + (index % columns) as f32 * width, state.grid_top + (index / columns) as f32 * height)
}

/// Draws the panel for its group. Returns its width and height.
fn build(state: &mut GroupState) -> Result<(i32, i32)> {
    let (Some(gfx), Some(root), Some(folder)) = (state.gfx.clone(), state.root.clone(), state.folder.clone()) else { return Ok((0, 0)) };
    let scale = state.dpi as f32 / 96.0;
    let px = move |units: f32| (units * scale).round();
    let children = root.Children()?;
    children.RemoveAll()?;
    state.cells.clear();
    state.plate = None;

    // The title: the name (or the field it is typed into) and how many apps.
    let name = state.editing.as_ref().map_or(folder.name.clone(), |editing| editing.text.clone());
    let title = gfx.text(if name.is_empty() { " " } else { &name }, gfx::UI_FONT, px(TITLE_SIZE), 600, gfx::TEXT)?;
    let count = gfx.text(&format!("  ·  {}", words::app_count(folder.apps.len())), gfx::UI_FONT, px(COUNT_SIZE), 400, gfx::QUIET_TEXT)?;
    let columns = folder.apps.len().clamp(1, COLUMNS);
    let rows = folder.apps.len().div_ceil(columns).max(1);
    let field_room = px(160.0);
    let title_width = if state.editing.is_some() { title.width.max(field_room) + px(12.0) } else { title.width + count.width };
    let width = (2.0 * px(EDGE) + columns as f32 * px(CELL_WIDTH)).max(2.0 * px(EDGE) + title_width).ceil();
    let grid_top = px(EDGE) + px(TITLE_HEIGHT) + px(TITLE_GAP);
    let height = (grid_top + rows as f32 * cell_size(state, scale).1 + px(EDGE) * 0.5).ceil();
    gfx.panel(&root, width, height, px(CORNER))?;
    state.columns = columns;
    state.grid_top = grid_top;

    let title_top = px(EDGE) + ((px(TITLE_HEIGHT) - title.height) / 2.0).round();
    let left = px(EDGE);
    if let Some(editing) = &state.editing {
        // The field: a light plate across the panel, the name in it, all of it marked while
        // still selected, and the caret after it.
        let field = gfx.rounded_rect(width - 2.0 * px(EDGE) + px(12.0), px(TITLE_HEIGHT) + px(6.0), px(8.0), color(0x2A, 0xFF, 0xFF, 0xFF))?;
        field.SetOffset(v3(left - px(6.0), px(EDGE) - px(3.0)))?;
        children.InsertAtTop(&field)?;
        if editing.selected && !editing.text.is_empty() {
            let mark = gfx.rounded_rect(title.width + px(4.0), title.height + px(2.0), px(3.0), color(0x99, 0x0A, 0x84, 0xFF))?;
            mark.SetOffset(v3(left - px(2.0), title_top - px(1.0)))?;
            children.InsertAtTop(&mark)?;
        }
        let label = gfx.label(&title)?;
        label.SetOffset(v3(left, title_top))?;
        children.InsertAtTop(&label)?;
        let caret = gfx.rounded_rect(px(1.5).max(1.0), title.height, 0.0, gfx::TEXT)?;
        let after = if editing.text.is_empty() { 0.0 } else { title.width };
        caret.SetOffset(v3(left + after + px(1.0), title_top))?;
        // Blinking, as a caret does.
        let blink = gfx.compositor.CreateScalarKeyFrameAnimation()?;
        blink.InsertKeyFrame(0.0, 1.0)?;
        blink.InsertKeyFrame(0.49, 1.0)?;
        blink.InsertKeyFrame(0.5, 0.0)?;
        blink.InsertKeyFrame(0.99, 0.0)?;
        blink.SetDuration(Duration::from_millis(1060).into())?;
        blink.SetIterationBehavior(windows::UI::Composition::AnimationIterationBehavior::Forever)?;
        caret.StartAnimation(&HSTRING::from("Opacity"), &blink)?;
        children.InsertAtTop(&caret)?;
    } else {
        let label = gfx.label(&title)?;
        label.SetOffset(v3(left, title_top))?;
        children.InsertAtTop(&label)?;
        let count_label = gfx.label(&count)?;
        count_label.SetOffset(v3(left + title.width, px(EDGE) + ((px(TITLE_HEIGHT) - count.height) / 2.0).round()))?;
        children.InsertAtTop(&count_label)?;
    }
    state.title = RECT { left: (left - px(6.0)) as i32, top: (px(EDGE) - px(3.0)) as i32, right: (width - px(EDGE) + px(6.0)) as i32, bottom: (px(EDGE) + px(TITLE_HEIGHT) + px(3.0)) as i32 };

    let (cell_width, cell_height) = cell_size(state, scale);
    let plate = gfx.rounded_rect(cell_width, cell_height, px(CELL_CORNER), gfx::PLATE)?;
    plate.SetOpacity(0.0)?;
    children.InsertAtTop(&plate)?;
    state.plate = Some(plate);

    let (dot_r, dot_g, dot_b) = look().dot;
    let front = LAST_FRONT.load(Ordering::SeqCst);
    let icon = state.icon as f32;
    for (index, entry) in folder.apps.iter().enumerate() {
        let cell = gfx.compositor.CreateContainerVisual()?;
        cell.SetSize(v2(cell_width, cell_height))?;
        let (x, y) = slot(state, index, scale);
        cell.SetOffset(v3(x, y))?;
        let icon_left = ((px(CELL_WIDTH) - icon) / 2.0).round();
        if let Some(pixels) = crate::icons::load(&entry.icon, icon as u32) {
            let picture = gfx.picture(&pixels, icon as u32)?;
            picture.SetOffset(v3(icon_left, px(ICON_TOP)))?;
            cell.Children()?.InsertAtTop(&picture)?;
        }
        if !entry.windows.is_empty() {
            let wide = entry.windows.contains(&front);
            let dot_width = if wide { (px(DOT) * 3.5).round() } else { px(DOT) };
            let alpha = if wide { 0xFF } else { look().dot_opacity };
            let dot = gfx.rounded_rect(dot_width, px(DOT), px(DOT) / 2.0, color(alpha, dot_r, dot_g, dot_b))?;
            dot.SetOffset(v3(((px(CELL_WIDTH) - dot_width) / 2.0).round(), px(ICON_TOP) + icon + px(3.0)))?;
            cell.Children()?.InsertAtTop(&dot)?;
        }
        let name = gfx.text_within(&entry.name, gfx::UI_FONT, px(NAME_SIZE), 400, gfx::TEXT, Some(px(CELL_WIDTH) - px(8.0)))?;
        let label = gfx.label(&name)?;
        label.SetOffset(v3(((px(CELL_WIDTH) - name.width) / 2.0).round(), px(ICON_TOP) + icon + px(NAME_GAP)))?;
        cell.Children()?.InsertAtTop(&label)?;
        children.InsertAtTop(&cell)?;
        state.cells.push(Placed { entry: entry.clone(), visual: cell });
    }
    Ok((width as i32, height as i32))
}

/// Draws the panel and puts it above the bar, centred on `anchor_x`. Says whether it is up.
fn lay_out(state: &mut GroupState) -> bool {
    let scale = state.dpi as f32 / 96.0;
    let (width, height) = match build(state) {
        Ok((width, height)) if width > 0 => (width, height),
        Ok(_) => return false,
        Err(error) => {
            log::error(&format!("A group's panel could not be drawn: {error}"));
            return false;
        }
    };
    let px = move |units: f32| (units * scale).round() as i32;
    let mut screen = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: state.anchor_x, y: state.dock_top }, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut screen);
    }
    let left = (state.anchor_x - width / 2).min(screen.rcMonitor.right - width - px(8.0)).max(screen.rcMonitor.left + px(8.0));
    let top = (state.dock_top - height - px(8.0)).max(screen.rcMonitor.top + px(8.0));
    state.place = RECT { left, top, right: left + width, bottom: top + height };
    let popup = HWND(state.popup as _);
    unsafe {
        let _ = SetWindowPos(popup, Some(HWND_TOPMOST), left, top, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    crate::shadow::show(popup, state.place, px(CORNER) as f32, scale, state.dock_top);
    state.shown = true;
    true
}

/// Opens the panel for a group, its bottom edge just above `dock_top`; with `rename`, its
/// name ready to be typed over.
pub(super) fn show(folder: apps::Folder, anchor_x: i32, dock_top: i32, dpi: u32, icon: u32, rename: bool) {
    let popup = STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return None };
        if state.popup == 0 {
            return None;
        }
        state.hot = None;
        state.tracking = false;
        state.pressed = None;
        state.moving = None;
        state.menu = false;
        state.editing = rename.then(|| Editing { text: folder.name.clone(), selected: true });
        state.folder = Some(folder);
        state.anchor_x = anchor_x;
        state.dock_top = dock_top;
        state.dpi = dpi;
        state.icon = icon.max(16);
        lay_out(&mut state).then(|| HWND(state.popup as _))
    });
    if let Some(popup) = popup {
        log::info(&format!("Group panel opened{}.", if rename { " to rename the group" } else { "" }));
        // In front, so that keys reach it and a click elsewhere closes it.
        unsafe {
            let _ = SetForegroundWindow(popup);
        }
        crate::outside::watch_if_behind(popup);
        dump();
    }
}

/// The dock's apps changed: the open panel shows its group as it is now, or closes if the
/// group is gone.
pub(super) fn update(entries: &[Entry]) {
    let Some(id) = shown_id() else { return };
    let folder = entries.iter().find_map(|entry| entry.group.as_ref().filter(|folder| folder.id == id)).cloned();
    let Some(folder) = folder else {
        hide();
        return;
    };
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return };
        if state.moving.is_some() || state.pressed.is_some() || state.folder.as_ref() == Some(&folder) {
            return;
        }
        state.folder = Some(folder);
        state.hot = None;
        if !lay_out(&mut state) {
            release(&mut state);
        }
    });
}

pub(super) fn hide() {
    let was_shown = STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return false };
        let was_shown = state.shown;
        release(&mut state);
        was_shown
    });
    if was_shown {
        dump();
    }
}

fn release(state: &mut GroupState) {
    state.cells.clear();
    state.plate = None;
    state.hot = None;
    state.tracking = false;
    state.shown = false;
    state.menu = false;
    state.editing = None;
    state.pressed = None;
    state.moving = None;
    if let Some(root) = &state.root {
        let _ = root.Children().and_then(|children| children.RemoveAll());
    }
    if state.popup != 0 {
        let popup = HWND(state.popup as _);
        crate::outside::stop(popup);
        crate::shadow::hide(popup);
        unsafe {
            let _ = KillTimer(Some(popup), MENU_TIMER);
            let _ = ShowWindow(popup, SW_HIDE);
        }
    }
}

fn point_at(state: &mut GroupState, hot: Option<usize>) {
    state.hot = hot;
    let scale = state.dpi as f32 / 96.0;
    let place = hot.filter(|index| *index < state.cells.len()).map(|index| slot(state, index, scale));
    let Some(plate) = &state.plate else { return };
    match place {
        Some((left, top)) => {
            let _ = plate.SetOffset(v3(left, top));
            let _ = plate.SetOpacity(1.0);
        }
        None => {
            let _ = plate.SetOpacity(0.0);
        }
    }
}

/// The app under a point of the panel.
fn cell_at(state: &GroupState, point: POINT) -> Option<usize> {
    let scale = state.dpi as f32 / 96.0;
    let (width, height) = cell_size(state, scale);
    (0..state.cells.len()).find(|index| {
        let (left, top) = slot(state, *index, scale);
        (point.x as f32) >= left && (point.x as f32) < left + width && (point.y as f32) >= top && (point.y as f32) < top + height
    })
}

/// Where in the grid a dragged app would go, with the pointer here.
fn place_at(state: &GroupState, point: POINT) -> usize {
    let scale = state.dpi as f32 / 96.0;
    let px = |units: f32| (units * scale).round();
    let columns = state.columns.max(1) as i32;
    let column = (((point.x as f32 - px(EDGE)) / px(CELL_WIDTH)).floor() as i32).clamp(0, columns - 1);
    let row = (((point.y as f32 - state.grid_top) / cell_size(state, scale).1).floor() as i32).max(0);
    ((row * columns + column) as usize).min(state.cells.len().saturating_sub(1))
}

fn slide(state: &GroupState, index: usize) {
    let scale = state.dpi as f32 / 96.0;
    let (left, top) = slot(state, index, scale);
    let (Some(gfx), Some(cell)) = (&state.gfx, state.cells.get(index)) else { return };
    if let Ok(animation) = gfx.compositor.CreateVector3KeyFrameAnimation() {
        let _ = animation.InsertKeyFrame(1.0, v3(left, top));
        let _ = animation.SetDuration(Duration::from_millis(140).into());
        let _ = cell.visual.StartAnimation(&HSTRING::from("Offset"), &animation);
    }
}

fn pointer_of(lparam: LPARAM) -> POINT {
    POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 }
}

/// The name typed so far is taken (if it changed) and the field closes.
fn finish_rename(keep: bool) {
    let done = STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return None };
        let editing = state.editing.take()?;
        let id = state.folder.as_ref()?.id;
        if state.shown && !lay_out(&mut state) {
            release(&mut state);
        }
        (keep && !editing.text.trim().is_empty()).then_some((id, editing.text))
    });
    if let Some((id, name)) = done {
        groups::rename(id, &name);
    }
}

fn start_rename() {
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return };
        let Some(name) = state.folder.as_ref().map(|folder| folder.name.clone()) else { return };
        state.editing = Some(Editing { text: name, selected: true });
        if !lay_out(&mut state) {
            release(&mut state);
        }
    });
}

/// A key typed while the name is being edited.
fn typed(character: char) {
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return };
        let Some(editing) = &mut state.editing else { return };
        match character {
            '\u{8}' => {
                if editing.selected {
                    editing.text.clear();
                } else {
                    editing.text.pop();
                }
            }
            character if !character.is_control() => {
                if editing.selected {
                    editing.text.clear();
                }
                if editing.text.chars().count() < groups::NAME_LIMIT {
                    editing.text.push(character);
                }
            }
            _ => return,
        }
        editing.selected = false;
        if !lay_out(&mut state) {
            release(&mut state);
        }
    });
}

unsafe extern "system" fn window_proc(popup: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    crate::log::button("group panel", message, lparam);
    match message {
        // Not in front (see `crate::outside`): a click elsewhere closes it all the same.
        WM_TIMER if wparam.0 == crate::outside::TIMER => {
            if crate::outside::clicked_outside(popup) {
                hide();
            }
            LRESULT(0)
        }
        // Another window came to the front: a click elsewhere closes the panel (a name being
        // typed is kept); the panel's own menu for an app does not.
        WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => {
            if STATE.with(|state| state.try_borrow().is_ok_and(|state| state.menu)) {
                SetTimer(Some(popup), MENU_TIMER, MENU_CHECK_MS, None);
            } else {
                finish_rename(true);
                hide();
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == MENU_TIMER => {
            if crate::menu::is_shown() {
                return LRESULT(0);
            }
            let _ = KillTimer(Some(popup), MENU_TIMER);
            STATE.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut() {
                    state.menu = false;
                }
            });
            // The menu is gone: the panel stays if it is in front again (or a choice of the
            // menu put it there), and closes otherwise.
            if GetForegroundWindow() != popup {
                hide();
            }
            LRESULT(0)
        }
        WM_CHAR => {
            match char::from_u32(wparam.0 as u32) {
                Some('\r') => finish_rename(true),
                Some('\u{1b}') => {}
                Some(character) => typed(character),
                None => {}
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            let editing = STATE.with(|state| state.try_borrow().is_ok_and(|state| state.editing.is_some()));
            if editing {
                finish_rename(false);
            } else {
                hide();
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_RETURN.0 => LRESULT(0),
        WM_MOUSEMOVE => {
            let point = pointer_of(lparam);
            let held = wparam.0 & 0x0001 != 0;
            STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else { return };
                if !state.tracking {
                    let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: popup, dwHoverTime: 0 };
                    state.tracking = TrackMouseEvent(&mut track).is_ok();
                }
                let scale = state.dpi as f32 / 96.0;
                // Moving far enough with the button held on an app starts dragging it.
                if let (true, Some((index, from)), None) = (held, state.pressed, &state.moving) {
                    let slack = DRAG_SLACK * scale;
                    if ((point.x - from.x) as f32).abs() > slack || ((point.y - from.y) as f32).abs() > slack {
                        let (left, top) = slot(&state, index, scale);
                        state.moving = Some(Moving { index, grab: (from.x as f32 - left, from.y as f32 - top) });
                        if let (Some(root), Some(cell)) = (&state.root, state.cells.get(index)) {
                            if let Ok(children) = root.Children() {
                                let _ = children.Remove(&cell.visual);
                                let _ = children.InsertAtTop(&cell.visual);
                            }
                        }
                        point_at(&mut state, None);
                    }
                }
                if let Some(moving) = &state.moving {
                    let (index, grab) = (moving.index, moving.grab);
                    if let Some(cell) = state.cells.get(index) {
                        let _ = cell.visual.StopAnimation(&HSTRING::from("Offset"));
                        let _ = cell.visual.SetOffset(v3(point.x as f32 - grab.0, point.y as f32 - grab.1));
                    }
                    let to = place_at(&state, point);
                    if to != index {
                        let moved = state.cells.remove(index);
                        state.cells.insert(to, moved);
                        for other in index.min(to)..=index.max(to) {
                            if other != to {
                                slide(&state, other);
                            }
                        }
                        if let Some(moving) = &mut state.moving {
                            moving.index = to;
                        }
                    }
                    return;
                }
                let hot = cell_at(&state, point);
                if hot != state.hot {
                    point_at(&mut state, hot);
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE_ => {
            STATE.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut() {
                    state.tracking = false;
                    if state.moving.is_none() {
                        point_at(&mut state, None);
                    }
                }
            });
            LRESULT(0)
        }
        LEFT_DOWN => {
            let point = pointer_of(lparam);
            if std::env::var_os("HOTDOCK_DUMP").is_some() {
                log::info(&format!("Press on a group's panel at {}, {}.", point.x, point.y));
            }
            let (editing, on_title, cell) = STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else { return (false, false, None) };
                let on_title = PtInRect(&state.title, point).as_bool();
                let cell = cell_at(&state, point);
                state.pressed = cell.map(|index| (index, point));
                (state.editing.is_some(), on_title, cell)
            });
            // A click outside the name being typed takes it.
            if editing && !on_title {
                finish_rename(true);
            }
            if cell.is_some() {
                SetCapture(popup);
            }
            LRESULT(0)
        }
        LEFT_UP => {
            let point = pointer_of(lparam);
            let _ = ReleaseCapture();
            enum Then {
                Nothing,
                Rename,
                Open(Entry),
                Order(u32, Vec<String>),
            }
            let then = STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else { return Then::Nothing };
                let pressed = state.pressed.take();
                if let Some(moving) = state.moving.take() {
                    slide(&state, moving.index);
                    let keys = state.cells.iter().map(|cell| cell.entry.key()).collect();
                    return state.folder.as_ref().map_or(Then::Nothing, |folder| Then::Order(folder.id, keys));
                }
                if state.editing.is_none() && PtInRect(&state.title, point).as_bool() {
                    return Then::Rename;
                }
                match (pressed, cell_at(&state, point)) {
                    (Some((index, _)), Some(now)) if index == now => state.cells.get(now).map_or(Then::Nothing, |cell| Then::Open(cell.entry.clone())),
                    _ => Then::Nothing,
                }
            });
            match then {
                Then::Nothing => {}
                Then::Rename => start_rename(),
                Then::Open(entry) => {
                    hide();
                    click_app(&entry);
                    refresh_soon();
                }
                Then::Order(id, keys) => groups::reorder(id, keys),
            }
            LRESULT(0)
        }
        RIGHT_UP => {
            let point = pointer_of(lparam);
            let found = STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else { return None };
                let index = cell_at(&state, point)?;
                let scale = state.dpi as f32 / 96.0;
                let (left, top) = slot(&state, index, scale);
                let centre = state.place.left + (left + (CELL_WIDTH * scale) / 2.0) as i32;
                let top = state.place.top + top as i32;
                state.menu = true;
                Some((state.cells[index].entry.clone(), state.folder.as_ref()?.id, centre, top))
            });
            if let Some((entry, id, centre, top)) = found {
                finish_rename(true);
                member_menu(popup, entry, id, centre, top);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(popup, message, wparam, lparam),
    }
}
