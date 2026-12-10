//! The dock as it appears: the glass pill, a cell per app with its icon, the plate that
//! lights up under the pointer and the dot under an app that is running.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::core::{Interface, Result, HSTRING};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    AnimationIterationBehavior, CompositionColorBrush, CompositionRoundedRectangleGeometry,
    CompositionColorGradientStop, CompositionLinearGradientBrush, CompositionMappingMode, CompositionSpriteShape,
    CompositionSurfaceBrush, ContainerVisual, ShapeVisual, SpriteVisual,
};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
};

use crate::apps::Entry;
use crate::gfx::{color, v2, v3, Gfx, Text};
use crate::{icons, words};

/// The "Medium" size from the design, in pixels at 100% scale.
mod design {
    pub const BAR: f32 = 54.0;
    pub const CELL: f32 = 42.0;
    /// From the bar's edge to a cell, vertically and at both ends.
    pub const INSET: f32 = 6.0;
    /// Cells sit side by side, as in the earlier HotDock (measured: 52 pixels apart at 125%).
    pub const CELL_GAP: f32 = 0.0;
    pub const ICON: f32 = 27.0;
    /// A group's tile, measured on Lumabar's: the plate inside it (its room from the tile's
    /// edge, against the tile), and the room round and between the four icons on the plate
    /// (against the plate).
    pub const FOLDER_INSET: f32 = 0.11;
    pub const FOLDER_PAD: f32 = 0.11;
    pub const FOLDER_GAP: f32 = 0.1;
    pub const CORNER: f32 = 20.0;
    /// The bar's height in each size: Compact, Medium (the one everything here is measured
    /// on) and Large. Everything else grows or shrinks with it.
    pub const SIZES: [f32; 3] = [44.0, 54.0, 72.0];
    /// Air under the bar when it does not sit on the screen's edge.
    pub const FLOAT_GAP: f32 = 8.0;
    pub const DOT: f32 = 4.0;
    /// From the bottom of a cell to the bottom of the dot under it. Measured on the earlier
    /// HotDock: 6 pixels of air between an icon and its dot at 125%.
    pub const DOT_LIFT: f32 = 1.6;
    /// The search glyph is drawn smaller than an icon, as in the earlier HotDock.
    pub const SEARCH: f32 = 16.0;
    /// Widget tiles: close to the bar's top edge, as in the earlier HotDock (4 pixels at
    /// 125%); they end where the plate under an app does (see `Ui::tile_box`).
    pub const TILE_TOP: f32 = 3.0;
    pub const TILE_LEAD: f32 = 6.0;
    pub const TILE_END: f32 = 4.0;
    /// Room around the words on the date tile, measured on the ink of the earlier one.
    pub const TILE_PAD_LEFT: f32 = 11.2;
    pub const TILE_PAD_RIGHT: f32 = 10.4;
    pub const TILE_COLUMN_GAP: f32 = 14.0;
    /// The tile that opens the notification area, and the room between two tiles: 60 and 8
    /// pixels at 125%, as in the earlier HotDock.
    pub const TRAY_TILE: f32 = 48.0;
    /// The show-desktop tile: narrow, a thin upright line in it.
    pub const DESKTOP_TILE: f32 = 16.0;
    pub const DESKTOP_LINE: f32 = 1.6;
    pub const DESKTOP_LINE_HEIGHT: f32 = 16.0;
    /// The battery tile: square, water up to the charge. The waves rise and fall this much
    /// (front, back), and travel one tile's width in these many milliseconds.
    pub const BATTERY_WAVE: f32 = 1.3;
    pub const BATTERY_BACK_WAVE: f32 = 1.6;
    pub const BATTERY_WAVE_MS: u64 = 2600;
    pub const BATTERY_BACK_WAVE_MS: u64 = 3600;
    /// The bright line along the water's top.
    pub const BATTERY_SHINE: f32 = 1.6;
    /// The percentage and the lightning bolt beside it (while plugged in).
    pub const BATTERY_FONT: f32 = 12.0;
    pub const BATTERY_BOLT: f32 = 7.2;
    pub const BATTERY_BOLT_GAP: f32 = 2.0;
    /// Bubbles while it charges: how many, and how big (radius).
    pub const BATTERY_BUBBLES: usize = 7;
    pub const BATTERY_BUBBLE: f32 = 1.2;
    pub const TILE_GAP: f32 = 6.4;
    /// The arrow on it, measured on the earlier one: 16 by 10 pixels of ink at 125%, its
    /// strokes 2.5 pixels thick, a pixel below the middle.
    pub const CHEVRON_WIDTH: f32 = 10.8;
    pub const CHEVRON_HEIGHT: f32 = 6.0;
    pub const CHEVRON_STROKE: f32 = 2.0;
    pub const CHEVRON_DROP: f32 = 0.8;
    /// The network and sound tile, measured on the earlier one: two signs 16 units large,
    /// 18 pixels of room at each end and 13 between their ink at 125% (87 pixels in all).
    pub const STATUS_SIGN: f32 = 16.0;
    pub const STATUS_PAD: f32 = 14.0;
    pub const STATUS_GAP: f32 = 9.6;
    /// The symbol font sits its signs low in their line; lifted to the middle as on the
    /// earlier tile (a pixel above the middle).
    pub const STATUS_LIFT: f32 = 0.8;
    /// The media tile, measured on the earlier one (240 pixels wide at 125%, the cover 45
    /// square with 6 to 7 pixels round it, the play button a 32-pixel circle 12 pixels from
    /// the end).
    pub const MEDIA_TILE: f32 = 192.0;
    pub const MEDIA_INSET: f32 = 4.8;
    pub const MEDIA_COVER_CORNER: f32 = 10.4;
    /// Air between the cover and the progress line under it (3 pixels at 125%, as on the
    /// earlier tile).
    pub const MEDIA_COVER_GAP: f32 = 2.4;
    pub const MEDIA_TEXT_GAP: f32 = 8.0;
    pub const MEDIA_BUTTON: f32 = 25.6;
    pub const MEDIA_SKIP: f32 = 20.0;
    pub const MEDIA_END: f32 = 9.6;
    /// The progress line: 4 pixels at 125%.
    pub const MEDIA_BAR: f32 = 3.2;
    /// With more than one app playing, a small upward arrow beside the cover (8 by 4
    /// pixels at 125%, strokes 2 thick, 5 pixels from the cover and 6 from the words):
    /// a click on it chooses which app the tile shows.
    pub const MEDIA_SOURCES_WIDTH: f32 = 6.4;
    pub const MEDIA_SOURCES_HEIGHT: f32 = 3.2;
    pub const MEDIA_SOURCES_STROKE: f32 = 1.6;
    pub const MEDIA_SOURCES_GAP: f32 = 4.0;
    pub const MEDIA_SOURCES_TEXT_GAP: f32 = 4.8;
    /// The Claude usage tile, measured on the earlier one at 125%: 239 pixels wide, the
    /// icon 40 pixels square 11 from the left, the row names from 62, the bars 55 by 6
    /// from 127, the percentages ending 15 from the right, the rows 22 apart, the text
    /// 15 pixels (cap height 11). That is its width under the pointer; otherwise it is
    /// narrower and shows the session only (199 pixels at 125%).
    pub const CLAUDE_WIDE: f32 = 191.2;
    pub const CLAUDE_TILE: f32 = 159.2;
    /// The narrow tile's time left and notes: a little smaller than the row names.
    pub const CLAUDE_SMALL: f32 = 11.2;
    /// The narrow tile's bar, under the session's name (73 pixels at 125%: room is kept
    /// for "%100" after it).
    pub const CLAUDE_NARROW_BAR: f32 = 58.4;
    /// The system tile, measured on the earlier one at 125%: 156 pixels wide (216 under the
    /// pointer, with the bars), the GPU ring 41 pixels across with a 4-pixel stroke, 12
    /// from the left; "GPU" (cap height 6) 8 pixels above the middle and the temperature
    /// (cap height 10) 5 below; the row names from 66, 24 apart; the bars 53 by 6 from 104;
    /// the percentages ending 16 from the right.
    pub const SYSTEM_TILE: f32 = 124.8;
    pub const SYSTEM_WIDE: f32 = 172.8;
    pub const SYSTEM_RING: f32 = 32.8;
    pub const SYSTEM_RING_STROKE: f32 = 3.2;
    pub const SYSTEM_RING_LEFT: f32 = 9.6;
    pub const SYSTEM_GPU_FONT: f32 = 7.0;
    pub const SYSTEM_GPU_RISE: f32 = 6.4;
    pub const SYSTEM_TEMP_FONT: f32 = 11.0;
    pub const SYSTEM_TEMP_DROP: f32 = 4.0;
    pub const SYSTEM_TEXT: f32 = 52.8;
    pub const SYSTEM_ROWS: f32 = 19.2;
    pub const SYSTEM_BAR_LEFT: f32 = 83.2;
    pub const SYSTEM_BAR: f32 = 42.4;
    pub const SYSTEM_END: f32 = 12.0;
    /// The separators, as on the earlier dock: 2 by 36 pixels at 125%, fading out over a
    /// quarter at each end, 5 pixels after Search and 9 from the tiles beside them.
    pub const SEPARATOR_WIDTH: f32 = 1.6;
    pub const SEPARATOR_HEIGHT: f32 = 28.8;
    pub const SEPARATOR_LEAD: f32 = 4.0;
    pub const SEPARATOR_GAP: f32 = 7.2;
    /// How far either side of a separator's line the pointer still takes it (editing).
    pub const SEPARATOR_REACH: f32 = 6.0;
    /// The "−" in a widget's corner while the dock is being edited, and how far it stands
    /// out past the tile's left edge.
    pub const BADGE: f32 = 15.0;
    pub const BADGE_OUT: f32 = 3.0;
    pub const CLAUDE_ICON: f32 = 32.0;
    pub const CLAUDE_PAD: f32 = 8.8;
    pub const CLAUDE_TEXT: f32 = 49.6;
    pub const CLAUDE_BAR_LEFT: f32 = 101.6;
    pub const CLAUDE_BAR: f32 = 44.0;
    pub const CLAUDE_BAR_HEIGHT: f32 = 4.8;
    pub const CLAUDE_END: f32 = 12.0;
    pub const CLAUDE_ROWS: f32 = 17.6;
    pub const CLAUDE_FONT: f32 = 12.0;
    /// The GitHub tile, as in the earlier HotDock: a line of numbers (this week, the
    /// streak after a small flame; widened, today first as well) over a grid of the last
    /// days, three rows high, a day a square, as many columns as the line is wide.
    pub const GITHUB_PAD: f32 = 11.2;
    pub const GITHUB_FONT: f32 = 11.0;
    pub const GITHUB_CELL: f32 = 6.0;
    pub const GITHUB_CELL_GAP: f32 = 1.6;
    pub const GITHUB_LINE_GAP: f32 = 4.8;
    /// Between a number and its word, between the groups, and after the flame.
    pub const GITHUB_WORD_GAP: f32 = 3.2;
    pub const GITHUB_GROUP_GAP: f32 = 10.4;
    pub const GITHUB_FLAME_GAP: f32 = 2.0;
}

/// How much wider the bar is just now, as a compositor expression over its growth: the
/// sum of what each tile that widens adds.
const GROWN: &str = "(p.Media + p.Claude + p.System + p.GitHub)";

/// Stands for the wired network sign, which is drawn rather than taken from the font.
const WIRED: char = '\u{0}';

/// The dark of the empty cover slot on the media tile.
const COVER_SHADE: windows::UI::Color = windows::UI::Color { A: 0x1F, R: 0x00, G: 0x00, B: 0x00 };
/// The Claude usage bars: green, orange from 75%, red from 90% (as on the earlier tile).
const USAGE_GREEN: windows::UI::Color = windows::UI::Color { A: 0xFF, R: 0x30, G: 0xD1, B: 0x58 };
const USAGE_ORANGE: windows::UI::Color = windows::UI::Color { A: 0xFF, R: 0xFF, G: 0x9F, B: 0x0A };
const USAGE_RED: windows::UI::Color = windows::UI::Color { A: 0xFF, R: 0xFF, G: 0x45, B: 0x3A };
/// The system tile's bars, and its GPU ring while the card is cool.
const SYSTEM_BLUE: windows::UI::Color = windows::UI::Color { A: 0xFF, R: 0x0A, G: 0x84, B: 0xFF };
/// The separators: 31% white, as on the earlier dock.
const SEPARATOR_COLOUR: windows::UI::Color = windows::UI::Color { A: 0x50, R: 0xFF, G: 0xFF, B: 0xFF };
/// The plate drawn when Claude's own icon is not at hand.
const CLAUDE_ORANGE: windows::UI::Color = windows::UI::Color { A: 0xFF, R: 0xD9, G: 0x77, B: 0x57 };
/// Quiet text, such as the Claude tile's notes and "GPU": as on the earlier tiles.
/// Windows 11's sign for "no internet": a globe with a "no" sign (Segoe Fluent Icons).
const NO_INTERNET: char = '\u{F384}';
const SECONDARY_TEXT: windows::UI::Color = windows::UI::Color { A: 0xFF, R: 0xA6, G: 0xA6, B: 0xB0 };
/// GitHub's own greens for a day with contributions, least to most, and an empty day.
const GITHUB_GREENS: [windows::UI::Color; 4] = [
    windows::UI::Color { A: 0xFF, R: 0x0E, G: 0x44, B: 0x29 },
    windows::UI::Color { A: 0xFF, R: 0x00, G: 0x6D, B: 0x32 },
    windows::UI::Color { A: 0xFF, R: 0x26, G: 0xA6, B: 0x41 },
    windows::UI::Color { A: 0xFF, R: 0x39, G: 0xD3, B: 0x53 },
];
const GITHUB_EMPTY: windows::UI::Color = windows::UI::Color { A: 0x1F, R: 0xFF, G: 0xFF, B: 0xFF };
/// The day's name on the date tile.
const DAY_RED: windows::UI::Color = windows::UI::Color { A: 0xFF, R: 0xFF, G: 0x69, B: 0x61 };

/// How the dock looks, as set on the settings window's Dock page. The defaults are the
/// dock as it was before the page existed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// How dark the bar's glass is tinted. About half by default, which is what the
    /// earlier HotDock measured at (its own setting said 35%, on a scale of its own).
    pub glass: u8,
    /// How much darker than the bar the widget tiles are.
    pub tiles: u8,
    /// The bar's corner, in design units; the tiles and plates follow it.
    pub corner: f32,
    /// The dot under a running app, and under the app in front (wider there). Orange by
    /// default, as in the earlier HotDock.
    pub dot: (u8, u8, u8),
    /// How strong the dot under a running app is; the app in front's dot is always the full
    /// colour.
    pub dot_opacity: u8,
    /// The colour the glass is tinted with (a theme can make it warmer or darker).
    pub tint: (u8, u8, u8),
    /// Clear glass: the desktop behind shows sharp, not blurred.
    pub clear: bool,
    /// How strong the fine grain over the glass is (alpha); 0 for none.
    pub grain: u8,
    /// The media tile's progress line: alpha, red, green, blue.
    pub media_line: (u8, u8, u8, u8),
    /// The media tile leaves the bar while nothing plays.
    pub media_idle_hide: bool,
    /// Animations: 0 as designed, 1 short (Windows asks for less motion), 2 none.
    pub motion: u8,
    /// Compact (0), Medium (1) or Large (2).
    pub size: usize,
    /// On the screen's edge (only the top corners round), or floating a little above it.
    pub attached: bool,
    /// The room between two tiles side by side (design units). Not beside separators.
    pub tile_gap: f32,
    /// The battery's water: blue (0) or green (1).
    pub battery_colour: u8,
    /// The water turns yellow at 20% and red at 10% (on battery).
    pub battery_low: bool,
    /// The water turns yellow while Windows' energy saver is on.
    pub battery_saver: bool,
}

impl Look {
    /// How much bigger than Medium everything is.
    fn factor(&self) -> f32 {
        design::SIZES[self.size.min(2)] / design::BAR
    }
}

/// The colours the dock takes on while an app fills the screen (App colours): the bar's
/// empty places, and the strip behind the dock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paint {
    pub bar: (u8, u8, u8),
    pub back: (u8, u8, u8),
}

/// The strip behind the dock: two halves meeting in the middle, each a gradient from
/// clear (towards its outer side) to the app's colour, so that the strip spreads from the
/// middle and draws back with soft edges.
struct Strip {
    root: ContainerVisual,
    halves: [(SpriteVisual, CompositionLinearGradientBrush, CompositionColorGradientStop, CompositionColorGradientStop); 2],
}

/// How wide the soft edge of the strip is, against half the window.
const STRIP_FADE: f32 = 0.45;

/// How long the strip behind the dock takes to spread from the middle, or to draw back.
const PAINT_SPREAD: Duration = Duration::from_millis(220);
/// How long the colours take to change from one app's to another's.
const PAINT_CHANGE: Duration = Duration::from_millis(160);

/// How tall the dock's window is at this scale and look: the bar, and the air under it
/// when it floats.
pub fn window_height(dpi: u32, look: Look) -> i32 {
    let gap = if look.attached { 0.0 } else { (design::FLOAT_GAP * dpi as f32 / 96.0).round() };
    (Metrics::at(dpi, look).bar + gap) as i32
}

impl Default for Look {
    fn default() -> Look {
        Look { glass: 0x80, tiles: 0x1F, corner: design::CORNER, dot: (0xFF, 0x9F, 0x0A), dot_opacity: 0xFF, tint: (0x1C, 0x1C, 0x20), clear: false, grain: 0, media_line: (0xCC, 0xFF, 0xFF, 0xFF), media_idle_hide: false, motion: 0, size: 1, attached: true, tile_gap: design::TILE_GAP, battery_colour: 0, battery_low: true, battery_saver: true }
    }
}

/// Where a line of the dock's typeface goes so that its capitals' middle is at `middle`:
/// Inter's capitals stand 0.73 of the size above the line, which is 0.97 below the top of
/// its box, so their middle is 0.605 of the size down.
fn cap_top(middle: f32, size: f32) -> f32 {
    (middle - 0.605 * size).round()
}

/// Icons are drawn at a size they are made in, so that they stay sharp: the one nearest to
/// what the design asks for.
fn icon_pixels(wanted: f32) -> f32 {
    [16.0, 20.0, 24.0, 32.0, 40.0, 48.0, 64.0, 96.0, 128.0, 256.0]
        .into_iter()
        .min_by(|a: &f32, b: &f32| (a - wanted).abs().total_cmp(&(b - wanted).abs()))
        .unwrap_or(wanted)
}

#[derive(Clone, Copy)]
struct Metrics {
    /// Pixels per design unit.
    scale: f32,
    bar: f32,
    cell: f32,
    inset: f32,
    gap: f32,
    icon: f32,
    corner: f32,
    dot: f32,
}

impl Metrics {
    /// The sizes at this scale for this look. The corner grows with the size too, as in the
    /// design (16, 20 and 26 for the three sizes at the default); a floating bar's corner is
    /// at most half its height.
    fn at(dpi: u32, look: Look) -> Metrics {
        let scale = dpi as f32 / 96.0 * look.factor();
        let px = |dip: f32| (dip * scale).round();
        let bar = px(design::BAR);
        let corner = if look.attached { px(look.corner) } else { px(look.corner).min((bar / 2.0).floor()) };
        Metrics {
            scale,
            bar,
            cell: px(design::CELL),
            inset: px(design::INSET),
            gap: px(design::CELL_GAP),
            icon: icon_pixels(design::ICON * scale),
            corner,
            dot: px(design::DOT),
        }
    }
}

/// What the Widgets page puts on the dock, left to right, and where the apps go among
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Widget {
    Media,
    Claude,
    System,
    Tray,
    Status,
    Clock,
    GitHub,
    Apps,
    /// A thin line between two items; the number tells one from another.
    Separator(u16),
    /// A narrow tile that shows the desktop (Win+D); not on the dock unless added.
    Desktop,
    /// The battery: a square tile filled with water up to the charge.
    Battery,
}

impl Widget {
    /// The dock as it was before the page existed.
    pub const DEFAULT: [Widget; 9] = [
        Widget::Separator(1),
        Widget::Media,
        Widget::Claude,
        Widget::Apps,
        Widget::System,
        Widget::Separator(2),
        Widget::Tray,
        Widget::Status,
        Widget::Clock,
    ];

    /// The name the page uses.
    pub fn from_id(id: &str) -> Option<Widget> {
        Some(match id {
            "media" => Widget::Media,
            "claude" => Widget::Claude,
            "system" => Widget::System,
            "tray" => Widget::Tray,
            "status" => Widget::Status,
            "clock" => Widget::Clock,
            "github" => Widget::GitHub,
            "apps" => Widget::Apps,
            "desktop" => Widget::Desktop,
            "battery" => Widget::Battery,
            _ => Widget::Separator(id.strip_prefix("sep:")?.parse().ok()?),
        })
    }

    /// The name the page uses (see `from_id`).
    pub fn id(&self) -> String {
        match self {
            Widget::Media => "media".into(),
            Widget::Claude => "claude".into(),
            Widget::System => "system".into(),
            Widget::Tray => "tray".into(),
            Widget::Status => "status".into(),
            Widget::Clock => "clock".into(),
            Widget::GitHub => "github".into(),
            Widget::Apps => "apps".into(),
            Widget::Desktop => "desktop".into(),
            Widget::Battery => "battery".into(),
            Widget::Separator(number) => format!("sep:{number}"),
        }
    }

    /// The page's list as the dock lays it out: names it does not know are left out, each
    /// widget once, and the apps where they would be if the list does not say (before the
    /// first widget that lives right of them by default).
    pub fn order(ids: &[String]) -> Vec<Widget> {
        let mut order: Vec<Widget> = Vec::new();
        for widget in ids.iter().filter_map(|id| Widget::from_id(id)) {
            if !order.contains(&widget) {
                order.push(widget);
            }
        }
        if !order.contains(&Widget::Apps) {
            let at = order.iter().position(|widget| matches!(widget, Widget::System | Widget::Tray | Widget::Status | Widget::Clock)).unwrap_or(order.len());
            order.insert(at, Widget::Apps);
        }
        order
    }
}

/// The tiles that widen under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grow {
    Media,
    Claude,
    System,
    GitHub,
}

/// What a cell of the dock is, and so what a click on it does.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Opens the Windows Start menu.
    Start,
    /// Opens Windows Search.
    Search,
    App(Entry),
    /// The date and time; opens Windows' calendar.
    Clock,
    /// The arrow that opens the notification area's icons.
    Tray,
    /// The network and the sound; opens Windows' quick settings, the wheel sets the volume.
    Status,
    /// What is playing, with its buttons.
    Media,
    /// How much of Claude's usage limits is used; a click asks again.
    Claude,
    /// The graphics card's temperature, how busy the processor is and how much memory is
    /// in use; opens Task Manager.
    System,
    /// The GitHub contribution calendar; a click asks again (or, without a key, opens the
    /// settings where it goes).
    GitHub,
    /// Shows the desktop, or brings the windows back (Win+D).
    Desktop,
    /// The battery; opens Windows' power and battery settings.
    Battery,
}

/// The parts of the media tile a click can land on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaPart {
    /// The cover and the words: the app that plays.
    Source,
    /// The arrow beside the cover: which app the tile shows.
    Sources,
    Previous,
    PlayPause,
    Next,
}

/// What a cell says about its app at a glance.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    /// Nothing: not running, or not an app.
    None,
    /// Running: a small dot under the icon.
    Running,
    /// Its window is the one in front: a wider, stronger dot.
    Active,
    /// One of its windows asks for attention (it flashes on the Windows taskbar): the
    /// same in orange, slowly pulsing.
    Attention,
}

struct Cell {
    target: Target,
    /// Left edge, in window pixels, and width.
    left: f32,
    width: f32,
    visual: ContainerVisual,
    plate: ShapeVisual,
    mark: Mark,
    /// The dot under a running app, and the pulsing plate while it asks for attention.
    dot: Option<Dot>,
    attention: Option<ShapeVisual>,
}

/// The dot under an app. It stays the same visual while the app runs, so that it can
/// widen and narrow smoothly when the app comes to the front or leaves it.
struct Dot {
    visual: ShapeVisual,
    geometry: CompositionRoundedRectangleGeometry,
    brush: CompositionColorBrush,
}

/// How long the media tile takes to widen or narrow.
const MEDIA_MOTION: Duration = Duration::from_millis(200);
/// How long the notification area's arrow takes to turn.
const TRAY_TURN: Duration = Duration::from_millis(220);

/// How long the bar takes to slide out of sight or back.
pub const SINK_MOTION: Duration = Duration::from_millis(220);

/// How long the dot takes to widen, narrow or change colour.
const DOT_MOTION: Duration = Duration::from_millis(240);

/// A pinned app being dragged to another place among the pins.
struct Drag {
    /// Where the dragged cell currently belongs.
    index: usize,
    /// From the cell's left edge to the pointer, so the cell stays under it as grabbed.
    grab: f32,
    /// The first and last cell it may take (the pins).
    first: usize,
    last: usize,
    /// The app or group it rests on, and since when. Held there long enough, it is armed:
    /// let go, the two become a group (or it joins the group).
    over: Option<(usize, Instant)>,
    armed: bool,
    /// Where the dragged cell is in the apps' layer just now.
    left: f32,
}

/// A widget (or a separator) on the bar, where the last build put it: for the pointer
/// while the dock is being edited, and for the motion when things change places.
struct Placed {
    widget: Widget,
    /// The tile, or the holder of a separator's line.
    visual: ContainerVisual,
    /// Its left edge across the window, and its width (window pixels).
    left: f32,
    width: f32,
    /// The "−" while the dock is being edited: left and top edge in the window, and its
    /// size. A tile has it in its corner; a separator in the middle of its line, in the gap
    /// between its neighbours, clear of their own.
    badge: Option<(f32, f32, f32)>,
}

/// A widget being dragged along the bar.
struct WidgetDrag {
    widget: Widget,
    /// From the tile's left edge to the pointer, so it stays under it as grabbed.
    grab: f32,
    width: f32,
    /// Where the pointer is (window pixels from the left).
    pointer: f32,
    /// Holds the tile above the bar while it moves.
    float: ContainerVisual,
    /// The order before the drag, to tell whether it changed.
    order_before: Vec<Widget>,
}

/// What the pointer is on while the dock is being edited.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditHit {
    /// A widget's "−": a click takes it off the dock.
    Remove(Widget),
    /// A widget (or a separator): it can be dragged.
    Widget(Widget),
}

/// How a drag on the dock ended.
pub enum DragEnd {
    /// The apps in their new order: the pins' former positions, and every app's key.
    Order(Vec<usize>, Vec<String>),
    /// An app was let go on another app, or on a group.
    Group { app: Entry, onto: Entry },
}

/// As on iOS: an app dragged with its middle near the middle of another (within this much of
/// the other's width either side) rests on it, and the two do not change places; held there,
/// letting go makes a group. Past that, they change places at once.
const REST_ZONE: f32 = 0.3;
/// How long it rests there before letting go makes a group.
const GROUP_HOLD: Duration = Duration::from_millis(400);
/// How much larger a dragged widget is while it is held.
const LIFT: f32 = 1.05;
/// The "−" badges' red.
const BADGE_RED: (u8, u8, u8) = (0xC3, 0x38, 0x01);

/// The small label with an app's name that appears above it. It lives in a window of its
/// own, because it sits outside the dock's.
struct Tip {
    window: HWND,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
}

pub struct Ui {
    window: HWND,
    dpi: u32,
    look: Look,
    /// The app colours shown just now, the brush of the bar's tint, and the strip behind
    /// the dock with its brush.
    paint: Option<Paint>,
    tint: Option<CompositionColorBrush>,
    back: Option<Strip>,
    /// The widgets in their order, and those of the tiles that widen that sit left of the
    /// apps (the apps move with them).
    widgets: Vec<Widget>,
    apps_growers: Vec<Widget>,
    tip: Option<Tip>,
    tip_shown: bool,
    pill: Option<ContainerVisual>,
    pill_left: f32,
    /// The bar's width before any tile widens.
    pill_width: f32,
    drag: Option<Drag>,
    gfx: Gfx,
    metrics: Metrics,
    window_width: f32,
    cells: Vec<Cell>,
    hovered: Option<usize>,
    icons: HashMap<String, CompositionSurfaceBrush>,
    /// The window in front and the windows asking for attention, as last told.
    front: Option<isize>,
    wanting: Vec<isize>,
    /// The date and time tile's words, what writes them and how wide it is.
    clock: Option<ClockParts>,
    /// The network and the sound as last told, and the visual their signs are drawn into.
    status: (crate::status::Network, Option<crate::status::Sound>),
    status_signs: Option<ContainerVisual>,
    /// What is playing as last told, the visuals of the media tile, and where its buttons
    /// are (from the tile's left edge).
    media: Option<crate::media::Now>,
    /// The media tile is off the bar: nothing plays, and the user wants it gone then.
    media_away: bool,
    media_parts: Option<ContainerVisual>,
    media_buttons: Vec<(MediaPart, f32, f32)>,
    /// Where the arrow for choosing the app is (from the tile's left edge), when shown;
    /// the arrow and the plate under it; whether the list is up (the arrow then points
    /// down) and whether the pointer is on the arrow.
    media_sources: Option<(f32, f32)>,
    media_arrow: Option<(ShapeVisual, ShapeVisual)>,
    sources_open: bool,
    sources_hot: bool,
    /// The room the media tile takes between Search and the apps.
    lead: f32,
    /// The media tile widens under the pointer to show previous and next: whether it is
    /// wide now, by how much (window pixels), and what the bar's growing visuals follow.
    media_expanded: bool,
    /// How much wider the media tile and the Claude tile are just now, and the bar with
    /// them (their sum).
    media_extra: f32,
    claude_expanded: bool,
    claude_extra: f32,
    system_expanded: bool,
    system_extra: f32,
    extra: f32,
    growth: Option<windows::UI::Composition::CompositionPropertySet>,
    /// Where the apps and the tiles after them hang; it moves when the media tile widens.
    right: Option<ContainerVisual>,
    /// The notification area's arrow, and whether its panel is open (the arrow then
    /// points down).
    tray_arrow: Option<ShapeVisual>,
    tray_open: bool,
    /// The Claude usage as last told (`None`: the tile is off), the visual it is drawn
    /// into, and the file of Claude's icon if the dock has the app.
    claude: Option<crate::claude::State>,
    claude_parts: Option<ContainerVisual>,
    claude_icon: Option<String>,
    /// The machine's readings as last told, and the visual the system tile draws them into.
    system: Option<crate::system::Reading>,
    system_parts: Option<ContainerVisual>,
    battery: crate::battery::Power,
    battery_parts: Option<ContainerVisual>,
    /// The GitHub calendar as last told (`None`: the tile is not on the dock), the visual it
    /// is drawn into, and whether (and by how much) it is wide just now.
    github: Option<crate::github::State>,
    github_parts: Option<ContainerVisual>,
    github_expanded: bool,
    github_extra: f32,
    /// The tile's width narrow and widened, from its line of numbers.
    github_size: (f32, f32),
    /// The dock is being edited (the Gallery or the Widgets page is open): every widget
    /// has a "−", and none widens. The badges come in with a little motion the first time.
    editing: bool,
    badges_fresh: bool,
    /// The widgets where the last build put them, and the one being dragged.
    placed: Vec<Placed>,
    widget_drag: Option<WidgetDrag>,
}

struct ClockParts {
    face: crate::clock::Face,
    width: f32,
    day: windows::UI::Composition::SpriteVisual,
    date: windows::UI::Composition::SpriteVisual,
    time: windows::UI::Composition::SpriteVisual,
}

impl Ui {
    pub fn new(window: HWND, tip_window: Option<HWND>, dpi: u32, window_width: i32) -> Result<Ui> {
        Ui::drawn_by(Gfx::new(window)?, window, tip_window, dpi, window_width)
    }

    /// A bar in another window (another screen's dock), drawn by the main bar's compositor.
    pub fn beside(main: &Gfx, window: HWND, tip_window: Option<HWND>, dpi: u32, window_width: i32) -> Result<Ui> {
        Ui::drawn_by(main.for_window(window)?, window, tip_window, dpi, window_width)
    }

    fn drawn_by(gfx: Gfx, window: HWND, tip_window: Option<HWND>, dpi: u32, window_width: i32) -> Result<Ui> {
        let tip = tip_window.and_then(|tip_window| {
            let (target, root) = gfx.attach(tip_window).ok()?;
            Some(Tip { window: tip_window, _target: target, root })
        });
        Ok(Ui {
            window,
            dpi,
            look: Look::default(),
            paint: None,
            tint: None,
            back: None,
            widgets: Widget::DEFAULT.to_vec(),
            apps_growers: vec![Widget::Media, Widget::Claude],
            tip,
            tip_shown: false,
            pill: None,
            pill_left: 0.0,
            pill_width: 0.0,
            drag: None,
            gfx,
            metrics: Metrics::at(dpi, Look::default()),
            window_width: window_width as f32,
            cells: Vec::new(),
            hovered: None,
            icons: HashMap::new(),
            front: None,
            wanting: Vec::new(),
            clock: None,
            status: (crate::status::Network::None, None),
            status_signs: None,
            media: None,
            media_away: false,
            media_parts: None,
            media_buttons: Vec::new(),
            media_sources: None,
            media_arrow: None,
            sources_open: false,
            sources_hot: false,
            lead: 0.0,
            media_expanded: false,
            media_extra: 0.0,
            claude_expanded: false,
            claude_extra: 0.0,
            system_expanded: false,
            system_extra: 0.0,
            extra: 0.0,
            growth: None,
            right: None,
            tray_arrow: None,
            tray_open: false,
            claude: None,
            claude_parts: None,
            claude_icon: None,
            system: None,
            system_parts: None,
            battery: crate::battery::Power::default(),
            battery_parts: None,
            github: None,
            github_parts: None,
            github_expanded: false,
            github_extra: 0.0,
            github_size: (0.0, 0.0),
            editing: false,
            badges_fresh: false,
            placed: Vec::new(),
            widget_drag: None,
        })
    }

    /// The window moved to a screen of another size or scale.
    pub fn resize(&mut self, dpi: u32, window_width: i32) -> Result<()> {
        self.dpi = dpi;
        self.metrics = Metrics::at(dpi, self.look);
        self.window_width = window_width as f32;
        self.icons.clear();
        let entries = self.entries();
        self.build(entries)
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.cells
            .iter()
            .filter_map(|cell| match &cell.target {
                Target::App(entry) => Some(entry.clone()),
                _ => None,
            })
            .collect()
    }

    /// Changes how the dock looks. The bar is drawn again if it is up and the look changed.
    pub fn set_look(&mut self, look: Look) -> Result<bool> {
        if look == self.look {
            return Ok(false);
        }
        self.look = look;
        if !look.media_idle_hide {
            self.media_away = false;
        }
        let icon = self.metrics.icon;
        self.metrics = Metrics::at(self.dpi, look);
        if self.metrics.icon != icon {
            self.icons.clear();
        }
        if self.cells.is_empty() {
            return Ok(false);
        }
        let entries = self.entries();
        self.build(entries)?;
        Ok(true)
    }

    pub fn look(&self) -> Look {
        self.look
    }

    /// Draws the bar anew (its words or the clock's format changed).
    pub fn redraw(&mut self) -> Result<()> {
        if self.cells.is_empty() {
            return Ok(());
        }
        let entries = self.entries();
        self.build(entries)
    }

    /// How long a movement takes with the user's motion setting: as designed, a third of
    /// that, or at once.
    fn timing(&self, designed: Duration) -> windows::Foundation::TimeSpan {
        match self.look.motion {
            2 => Duration::from_millis(1),
            1 => designed / 3,
            _ => designed,
        }
        .into()
    }

    /// Puts the widgets in this order (the page's list, see `Widget::order`). The bar is
    /// drawn again if it is up and the order changed.
    pub fn set_widgets(&mut self, widgets: Vec<Widget>) -> Result<bool> {
        if widgets == self.widgets {
            return Ok(false);
        }
        self.widgets = widgets;
        if self.cells.is_empty() {
            return Ok(false);
        }
        // What stays on the bar glides to its new place.
        self.rebuild_flowing(None)?;
        Ok(true)
    }

    /// Where the apps' layer is across the window just now: it moves with the tiles that
    /// widen left of it.
    fn apps_origin(&self) -> f32 {
        self.pill_left
            + self
                .apps_growers
                .iter()
                .map(|widget| match widget {
                    Widget::Media => self.media_extra,
                    Widget::Claude => self.claude_extra,
                    Widget::System => self.system_extra,
                    Widget::GitHub => self.github_extra,
                    _ => 0.0,
                })
                .sum::<f32>()
    }

    /// Where the bar is across the window just now (left and right edge, in pixels), tiles
    /// that are wide included. The bar stays centred as they widen.
    pub fn pill_span(&self) -> (f32, f32) {
        let width = self.pill_width + self.extra;
        let left = ((self.window_width - width) / 2.0).round();
        (left, left + width)
    }

    /// Takes on an app's colours (or gives them back, `None`): the bar's empty places
    /// change colour, and the strip behind the dock spreads from the middle to the edges.
    /// Between two apps the colours change over.
    pub fn set_paint(&mut self, paint: Option<Paint>) -> Result<bool> {
        if paint == self.paint {
            return Ok(false);
        }
        let before = self.paint;
        self.paint = paint;
        let (change_time, spread_time) = (self.timing(PAINT_CHANGE), self.timing(PAINT_SPREAD));
        let compositor = self.gfx.compositor.clone();
        let colour = |rgb: (u8, u8, u8)| color(0xFF, rgb.0, rgb.1, rgb.2);
        let change = |brush: &CompositionColorBrush, to: windows::UI::Color| -> Result<()> {
            let animation = compositor.CreateColorKeyFrameAnimation()?;
            animation.InsertKeyFrame(1.0, to)?;
            animation.SetDuration(change_time)?;
            brush.StartAnimation(&HSTRING::from("Color"), &animation)
        };
        if let Some(tint) = &self.tint {
            let (r, g, b) = self.look.tint;
            change(tint, paint.map_or(color(self.look.glass, r, g, b), |paint| colour(paint.bar)))?;
        }
        if self.back.is_none() {
            let strip = self.make_strip()?;
            self.gfx.root.Children()?.InsertAtBottom(&strip.root)?;
            self.back = Some(strip);
            self.place_strip(false)?;
        }
        let Some(strip) = &self.back else { return Ok(true) };
        let points = |out: bool| self.strip_points(out);
        let spread = |out: bool, ease: windows::UI::Composition::CompositionEasingFunction| -> Result<()> {
            for (index, (_, brush, _, _)) in strip.halves.iter().enumerate() {
                let (start, end) = points(out)[index];
                for (property, to) in [("StartPoint", start), ("EndPoint", end)] {
                    let animation = compositor.CreateVector2KeyFrameAnimation()?;
                    animation.InsertKeyFrameWithEasingFunction(1.0, to, &ease)?;
                    animation.SetDuration(spread_time)?;
                    brush.StartAnimation(&HSTRING::from(property), &animation)?;
                }
            }
            Ok(())
        };
        let recolour = |rgb: (u8, u8, u8), animate: bool| -> Result<()> {
            for (_, _, clear, full) in &strip.halves {
                for (stop, alpha) in [(clear, 0x00), (full, 0xFF)] {
                    let to = color(alpha, rgb.0, rgb.1, rgb.2);
                    if animate {
                        let animation = compositor.CreateColorKeyFrameAnimation()?;
                        animation.InsertKeyFrame(1.0, to)?;
                        animation.SetDuration(change_time)?;
                        stop.StartAnimation(&HSTRING::from("Color"), &animation)?;
                    } else {
                        stop.SetColor(to)?;
                    }
                }
            }
            Ok(())
        };
        match (before, paint) {
            (None, Some(paint)) => {
                recolour(paint.back, false)?;
                spread(true, compositor.CreateCubicBezierEasingFunction(v2(0.2, 0.8), v2(0.2, 1.0))?.cast()?)?;
            }
            (Some(_), Some(paint)) => recolour(paint.back, true)?,
            (Some(_), None) => spread(false, compositor.CreateCubicBezierEasingFunction(v2(0.4, 0.0), v2(1.0, 1.0))?.cast()?)?,
            (None, None) => {}
        }
        Ok(true)
    }

    fn make_strip(&self) -> Result<Strip> {
        let compositor = &self.gfx.compositor;
        let root = compositor.CreateContainerVisual()?;
        let half = || -> Result<(SpriteVisual, CompositionLinearGradientBrush, CompositionColorGradientStop, CompositionColorGradientStop)> {
            let brush = compositor.CreateLinearGradientBrush()?;
            brush.SetMappingMode(CompositionMappingMode::Absolute)?;
            let clear = compositor.CreateColorGradientStopWithOffsetAndColor(0.0, color(0, 0x1C, 0x1C, 0x20))?;
            let full = compositor.CreateColorGradientStopWithOffsetAndColor(1.0, color(0xFF, 0x1C, 0x1C, 0x20))?;
            brush.ColorStops()?.Append(&clear)?;
            brush.ColorStops()?.Append(&full)?;
            let visual = compositor.CreateSpriteVisual()?;
            visual.SetBrush(&brush)?;
            root.Children()?.InsertAtTop(&visual)?;
            Ok((visual, brush, clear, full))
        };
        let halves = [half()?, half()?];
        Ok(Strip { root, halves })
    }

    /// Where each half's gradient runs (from clear to full colour), spread out or drawn
    /// back. Spread, the clear end lies beyond the half's outer side; drawn back, the full
    /// end lies beyond the middle.
    fn strip_points(&self, out: bool) -> [(windows_numerics::Vector2, windows_numerics::Vector2); 2] {
        let half = (self.window_width / 2.0).ceil();
        let fade = (half * STRIP_FADE).round().max(1.0);
        if out {
            [(v2(-fade, 0.0), v2(0.0, 0.0)), (v2(half + fade, 0.0), v2(half, 0.0))]
        } else {
            [(v2(half, 0.0), v2(half + fade, 0.0)), (v2(0.0, 0.0), v2(-fade, 0.0))]
        }
    }

    /// Sizes the strip to the window and sets it spread or drawn back, without moving.
    fn place_strip(&self, out: bool) -> Result<()> {
        let Some(strip) = &self.back else { return Ok(()) };
        let height = window_height(self.dpi, self.look) as f32;
        let half = (self.window_width / 2.0).ceil();
        let points = self.strip_points(out);
        for (index, (visual, brush, _, _)) in strip.halves.iter().enumerate() {
            visual.SetSize(v2(half, height))?;
            visual.SetOffset(v3(if index == 0 { 0.0 } else { self.window_width - half }, 0.0))?;
            for property in ["StartPoint", "EndPoint"] {
                brush.StopAnimation(&HSTRING::from(property))?;
            }
            brush.SetStartPoint(points[index].0)?;
            brush.SetEndPoint(points[index].1)?;
        }
        Ok(())
    }

    pub fn paint(&self) -> Option<Paint> {
        self.paint
    }

    /// Slides everything below the window's bottom edge (`down`), out of sight, or back up
    /// to its place.
    pub fn sink(&self, down: bool) -> Result<()> {
        let compositor = &self.gfx.compositor;
        let to = if down { window_height(self.dpi, self.look) as f32 + 4.0 } else { 0.0 };
        // Leaving speeds up as it goes; coming back slows down as it arrives.
        let ease = if down {
            compositor.CreateCubicBezierEasingFunction(v2(0.4, 0.0), v2(1.0, 1.0))?
        } else {
            compositor.CreateCubicBezierEasingFunction(v2(0.2, 0.8), v2(0.2, 1.0))?
        };
        let animation = compositor.CreateScalarKeyFrameAnimation()?;
        animation.InsertKeyFrameWithEasingFunction(1.0, to, &ease)?;
        animation.SetDuration(self.timing(SINK_MOTION))?;
        self.gfx.root.StartAnimation(&HSTRING::from("Offset.Y"), &animation)
    }

    /// The round corner of a widget tile: concentric with the bar's, but never more than
    /// half the tile's height.
    fn tile_radius(&self) -> f32 {
        let (top, height) = self.tile_box();
        (self.metrics.corner - top).max(4.0).min(height / 2.0)
    }

    /// Shows these apps. Does nothing if they are what is shown already.
    pub fn show(&mut self, entries: Vec<Entry>) -> Result<bool> {
        if !self.cells.is_empty() && self.entries() == entries {
            return Ok(false);
        }
        self.build(entries)?;
        Ok(true)
    }

    /// The user's own picture for the Start button, if they put one in the data folder.
    fn start_picture(&mut self, size: f32) -> Option<CompositionSurfaceBrush> {
        let path = crate::paths::data_dir().join("start.png");
        if !path.exists() {
            return None;
        }
        let pixels = icons::load_picture(&path.to_string_lossy(), size as u32)?;
        self.gfx.bitmap_brush(&pixels, size as u32, size as u32).ok()
    }

    fn icon_brush(&mut self, path: &str) -> Option<CompositionSurfaceBrush> {
        if let Some(brush) = self.icons.get(path) {
            return Some(brush.clone());
        }
        let size = self.metrics.icon as u32;
        let pixels = icons::load(path, size)?;
        let brush = self.gfx.bitmap_brush(&pixels, size, size).ok()?;
        self.icons.insert(path.to_owned(), brush.clone());
        Some(brush)
    }

    /// An app's icon at `size` pixels (the small ones in a group's button).
    fn icon_brush_at(&mut self, path: &str, size: u32) -> Option<CompositionSurfaceBrush> {
        let key = format!("{path}\u{1}{size}");
        if let Some(brush) = self.icons.get(&key) {
            return Some(brush.clone());
        }
        let pixels = icons::load(path, size)?;
        let brush = self.gfx.bitmap_brush(&pixels, size, size).ok()?;
        self.icons.insert(key, brush.clone());
        Some(brush)
    }

    /// The room between two tiles side by side, in pixels.
    fn tile_gap(&self) -> f32 {
        (self.look.tile_gap * self.metrics.scale).round()
    }

    /// The room on either side of a group's tile in its place: half the room between two
    /// tiles, so that two groups side by side are as far apart as two widgets.
    fn folder_side(&self) -> f32 {
        (self.tile_gap() / 2.0).round()
    }

    /// How wide an app's place on the bar is: a cell, or for a group its square tile (as tall
    /// as the widgets) with room on either side.
    fn place_width(&self, target: &Target) -> f32 {
        match target {
            Target::App(entry) if entry.group.is_some() => self.tile_box().1 + 2.0 * self.folder_side(),
            _ => self.metrics.cell,
        }
    }

    /// A group's button, as on Lumabar: a square tile like the widgets' (as tall as they
    /// are, with their corners, shade and edge); inside it, with room all round, the plate
    /// that lights up under the pointer, and on it the first four of the group's apps,
    /// centred (one in the middle, two side by side, three with the third under the middle).
    /// Returns that plate.
    fn draw_folder(&mut self, cell: &ContainerVisual, apps: &[Entry]) -> Result<ShapeVisual> {
        let m = self.metrics;
        let (top, side) = self.tile_box();
        let (tile, _) = self.tile(side)?;
        // The cell hangs at the plate's top; the tile starts where the widgets do.
        tile.SetOffset(v3(self.folder_side(), top - m.inset))?;
        cell.Children()?.InsertAtTop(&tile)?;
        let inset = (side * design::FOLDER_INSET).round();
        let inner = side - 2.0 * inset;
        let plate = self.gfx.rounded_rect(inner, inner, (self.tile_radius() - inset).max(4.0), color(0x24, 0xFF, 0xFF, 0xFF))?;
        plate.SetOpacity(0.0)?;
        plate.SetOffset(v3(inset, inset))?;
        tile.Children()?.InsertAtTop(&plate)?;
        let pad = (inner * design::FOLDER_PAD).round();
        let gap = (inner * design::FOLDER_GAP).round().max(1.0);
        let mini = ((inner - 2.0 * pad - gap) / 2.0).floor().max(4.0);
        let pair = 2.0 * mini + gap;
        let shown = apps.len().min(4);
        let rows = if shown <= 2 { 1.0 } else { 2.0 };
        let upper = ((side - (rows * mini + (rows - 1.0) * gap)) / 2.0).round();
        for (index, app) in apps.iter().take(4).enumerate() {
            let Some(brush) = self.icon_brush_at(&app.icon, mini as u32) else { continue };
            let row = (index / 2) as f32;
            // A row of one is centred; a row of two fills the pair's width.
            let in_row = if index / 2 == 0 { shown.min(2) } else { shown - 2 };
            let x = if in_row == 1 { ((side - mini) / 2.0).round() } else { ((side - pair) / 2.0).round() + (index % 2) as f32 * (mini + gap) };
            let icon = self.gfx.compositor.CreateSpriteVisual()?;
            icon.SetSize(v2(mini, mini))?;
            icon.SetOffset(v3(x, upper + row * (mini + gap)))?;
            icon.SetBrush(&brush)?;
            tile.Children()?.InsertAtTop(&icon)?;
        }
        Ok(plate)
    }

    fn build(&mut self, entries: Vec<Entry>) -> Result<()> {
        let m = self.metrics;
        let compositor = self.gfx.compositor.clone();
        // Start and Search come first, then the apps, then the date and time.
        let targets: Vec<Target> = [Target::Start, Target::Search]
            .into_iter()
            .chain(entries.into_iter().map(Target::App))
            .collect();
        let count = targets.len() as f32;
        let face = crate::clock::now();
        let tile_gap = self.tile_gap();
        let tile_lead = (design::TILE_LEAD * m.scale).round();
        let tile_end = (design::TILE_END * m.scale).round();
        let separator = (design::SEPARATOR_WIDTH * m.scale).round();
        let separator_gap = (design::SEPARATOR_GAP * m.scale).round();
        let separator_lead = (design::SEPARATOR_LEAD * m.scale).round();
        // The widgets, in the order the Widgets page keeps, on either side of the apps; the
        // Claude tile only while it is on.
        let order: Vec<Widget> = self
            .widgets
            .iter()
            .copied()
            .filter(|widget| {
                (*widget != Widget::Claude || self.claude.is_some())
                    && (*widget != Widget::GitHub || self.github.is_some())
                    && (*widget != Widget::Media || !self.media_away)
            })
            .collect();
        let apps_at = order.iter().position(|widget| *widget == Widget::Apps).unwrap_or(order.len());
        let before = &order[..apps_at];
        self.github_size = self.github_sizes()?;
        let mut widths = HashMap::new();
        for widget in order.iter().copied() {
            let width = match widget {
                Widget::Media => (design::MEDIA_TILE * m.scale).round(),
                Widget::Claude => self.claude_width(),
                Widget::System => self.system_width(),
                Widget::Tray => (design::TRAY_TILE * m.scale).round(),
                Widget::Desktop => (design::DESKTOP_TILE * m.scale).round(),
                Widget::Battery => self.tile_box().1,
                Widget::Status => self.status_width(),
                Widget::Clock => self.clock_width(&face)?,
                Widget::GitHub => self.github_width(),
                Widget::Apps => 0.0,
                Widget::Separator(_) => (design::SEPARATOR_WIDTH * m.scale).round(),
            };
            widths.insert(widget, width);
        }
        // Claude's own icon, if the dock has the app.
        self.claude_icon = targets
            .iter()
            .filter_map(|target| match target {
                Target::App(entry) => Some(entry),
                _ => None,
            })
            .flat_map(|entry| std::iter::once(entry).chain(entry.group.iter().flat_map(|folder| folder.apps.iter())))
            .find(|entry| entry.exe.to_lowercase().ends_with("\\claude.exe"))
            .map(|entry| entry.icon.clone());

        // Where everything goes, from the bar's left edge, as if no tile were wide. The room
        // before an item depends on what comes before it: Search, a separator, the apps or
        // another tile.
        let search_end = m.inset + 2.0 * m.cell + m.gap;
        let mut places: Vec<(Widget, f32)> = Vec::new();
        let mut x = search_end;
        let mut previous: Option<Widget> = None;
        // The apps' places: an app's is a cell, a group's as wide as its square tile and the
        // room beside it.
        let apps_span: f32 = targets.iter().skip(2).map(|target| self.place_width(target) + m.gap).sum();
        let _ = count;
        let mut apps_end = search_end + apps_span;
        // A group at either end of the apps is a tile: beside a widget or a separator it keeps
        // the room tiles keep there, its own room beside it counted in.
        let is_group = |target: Option<&Target>| matches!(target, Some(Target::App(entry)) if entry.group.is_some());
        let (first_group, last_group) = (targets.len() > 2 && is_group(targets.get(2)), targets.len() > 2 && is_group(targets.last()));
        let folder_side = self.folder_side();
        let beside = |group: bool, room: f32, tile_room: f32| if group { (tile_room - folder_side).max(0.0) } else { room };
        self.lead = 0.0;
        for widget in order.iter().copied() {
            let before = match (previous, widget) {
                (None, Widget::Separator(_)) => separator_lead,
                (None, Widget::Apps) => 0.0,
                (None, _) => tile_lead,
                (Some(Widget::Apps), Widget::Separator(_)) => beside(last_group, separator_gap, separator_gap),
                (Some(Widget::Separator(_)), Widget::Apps) => beside(first_group, separator_gap, separator_gap),
                (Some(Widget::Separator(_)), _) | (Some(_), Widget::Separator(_)) => separator_gap,
                (Some(Widget::Apps), _) => beside(last_group, tile_lead, tile_gap),
                (Some(_), Widget::Apps) => beside(first_group, tile_lead, tile_gap),
                (Some(_), _) => tile_gap,
            };
            x += before;
            if widget == Widget::Apps {
                // The apps' own cells: the first one `lead` after Search's place.
                self.lead = x - search_end;
                apps_end = x + apps_span;
                x = apps_end;
            } else {
                places.push((widget, x));
                x += widths[&widget];
            }
            previous = Some(widget);
        }
        let pill_width = match previous {
            None | Some(Widget::Apps) => apps_end + beside(last_group, m.inset, tile_end),
            Some(_) => x + tile_end,
        };
        let pill_left = ((self.window_width - pill_width) / 2.0).round();

        // The bar grows with the tiles that widen: "Media", "Claude" and "System" are how
        // much wider each is just now. The bar stays centred, so half goes to each side.
        let growth = compositor.CreatePropertySet()?;
        // While the dock is being edited, or a widget is dragged, no tile is wide.
        let still = self.still();
        let media_extra = if !still && self.media_expanded && self.media.is_some() && order.contains(&Widget::Media) { self.media_expand_width() } else { 0.0 };
        let claude_extra = if !still && self.claude_expanded && self.claude_expandable() && order.contains(&Widget::Claude) { self.claude_expand_width() } else { 0.0 };
        let system_extra = if !still && self.system_expanded && order.contains(&Widget::System) { self.system_expand_width() } else { 0.0 };
        let github_extra = if !still && self.github_expanded && self.github_expandable() && order.contains(&Widget::GitHub) { self.github_expand_width() } else { 0.0 };
        self.media_expanded = media_extra > 0.0;
        self.claude_expanded = claude_extra > 0.0;
        self.system_expanded = system_extra > 0.0;
        self.github_expanded = github_extra > 0.0;
        (self.media_extra, self.claude_extra, self.system_extra, self.github_extra) = (media_extra, claude_extra, system_extra, github_extra);
        let extra = media_extra + claude_extra + system_extra + github_extra;
        self.extra = extra;
        growth.InsertScalar(&HSTRING::from("Media"), media_extra)?;
        growth.InsertScalar(&HSTRING::from("Claude"), claude_extra)?;
        growth.InsertScalar(&HSTRING::from("System"), system_extra)?;
        growth.InsertScalar(&HSTRING::from("GitHub"), github_extra)?;
        self.growth = Some(growth.clone());

        let pill: ContainerVisual = compositor.CreateContainerVisual()?;
        pill.SetSize(v2(pill_width + self.media_expand_width() + self.claude_expand_width() + self.system_expand_width() + self.github_expand_width(), m.bar))?;
        self.tie(&pill, "Offset", format!("Vector3({pill_left:.3} - {GROWN} / 2, 0, 0)"))?;
        // Attached to the screen edge: the shape runs past the bottom of the window, so only
        // the top corners are round. Floating, it is a pill round all over.
        let tall = if self.look.attached { m.bar + m.corner } else { m.bar };
        self.gfx.growing(Some((&growth, GROWN)));
        let (r, g, b) = self.look.tint;
        let background = (
            // Clear glass: no blur behind, only the tint.
            (!self.look.clear).then(|| self.gfx.glass(pill_width, m.bar, tall, m.corner)),
            self.gfx.rounded_rect(pill_width, tall, m.corner, color(self.look.glass, r, g, b)),
            self.gfx.liquid_edge(pill_width, m.bar, tall, m.corner),
        );
        // The grain, if asked for, over the tint and under the light edge; made wide enough
        // for every tile widened at once.
        let room = pill_width + self.media_expand_width() + self.claude_expand_width() + self.system_expand_width() + self.github_expand_width();
        let grain = (self.look.grain > 0).then(|| self.gfx.grain(pill_width, room, m.bar, tall, m.corner, self.look.grain));
        self.gfx.growing(None);
        let tint = background.1?;
        if let Some(glass) = background.0 {
            pill.Children()?.InsertAtTop(&glass?)?;
        }
        pill.Children()?.InsertAtTop(&tint)?;
        if let Some(grain) = grain {
            pill.Children()?.InsertAtTop(&grain?)?;
        }
        pill.Children()?.InsertAtTop(&background.2?)?;
        // The tint's brush, so that an app's colour can take its place.
        let tint_brush: CompositionColorBrush = tint.Shapes()?.GetAt(0)?.cast::<CompositionSpriteShape>()?.FillBrush()?.cast()?;
        if let Some(paint) = self.paint {
            tint_brush.SetColor(color(0xFF, paint.bar.0, paint.bar.1, paint.bar.2))?;
        }
        self.tint = Some(tint_brush);

        // Each tile that widens moves over what comes after it: everything hangs in a layer
        // that moves by the widening of the tiles before it.
        let left_origin = pill_left - extra / 2.0;
        let grower = |widget: Widget| match widget {
            Widget::Media => Some(("p.Media", media_extra)),
            Widget::Claude => Some(("p.Claude", claude_extra)),
            Widget::System => Some(("p.System", system_extra)),
            Widget::GitHub => Some(("p.GitHub", github_extra)),
            _ => None,
        };
        let mut layers: Vec<(String, ContainerVisual)> = Vec::new();
        let mut layer_for = |growing: &[Widget]| -> Result<(ContainerVisual, f32)> {
            let parts: Vec<(&str, f32)> = growing.iter().filter_map(|widget| grower(*widget)).collect();
            let now: f32 = parts.iter().map(|(_, extra)| extra).sum();
            if parts.is_empty() {
                return Ok((pill.clone(), 0.0));
            }
            let expression = format!("Vector3({}, 0, 0)", parts.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(" + "));
            if let Some((_, layer)) = layers.iter().find(|(known, _)| *known == expression) {
                return Ok((layer.clone(), now));
            }
            let layer = compositor.CreateContainerVisual()?;
            let tie = compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(expression.as_str()))?;
            tie.SetReferenceParameter(&HSTRING::from("p"), &growth)?;
            layer.StartAnimation(&HSTRING::from("Offset"), &tie)?;
            pill.Children()?.InsertAtTop(&layer)?;
            layers.push((expression, layer.clone()));
            Ok((layer, now))
        };
        let (apps_layer, apps_growth) = layer_for(before)?;
        self.apps_growers = before.iter().copied().filter(|widget| grower(*widget).is_some()).collect();
        let mut cells = Vec::with_capacity(targets.len());
        let glyph_colour = color(0xFF, 0xF5, 0xF5, 0xF7);
        let mut next_app = self.slot(2);
        for (index, target) in targets.into_iter().enumerate() {
            let width = self.place_width(&target);
            let left = if index < 2 { self.slot(index) } else { next_app };
            if index >= 2 {
                next_app += width + m.gap;
            }
            let cell = compositor.CreateContainerVisual()?;
            cell.SetSize(v2(width, m.cell))?;
            cell.SetOffset(v3(left, m.inset))?;

            // Concentric with the bar's corner.
            let mut plate = self.gfx.rounded_rect(m.cell, m.cell, (m.corner - m.inset).clamp(0.0, m.cell / 2.0), color(0x24, 0xFF, 0xFF, 0xFF))?;
            plate.SetOpacity(0.0)?;
            cell.Children()?.InsertAtTop(&plate)?;

            match &target {
                Target::Start | Target::Search => {
                    // A little smaller than an app icon, as glyphs fill their box edge to edge.
                    let size = if target == Target::Search {
                        (design::SEARCH * m.scale).round()
                    } else {
                        (design::ICON * 0.74 * m.scale).round()
                    };
                    // Start shows the user's own picture if there is one (`start.png` in
                    // HotDock's data folder), otherwise a plain launcher grid.
                    let own = if target == Target::Start { self.start_picture(size) } else { None };
                    if let Some(brush) = own {
                        let glyph = compositor.CreateSpriteVisual()?;
                        glyph.SetSize(v2(size, size))?;
                        glyph.SetBrush(&brush)?;
                        let margin = ((m.cell - size) / 2.0).round();
                        glyph.SetOffset(v3(margin, margin))?;
                        cell.Children()?.InsertAtTop(&glyph)?;
                    } else {
                        let glyph = if target == Target::Start {
                            self.gfx.grid_glyph(size, glyph_colour)?
                        } else {
                            self.gfx.search_glyph(size, glyph_colour)?
                        };
                        let margin = ((m.cell - size) / 2.0).round();
                        glyph.SetOffset(v3(margin, margin))?;
                        cell.Children()?.InsertAtTop(&glyph)?;
                    }
                }
                // Drawn on their own, after the apps.
                Target::Clock | Target::Tray | Target::Status | Target::Media | Target::Claude | Target::System | Target::GitHub | Target::Desktop | Target::Battery => {}
                // A group's tile lights up itself, in its own shape, instead of the app plate.
                Target::App(entry) if entry.group.is_some() => {
                    let apps = entry.group.as_ref().map(|folder| folder.apps.clone()).unwrap_or_default();
                    cell.Children()?.Remove(&plate)?;
                    plate = self.draw_folder(&cell, &apps)?;
                }
                Target::App(entry) => {
                    if let Some(brush) = self.icon_brush(&entry.icon) {
                        let icon = compositor.CreateSpriteVisual()?;
                        icon.SetSize(v2(m.icon, m.icon))?;
                        // Odd room is split with the extra pixel below the icon, which leaves
                        // the air between an icon and its dot that the earlier HotDock had.
                        let margin = ((m.cell - m.icon) / 2.0).floor();
                        icon.SetOffset(v3(margin, margin))?;
                        icon.SetBrush(&brush)?;
                        cell.Children()?.InsertAtTop(&icon)?;
                    }
                }
            }

            let origin = if index < 2 { left_origin } else { left_origin + apps_growth };
            if index < 2 { pill.Children()? } else { apps_layer.Children()? }.InsertAtTop(&cell)?;
            cells.push(Cell { target, left: origin + left, width, visual: cell, plate, mark: Mark::None, dot: None, attention: None });
        }


        // Tiles that are not on the dock draw nothing.
        self.media_parts = None;
        self.media_arrow = None;
        self.media_sources = None;
        self.media_buttons.clear();
        self.claude_parts = None;
        self.system_parts = None;
        self.battery_parts = None;
        self.status_signs = None;
        self.tray_arrow = None;
        self.clock = None;
        self.github_parts = None;
        // The widgets and the separators, each in the layer for the tiles before it.
        let separator_height = (design::SEPARATOR_HEIGHT * m.scale).round();
        let separator_top = ((m.bar - separator_height) / 2.0).round();
        let top = self.tile_box().0;
        let dragged = self.widget_drag.as_ref().map(|drag| (drag.widget, drag.float.clone()));
        if let Some((_, float)) = &dragged {
            float.Children()?.RemoveAll()?;
        }
        let mut placed: Vec<Placed> = Vec::new();
        for (widget, left) in places {
            let earlier: Vec<Widget> = order.iter().copied().take_while(|other| *other != widget).collect();
            let (layer, growth_before) = layer_for(&earlier)?;
            let width = widths[&widget];
            // The one being dragged hangs above the bar, under the pointer; its place on
            // the bar stays empty.
            let moving = dragged.as_ref().is_some_and(|(which, _)| *which == widget);
            let holder = match &dragged {
                Some((_, float)) if moving => float.Children()?,
                _ => layer.Children()?,
            };
            if let Widget::Separator(_) = widget {
                // The line in a holder of its own, so it moves and carries its "−" as a
                // tile does.
                let line = self.gfx.separator(separator, separator_height, SEPARATOR_COLOUR)?;
                let held = compositor.CreateContainerVisual()?;
                held.SetSize(v2(separator, separator_height))?;
                held.Children()?.InsertAtTop(&line)?;
                held.SetOffset(v3(if moving { 0.0 } else { left }, separator_top))?;
                holder.InsertAtTop(&held)?;
                placed.push(Placed { widget, visual: held, left: left_origin + growth_before + left, width: separator, badge: None });
                continue;
            }
            let (tile, plate, target, extra_now) = match widget {
                Widget::Media => {
                    let (tile, plate) = self.media_tile(width)?;
                    (tile, plate, Target::Media, media_extra)
                }
                Widget::Claude => {
                    let (tile, plate) = self.claude_tile(width)?;
                    (tile, plate, Target::Claude, claude_extra)
                }
                Widget::System => {
                    let (tile, plate) = self.system_tile(width)?;
                    (tile, plate, Target::System, system_extra)
                }
                Widget::Desktop => {
                    let (tile, plate) = self.desktop_tile(width)?;
                    (tile, plate, Target::Desktop, 0.0)
                }
                Widget::Battery => {
                    let (tile, plate) = self.battery_tile(width)?;
                    (tile, plate, Target::Battery, 0.0)
                }
                Widget::Tray => {
                    let (tile, plate) = self.tray_tile(width)?;
                    (tile, plate, Target::Tray, 0.0)
                }
                Widget::Status => {
                    let (tile, plate) = self.status_tile(width)?;
                    (tile, plate, Target::Status, 0.0)
                }
                Widget::Clock => {
                    let (tile, plate) = self.clock_tile(&face, width)?;
                    (tile, plate, Target::Clock, 0.0)
                }
                Widget::GitHub => {
                    let (tile, plate) = self.github_tile(width)?;
                    (tile, plate, Target::GitHub, github_extra)
                }
                Widget::Apps | Widget::Separator(_) => continue,
            };
            tile.SetOffset(v3(if moving { 0.0 } else { left }, top))?;
            holder.InsertAtTop(&tile)?;
            placed.push(Placed { widget, visual: tile.clone(), left: left_origin + growth_before + left, width, badge: None });
            cells.push(Cell {
                target,
                left: left_origin + growth_before + left,
                width: width + extra_now,
                visual: tile,
                plate,
                mark: Mark::None,
                dot: None,
                attention: None,
            });
        }

        // Being edited: a "−" in the corner of every widget and separator (not the one
        // that is being dragged).
        if self.editing {
            let fresh = std::mem::take(&mut self.badges_fresh);
            for item in placed.iter_mut() {
                if dragged.as_ref().is_some_and(|(which, _)| *which == item.widget) {
                    continue;
                }
                let size = (design::BADGE * m.scale).round();
                let (local_x, window_top) = if matches!(item.widget, Widget::Separator(_)) {
                    (((item.width - size) / 2.0).round(), ((m.bar - size) / 2.0).round())
                } else {
                    (-(design::BADGE_OUT * m.scale).round(), 0.0)
                };
                let local_y = window_top - if matches!(item.widget, Widget::Separator(_)) { separator_top } else { top };
                let badge = self.badge(size)?;
                badge.SetOffset(v3(local_x, local_y))?;
                item.visual.Children()?.InsertAtTop(&badge)?;
                if fresh {
                    self.pop_in(&badge, size)?;
                }
                item.badge = Some((item.left + local_x, window_top, size));
            }
        }
        self.placed = placed;

        self.hide_tip();
        let root = self.gfx.root.Children()?;
        root.RemoveAll()?;
        // The strip behind the dock, under everything, as wide and tall as the window.
        if self.back.is_some() {
            self.place_strip(self.paint.is_some())?;
        }
        if let Some(strip) = &self.back {
            root.InsertAtTop(&strip.root)?;
        }
        root.InsertAtTop(&pill)?;
        if let Some(drag) = &self.widget_drag {
            root.InsertAtTop(&drag.float)?;
            let left = (drag.pointer - drag.grab).clamp(0.0, (self.window_width - drag.width).max(0.0));
            drag.float.SetOffset(v3(left, 0.0))?;
        }
        self.pill = Some(pill);
        self.right = Some(apps_layer);
        self.pill_left = left_origin;
        self.pill_width = pill_width;
        self.drag = None;
        self.cells = cells;
        // A rebuilt bar shows its marks as they are, without motion.
        self.draw_marks(false);
        let hovered = self.hovered.take();
        self.hover(hovered.filter(|index| *index < self.cells.len()));
        Ok(())
    }

    /// The cell under a point of the window, if any.
    pub fn hit(&self, x: i32, y: i32) -> Option<usize> {
        let m = self.metrics;
        let (x, y) = (x as f32, y as f32);
        if y < 0.0 || y > m.bar {
            return None;
        }
        // The gap between two cells belongs to the nearer one, so the pointer never falls through.
        self.cells
            .iter()
            .position(|cell| x >= cell.left - m.gap / 2.0 && x < cell.left + cell.width + m.gap / 2.0)
    }

    /// Each cell's left edge and width (window pixels), for the test program.
    pub fn boxes(&self) -> Vec<(f32, f32)> {
        self.cells.iter().map(|cell| (cell.left, cell.width)).collect()
    }

    /// Where widget tiles sit (top and height, window pixels) and their corner, for the test
    /// program.
    pub fn tile_shape(&self) -> (f32, f32, f32) {
        let (top, height) = self.tile_box();
        (top, height, self.tile_radius())
    }

    /// Each cell with its middle (window pixels, from the left), for the test program.
    pub fn layout(&self) -> Vec<(Target, i32, Mark)> {
        self.cells
            .iter()
            .map(|cell| (cell.target.clone(), (cell.left + cell.width / 2.0) as i32, cell.mark))
            .collect()
    }

    /// Tells the dock which window is in front and which windows ask for attention.
    /// Returns whether any cell looks different now.
    pub fn mark(&mut self, front: Option<isize>, wanting: &[isize]) -> bool {
        self.front = front;
        self.wanting = wanting.to_vec();
        self.draw_marks(true)
    }

    /// Brings each cell's mark in line with what is known about its app. With `moving`, a
    /// dot that is already there widens, narrows and changes colour smoothly.
    fn draw_marks(&mut self, moving: bool) -> bool {
        let mut changed = false;
        for index in 0..self.cells.len() {
            let mark = match &self.cells[index].target {
                Target::App(entry) if entry.windows.is_empty() => Mark::None,
                Target::App(entry) if self.front.is_some_and(|front| entry.windows.contains(&front)) => Mark::Active,
                Target::App(entry) if entry.windows.iter().any(|window| self.wanting.contains(window)) => Mark::Attention,
                Target::App(_) => Mark::Running,
                _ => Mark::None,
            };
            if mark == self.cells[index].mark {
                continue;
            }
            changed = true;
            let _ = self.show_mark(index, mark, moving);
            self.cells[index].mark = mark;
        }
        changed
    }

    /// What the dot looks like for a mark: its width and colour.
    fn dot_look(&self, mark: Mark) -> (f32, windows::UI::Color) {
        let m = self.metrics;
        let wide = (m.dot * 3.5).round();
        let (r, g, b) = self.look.dot;
        match mark {
            // The app in front: the full colour, and wider.
            Mark::Active => (wide, color(0xFF, r, g, b)),
            // Asking for attention stays orange whatever the dots' colour, so it stands out.
            Mark::Attention => (wide, color(0xFF, 0xFF, 0x9F, 0x0A)),
            _ => (m.dot, color(self.look.dot_opacity, r, g, b)),
        }
    }

    fn show_mark(&mut self, index: usize, mark: Mark, moving: bool) -> Result<()> {
        let m = self.metrics;
        let children = self.cells[index].visual.Children()?;

        // The attention plate comes and goes with the attention.
        if mark != Mark::Attention {
            if let Some(plate) = self.cells[index].attention.take() {
                children.Remove(&plate)?;
            }
        } else if self.cells[index].attention.is_none() {
            // Under an app its plate; under a group its tile.
            let plate = if matches!(&self.cells[index].target, Target::App(entry) if entry.group.is_some()) {
                let (top, side) = self.tile_box();
                let plate = self.gfx.rounded_rect(side, side, self.tile_radius(), color(0x52, 0xFF, 0x9F, 0x0A))?;
                plate.SetOffset(v3(self.folder_side(), top - m.inset))?;
                plate
            } else {
                self.gfx.rounded_rect(m.cell, m.cell, (m.corner - m.inset).clamp(0.0, m.cell / 2.0), color(0x52, 0xFF, 0x9F, 0x0A))?
            };
            let pulse = self.gfx.compositor.CreateScalarKeyFrameAnimation()?;
            pulse.InsertKeyFrame(0.0, 0.4)?;
            pulse.InsertKeyFrame(0.5, 1.0)?;
            pulse.InsertKeyFrame(1.0, 0.4)?;
            pulse.SetDuration(Duration::from_millis(1400).into())?;
            pulse.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            // Without animations the plate stays lit instead of pulsing.
            if self.look.motion < 2 {
                plate.StartAnimation(&HSTRING::from("Opacity"), &pulse)?;
            }
            children.InsertAtBottom(&plate)?;
            self.cells[index].attention = Some(plate);
        }

        if mark == Mark::None {
            if let Some(dot) = self.cells[index].dot.take() {
                children.Remove(&dot.visual)?;
            }
            return Ok(());
        }
        let (width, fill) = self.dot_look(mark);
        let place = self.cells[index].width;
        let size = v2(width, m.dot);
        let offset = v2(((place - width) / 2.0).round(), 0.0);
        match &self.cells[index].dot {
            Some(dot) if moving => {
                let compositor = &self.gfx.compositor;
                let ease = compositor.CreateCubicBezierEasingFunction(v2(0.2, 0.8), v2(0.2, 1.0))?;
                for (property, value) in [("Size", size), ("Offset", offset)] {
                    let animation = compositor.CreateVector2KeyFrameAnimation()?;
                    animation.InsertKeyFrameWithEasingFunction(1.0, value, &ease)?;
                    animation.SetDuration(self.timing(DOT_MOTION))?;
                    dot.geometry.StartAnimation(&HSTRING::from(property), &animation)?;
                }
                let tint = compositor.CreateColorKeyFrameAnimation()?;
                tint.InsertKeyFrameWithEasingFunction(1.0, fill, &ease)?;
                tint.SetDuration(self.timing(DOT_MOTION))?;
                dot.brush.StartAnimation(&HSTRING::from("Color"), &tint)?;
            }
            Some(dot) => {
                dot.geometry.SetSize(size)?;
                dot.geometry.SetOffset(offset)?;
                dot.brush.SetColor(fill)?;
            }
            None => {
                let geometry = self.gfx.rounded_geometry(width, m.dot, m.dot / 2.0)?;
                geometry.SetOffset(offset)?;
                let brush = self.gfx.compositor.CreateColorBrushWithColor(fill)?;
                let shape = self.gfx.compositor.CreateSpriteShapeWithGeometry(&geometry)?;
                shape.SetFillBrush(&brush)?;
                // As wide as the cell, so the dot can widen inside it.
                let visual = self.gfx.compositor.CreateShapeVisual()?;
                visual.SetSize(v2(place, m.dot))?;
                visual.Shapes()?.Append(&shape)?;
                let lift = (design::DOT_LIFT * m.scale).round();
                visual.SetOffset(v3(0.0, m.cell - m.dot - lift))?;
                children.InsertAtTop(&visual)?;
                self.cells[index].dot = Some(Dot { visual, geometry, brush });
            }
        }
        Ok(())
    }

    /// Where widget tiles sit on the bar: how far down from its top edge, and how high.
    fn tile_box(&self) -> (f32, f32) {
        let m = self.metrics;
        let top = (design::TILE_TOP * m.scale).round();
        // Level at the bottom with the plate under an app, at every scale.
        (top, m.inset + m.cell - top)
    }

    /// The date and time tile's texts, laid out: the day and date on the left, one under the
    /// other, the time on the right.
    fn clock_texts(&self, face: &crate::clock::Face) -> Result<[crate::gfx::Text; 3]> {
        let px = |units: f32| (units * self.metrics.scale).round();
        let font = crate::gfx::UI_FONT;
        let white = color(0xFF, 0xF5, 0xF5, 0xF7);
        Ok([
            self.gfx.text(&face.day, font, px(9.0), 600, DAY_RED)?,
            self.gfx.text(&face.date, font, px(15.0), 700, white)?,
            self.gfx.text(&face.time, font, px(15.0), 700, white)?,
        ])
    }

    /// How wide the tile is for these words: as wide as they are, as in the earlier HotDock
    /// (so it can change by a few pixels when the time does).
    fn clock_width(&self, face: &crate::clock::Face) -> Result<f32> {
        let px = |units: f32| (units * self.metrics.scale).round();
        let [day, date, time] = self.clock_texts(face)?;
        Ok((px(design::TILE_PAD_LEFT) + day.width.max(date.width) + px(design::TILE_COLUMN_GAP) + time.width + px(design::TILE_PAD_RIGHT)).ceil())
    }

    /// Where each of the tile's texts goes, inside a tile `width` wide.
    fn clock_places(&self, texts: &[crate::gfx::Text; 3], width: f32) -> [(f32, f32); 3] {
        let px = |units: f32| (units * self.metrics.scale).round();
        let height = self.tile_box().1;
        let [day, date, time] = texts;
        // The day sits close on top of the date; the pair is centred, and so is the time.
        let step = day.height * 0.82 + px(3.2);
        let day_top = ((height - step - date.height) / 2.0).round();
        [
            (px(design::TILE_PAD_LEFT), day_top),
            (px(design::TILE_PAD_LEFT), (day_top + step).round()),
            ((width - px(design::TILE_PAD_RIGHT) - time.width).round(), ((height - time.height) / 2.0).round()),
        ]
    }

    /// An empty widget tile `width` wide: its visual and the plate shown while the pointer
    /// is on it.
    fn tile(&self, width: f32) -> Result<(ContainerVisual, ShapeVisual)> {
        let (_, height) = self.tile_box();
        // Concentric with the bar's corner.
        let radius = self.tile_radius();
        let tile = self.gfx.compositor.CreateContainerVisual()?;
        tile.SetSize(v2(width, height))?;
        let children = tile.Children()?;
        children.InsertAtTop(&self.gfx.rounded_rect(width, height, radius, color(self.look.tiles, 0x00, 0x00, 0x00))?)?;
        let plate = self.gfx.rounded_rect(width, height, radius, color(0x14, 0xFF, 0xFF, 0xFF))?;
        plate.SetOpacity(0.0)?;
        children.InsertAtTop(&plate)?;
        // The edge's strength measured on the earlier tile: 29% white at the top, 15% down
        // the sides, 20% at the bottom.
        children.InsertAtTop(&self.gfx.edge_line(width, height, radius, &[(0.0, 0x4A), (0.3, 0x26), (0.7, 0x26), (1.0, 0x32)])?)?;
        Ok((tile, plate))
    }

    /// The show-desktop tile: narrow, with a quiet upright line in the middle, as the
    /// Windows taskbar's own sliver has.
    fn desktop_tile(&mut self, width: f32) -> Result<(ContainerVisual, ShapeVisual)> {
        let px = |units: f32| (units * self.metrics.scale).round();
        let (tile, plate) = self.tile(width)?;
        let height = self.tile_box().1;
        let (thick, tall) = (px(design::DESKTOP_LINE).max(1.0), px(design::DESKTOP_LINE_HEIGHT));
        let line = self.gfx.rounded_rect(thick, tall, thick / 2.0, color(0x99, 0xF5, 0xF5, 0xF7))?;
        line.SetOffset(v3(((width - thick) / 2.0).round(), ((height - tall) / 2.0).round()))?;
        tile.Children()?.InsertAtTop(&line)?;
        Ok((tile, plate))
    }

    /// The battery as Windows last reported it.
    pub fn battery(&self) -> crate::battery::Power {
        self.battery
    }

    /// Tells the battery tile the latest reading.
    pub fn set_battery(&mut self, power: crate::battery::Power) -> Result<()> {
        if power == self.battery {
            return Ok(());
        }
        self.battery = power;
        self.draw_battery()
    }

    /// The battery tile: square; what is in it is drawn by `draw_battery`.
    fn battery_tile(&mut self, width: f32) -> Result<(ContainerVisual, ShapeVisual)> {
        let (tile, plate) = self.tile(width)?;
        let height = self.tile_box().1;
        let parts = self.gfx.compositor.CreateContainerVisual()?;
        parts.SetSize(v2(width, height))?;
        let shape = self.gfx.rounded_geometry(width, height, self.tile_radius())?;
        parts.SetClip(&self.gfx.compositor.CreateGeometricClipWithGeometry(&shape)?)?;
        // Under the tile's edge line, over its plate.
        tile.Children()?.InsertBelow(&parts, &plate)?;
        self.battery_parts = Some(parts);
        self.draw_battery()?;
        Ok((tile, plate))
    }

    /// The colour the battery's water has now: which one, and its top and bottom.
    /// Red at 10% and yellow at 20% on battery (if the warning is on), yellow while
    /// Windows' energy saver is on (if that is on), otherwise the chosen blue or green.
    pub fn battery_colour(&self) -> &'static str {
        let power = &self.battery;
        let level = power.percent.unwrap_or(100);
        let low = self.look.battery_low && !power.plugged;
        if low && level <= 10 {
            "red"
        } else if (low && level <= 20) || (self.look.battery_saver && power.saver) {
            "yellow"
        } else if self.look.battery_colour == 1 {
            "green"
        } else {
            "blue"
        }
    }

    /// Draws the water, its waves, the bubbles while it charges, and the percentage.
    fn draw_battery(&mut self) -> Result<()> {
        let Some(container) = self.battery_parts.clone() else { return Ok(()) };
        let m = self.metrics;
        let px = |units: f32| units * m.scale;
        let (width, height) = (container.Size()?.X, self.tile_box().1);
        let children = container.Children()?;
        children.RemoveAll()?;
        let compositor = &self.gfx.compositor;
        let power = self.battery;
        let Some(percent) = power.percent else {
            // No battery: a quiet dash.
            let text = self.gfx.text("—", crate::gfx::UI_FONT, px(design::BATTERY_FONT), 600, SECONDARY_TEXT)?;
            let sprite = self.gfx.label(&text)?;
            sprite.SetOffset(v3(((width - text.width) / 2.0).round(), cap_top(height / 2.0, px(design::BATTERY_FONT))))?;
            children.InsertAtTop(&sprite)?;
            return Ok(());
        };
        // Top and bottom of the water, and its waves behind (sampled from the earlier look:
        // light at the surface, deeper below).
        let (top, bottom, back): ((u8, u8, u8), (u8, u8, u8), (u8, u8, u8)) = match self.battery_colour() {
            "red" => ((0xFF, 0x8A, 0x7E), (0xE0, 0x34, 0x2B), (0x8E, 0x1F, 0x19)),
            "yellow" => ((0xFF, 0xE2, 0x7A), (0xF0, 0xB0, 0x00), (0x9C, 0x70, 0x00)),
            "green" => ((0x74, 0xE0, 0x8F), (0x1F, 0xAE, 0x4E), (0x14, 0x6E, 0x33)),
            _ => ((0x62, 0xB1, 0xE9), (0x1C, 0x76, 0xD9), (0x1B, 0x4E, 0x8C)),
        };
        let surface = (height * (1.0 - f32::from(percent) / 100.0)).round();
        let (pixel_width, pixel_height) = (width.round().max(1.0) as usize, height.round().max(1.0) as usize);
        // A wave travels a tile's width and repeats, so a strip two tiles wide that moves by
        // one tile loops without a seam.
        let strip = |amplitude: f32, lift: f32, phase: f32, body: &dyn Fn(f32, f32) -> (f32, f32, f32, f32)| -> Result<SpriteVisual> {
            let strip_width = pixel_width * 2;
            let mut pixels = vec![0u8; strip_width * pixel_height * 4];
            for column in 0..strip_width {
                let x = column as f32 + 0.5;
                let turn = std::f32::consts::TAU * x / pixel_width as f32;
                let edge = surface - lift + amplitude * (turn + phase).sin() + amplitude * 0.35 * (2.0 * turn + phase * 1.7).sin();
                for row in 0..pixel_height {
                    let y = row as f32 + 0.5;
                    let cover = (y - edge + 0.5).clamp(0.0, 1.0);
                    if cover <= 0.0 {
                        continue;
                    }
                    let (r, g, b, a) = body(y, y - edge);
                    let alpha = a * cover;
                    let at = (row * strip_width + column) * 4;
                    pixels[at] = (b * alpha * 255.0).round() as u8;
                    pixels[at + 1] = (g * alpha * 255.0).round() as u8;
                    pixels[at + 2] = (r * alpha * 255.0).round() as u8;
                    pixels[at + 3] = (alpha * 255.0).round() as u8;
                }
            }
            let sprite = compositor.CreateSpriteVisual()?;
            sprite.SetSize(v2(strip_width as f32, pixel_height as f32))?;
            sprite.SetBrush(&self.gfx.bitmap_brush(&pixels, strip_width as u32, pixel_height as u32)?)?;
            Ok(sprite)
        };
        let unit = |value: u8| f32::from(value) / 255.0;
        let mix = |a: u8, b: u8, t: f32| unit(a) + (unit(b) - unit(a)) * t;
        let shine = px(design::BATTERY_SHINE);
        let back_wave = strip(px(design::BATTERY_BACK_WAVE), px(1.4), 2.2, &|_, _| (unit(back.0), unit(back.1), unit(back.2), 0.6))?;
        let front_wave = strip(px(design::BATTERY_WAVE), 0.0, 0.0, &|y, below| {
            let t = ((y - surface) / (height - surface).max(1.0)).clamp(0.0, 1.0);
            let (mut r, mut g, mut b) = (mix(top.0, bottom.0, t), mix(top.1, bottom.1, t), mix(top.2, bottom.2, t));
            // A bright line along the surface.
            if below < shine {
                let light = 0.35 * (1.0 - below / shine).clamp(0.0, 1.0);
                (r, g, b) = (r + (1.0 - r) * light, g + (1.0 - g) * light, b + (1.0 - b) * light);
            }
            (r, g, b, 1.0)
        })?;
        children.InsertAtTop(&back_wave)?;
        children.InsertAtTop(&front_wave)?;
        // The water moves while the computer is plugged in; on battery it lies still, so as
        // not to spend the battery on it. Not at all without animations.
        let moving = power.plugged && self.look.motion == 0;
        let linear = compositor.CreateLinearEasingFunction()?;
        if moving {
            for (wave, from, to, period) in [(&front_wave, 0.0, -width, design::BATTERY_WAVE_MS), (&back_wave, -width, 0.0, design::BATTERY_BACK_WAVE_MS)] {
                let travel = compositor.CreateVector3KeyFrameAnimation()?;
                travel.InsertKeyFrameWithEasingFunction(0.0, v3(from, 0.0), &linear)?;
                travel.InsertKeyFrameWithEasingFunction(1.0, v3(to, 0.0), &linear)?;
                travel.SetDuration(Duration::from_millis(period).into())?;
                travel.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
                wave.StartAnimation(&HSTRING::from("Offset"), &travel)?;
            }
        } else {
            back_wave.SetOffset(v3(-width * 0.37, 0.0))?;
        }
        // Bubbles rise from the bottom to the surface while it charges.
        if moving && power.charging && surface < height - px(8.0) {
            let radius = px(design::BATTERY_BUBBLE);
            for bubble in 0..design::BATTERY_BUBBLES {
                // Spread across the tile, each its own size, speed and moment.
                let share = (bubble as f32 * 0.618_034).fract();
                let size = radius * (0.7 + 0.6 * ((bubble * 7 % 5) as f32 / 4.0));
                let x = (width * (0.14 + 0.72 * share)).round();
                let dot = compositor.CreateShapeVisual()?;
                dot.SetSize(v2(size * 2.0, size * 2.0))?;
                let geometry = compositor.CreateEllipseGeometry()?;
                geometry.SetCenter(v2(size, size))?;
                geometry.SetRadius(v2(size, size))?;
                let shape = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
                shape.SetFillBrush(&compositor.CreateColorBrushWithColor(color(0xD0, 0xFF, 0xFF, 0xFF))?)?;
                dot.Shapes()?.Append(&shape)?;
                dot.SetOpacity(0.0)?;
                let (start, end) = (height + size, surface + px(2.0));
                let rise = compositor.CreateVector3KeyFrameAnimation()?;
                rise.InsertKeyFrameWithEasingFunction(0.0, v3(x - size, start - size), &linear)?;
                rise.InsertKeyFrameWithEasingFunction(1.0, v3(x - size + px(1.5) * (share - 0.5), end - size), &linear)?;
                let seconds = 1.9 + 1.4 * ((bubble * 3 % 7) as f32 / 6.0);
                let duration = Duration::from_secs_f32(seconds * (height - surface).max(px(10.0)) / height);
                rise.SetDuration(duration.into())?;
                rise.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
                rise.SetDelayTime(Duration::from_secs_f32(share * 2.2).into())?;
                let fade = compositor.CreateScalarKeyFrameAnimation()?;
                let strength = 0.45 + 0.4 * ((bubble * 5 % 3) as f32 / 2.0);
                fade.InsertKeyFrame(0.0, 0.0)?;
                fade.InsertKeyFrame(0.15, strength)?;
                fade.InsertKeyFrame(0.8, strength)?;
                fade.InsertKeyFrame(1.0, 0.0)?;
                fade.SetDuration(duration.into())?;
                fade.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
                fade.SetDelayTime(Duration::from_secs_f32(share * 2.2).into())?;
                dot.StartAnimation(&HSTRING::from("Offset"), &rise)?;
                dot.StartAnimation(&HSTRING::from("Opacity"), &fade)?;
                children.InsertAtTop(&dot)?;
            }
        }
        // The percentage, with a bolt before it while plugged in; dark on yellow water,
        // white elsewhere, with a soft shadow.
        let size = px(design::BATTERY_FONT);
        let over_water = surface < height / 2.0;
        let ink = if over_water && self.battery_colour() == "yellow" { color(0xFF, 0x1C, 0x1C, 0x1E) } else { color(0xFF, 0xFF, 0xFF, 0xFF) };
        let number = self.gfx.text(&percent.to_string(), crate::gfx::UI_FONT, size, 700, ink)?;
        let bolt = if power.plugged { Some(self.gfx.bolt(px(design::BATTERY_BOLT), ink)?) } else { None };
        let gap = px(design::BATTERY_BOLT_GAP);
        let whole = number.width + bolt.as_ref().map_or(0.0, |bolt| bolt.Size().map_or(0.0, |size| size.X) + gap);
        let mut left = ((width - whole) / 2.0).round();
        let middle = height / 2.0;
        if let Some(bolt) = &bolt {
            let size = bolt.Size()?;
            bolt.SetOffset(v3(left, (middle - size.Y / 2.0).round()))?;
            children.InsertAtTop(bolt)?;
            left += size.X + gap;
        }
        if ink.R == 0xFF {
            let shade = self.gfx.text(&percent.to_string(), crate::gfx::UI_FONT, size, 700, color(0x40, 0x00, 0x00, 0x00))?;
            let sprite = self.gfx.label(&shade)?;
            sprite.SetOffset(v3(left, cap_top(middle, size) + px(0.6).max(1.0)))?;
            children.InsertAtTop(&sprite)?;
        }
        let sprite = self.gfx.label(&number)?;
        sprite.SetOffset(v3(left, cap_top(middle, size)))?;
        children.InsertAtTop(&sprite)?;
        Ok(())
    }

    /// The notification area's tile: an upward arrow.
    fn tray_tile(&mut self, width: f32) -> Result<(ContainerVisual, ShapeVisual)> {
        let px = |units: f32| units * self.metrics.scale;
        let (tile, plate) = self.tile(width)?;
        let height = self.tile_box().1;
        let stroke = px(design::CHEVRON_STROKE);
        let arrow = self.gfx.chevron_glyph(px(design::CHEVRON_WIDTH), px(design::CHEVRON_HEIGHT), stroke, color(0xFF, 0xF5, 0xF5, 0xF7))?;
        let size = arrow.Size()?;
        arrow.SetOffset(v3(((width - size.X) / 2.0).round(), ((height - size.Y) / 2.0 + px(design::CHEVRON_DROP)).round()))?;
        // It turns about its own middle, so it stays in place.
        arrow.SetCenterPoint(windows_numerics::Vector3 { X: size.X / 2.0, Y: size.Y / 2.0, Z: 0.0 })?;
        arrow.SetRotationAngleInDegrees(if self.tray_open { 180.0 } else { 0.0 })?;
        tile.Children()?.InsertAtTop(&arrow)?;
        self.tray_arrow = Some(arrow);
        Ok((tile, plate))
    }

    /// The media tile's list of apps opened or closed: its arrow turns down, or back up.
    pub fn sources_open(&mut self, open: bool) {
        if self.sources_open == open {
            return;
        }
        self.sources_open = open;
        let Some((arrow, _)) = &self.media_arrow else { return };
        let compositor = &self.gfx.compositor;
        let turn = compositor.CreateScalarKeyFrameAnimation().and_then(|turn| {
            let ease = compositor.CreateCubicBezierEasingFunction(v2(0.2, 0.8), v2(0.2, 1.0))?;
            turn.InsertKeyFrameWithEasingFunction(1.0, if open { 180.0 } else { 0.0 }, &ease)?;
            turn.SetDuration(self.timing(TRAY_TURN))?;
            Ok(turn)
        });
        if let Ok(turn) = turn {
            let _ = arrow.StartAnimation(&HSTRING::from("RotationAngleInDegrees"), &turn);
        }
    }

    /// The pointer came onto the media tile's arrow, or left it.
    pub fn sources_hot(&mut self, hot: bool) {
        if self.sources_hot == hot {
            return;
        }
        self.sources_hot = hot;
        if let Some((_, plate)) = &self.media_arrow {
            let _ = self.fade(plate, if hot { 1.0 } else { 0.0 }, 90);
        }
    }

    /// The notification area's panel opened or closed: its arrow turns to point down while
    /// it is open, and back up.
    pub fn tray_opened(&mut self, open: bool) {
        if self.tray_open == open {
            return;
        }
        self.tray_open = open;
        let Some(arrow) = &self.tray_arrow else { return };
        let compositor = &self.gfx.compositor;
        let turn = compositor.CreateScalarKeyFrameAnimation().and_then(|turn| {
            let ease = compositor.CreateCubicBezierEasingFunction(v2(0.2, 0.8), v2(0.2, 1.0))?;
            turn.InsertKeyFrameWithEasingFunction(1.0, if open { 180.0 } else { 0.0 }, &ease)?;
            turn.SetDuration(self.timing(TRAY_TURN))?;
            Ok(turn)
        });
        if let Ok(turn) = turn {
            let _ = arrow.StartAnimation(&HSTRING::from("RotationAngleInDegrees"), &turn);
        }
    }

    /// How wide the network and sound tile is.
    fn status_width(&self) -> f32 {
        let scale = self.metrics.scale;
        (2.0 * design::STATUS_PAD * scale + 2.0 * (design::STATUS_SIGN * scale).round() + design::STATUS_GAP * scale).round()
    }

    /// The network and sound tile; its signs are drawn by `draw_status`.
    fn status_tile(&mut self, width: f32) -> Result<(ContainerVisual, ShapeVisual)> {
        let (tile, plate) = self.tile(width)?;
        let signs = self.gfx.compositor.CreateContainerVisual()?;
        signs.SetSize(v2(width, self.tile_box().1))?;
        tile.Children()?.InsertAtTop(&signs)?;
        self.status_signs = Some(signs);
        self.draw_status()?;
        Ok((tile, plate))
    }

    /// The signs Windows itself uses (Segoe Fluent Icons): which, and how strong (faint when
    /// there is nothing to play through). Without internet, connected or not, Windows 11's
    /// own sign for it: a globe with a "no" sign (F384), as its taskbar shows.
    fn status_signs(&self) -> Vec<(f32, char, f32)> {
        use crate::status::Network;
        let faint = 0.5;
        let mut signs = Vec::new();
        match &self.status.0 {
            Network::None | Network::Wired { internet: false, .. } | Network::Wireless { internet: false, .. } => signs.push((0.0, NO_INTERNET, 1.0)),
            // Drawn by hand (see `gfx.wired_glyph`); this code stands for it.
            Network::Wired { .. } => signs.push((0.0, WIRED, 1.0)),
            Network::Wireless { bars, internet, .. } => {
                // The full fan faintly, the bars there are over it.
                signs.push((0.0, '\u{E701}', 0.3));
                let level = match bars {
                    5.. => '\u{E701}',
                    4 => '\u{E874}',
                    2 | 3 => '\u{E873}',
                    _ => '\u{E872}',
                };
                signs.push((0.0, level, if *internet { 1.0 } else { faint }));
            }
        }
        let sound = match self.status.1 {
            None => ('\u{E74F}', faint),
            Some(sound) if sound.muted => ('\u{E74F}', 1.0),
            Some(sound) if sound.level <= 0.005 => ('\u{E992}', 1.0),
            Some(sound) if sound.level < 0.34 => ('\u{E993}', 1.0),
            Some(sound) if sound.level < 0.67 => ('\u{E994}', 1.0),
            Some(_) => ('\u{E995}', 1.0),
        };
        signs.push((1.0, sound.0, sound.1));
        signs
    }

    /// Draws the network and sound signs into their tile.
    fn draw_status(&self) -> Result<()> {
        let Some(container) = &self.status_signs else { return Ok(()) };
        let scale = self.metrics.scale;
        let em = (design::STATUS_SIGN * scale).round();
        let (pad, gap) = (design::STATUS_PAD * scale, design::STATUS_GAP * scale);
        let height = self.tile_box().1;
        let children = container.Children()?;
        children.RemoveAll()?;
        let white = color(0xFF, 0xF5, 0xF5, 0xF7);
        for (slot, sign, opacity) in self.status_signs() {
            let left = pad + slot * (em + gap);
            if sign == WIRED {
                // Its ink is 8.5 units down from its top; its middle a pixel above the tile's.
                let drawn = self.gfx.wired_glyph(scale, white)?;
                drawn.SetOffset(v3(left.round(), (height / 2.0 - 1.0 - 8.5 * scale).round()))?;
                drawn.SetOpacity(opacity)?;
                children.InsertAtTop(&drawn)?;
                continue;
            }
            let text = self.gfx.text(&sign.to_string(), "Segoe Fluent Icons", em, 400, white)?;
            let label = self.gfx.label(&text)?;
            label.SetOffset(v3((left + (em - text.width) / 2.0).round(), ((height - text.height) / 2.0 - design::STATUS_LIFT * scale).round()))?;
            label.SetOpacity(opacity)?;
            children.InsertAtTop(&label)?;
        }
        Ok(())
    }

    /// Tells the tile what the network and the sound are now. Returns whether it changed.
    pub fn set_status(&mut self, network: crate::status::Network, sound: Option<crate::status::Sound>) -> Result<bool> {
        // A change in volume too small to change the sign still changes the tip.
        if self.status == (network.clone(), sound) {
            return Ok(false);
        }
        self.status = (network, sound);
        self.draw_status()?;
        Ok(true)
    }

    /// The network and the sound as the tile shows them.
    pub fn status(&self) -> &(crate::status::Network, Option<crate::status::Sound>) {
        &self.status
    }

    /// What the tile's label says: the connection, then the volume.
    fn status_words(&self) -> String {
        use crate::status::Network;
        let network = match &self.status.0 {
            Network::None => words::not_connected().to_owned(),
            Network::Wired { internet, name } | Network::Wireless { internet, name, .. } => {
                let name = if name.is_empty() {
                    if matches!(self.status.0, Network::Wired { .. }) { "Ethernet" } else { "Wi-Fi" }.to_owned()
                } else {
                    name.clone()
                };
                if *internet { name } else { format!("{name} ({})", words::no_internet()) }
            }
        };
        let sound = match self.status.1 {
            None => words::no_speakers().to_owned(),
            Some(sound) if sound.muted => words::muted().to_owned(),
            Some(sound) => words::volume((sound.level * 100.0).round() as u32),
        };
        format!("{network}  ·  {sound}")
    }

    /// How wide the system tile is, and how much wider it gets under the pointer (room for
    /// the bars).
    fn system_width(&self) -> f32 {
        (design::SYSTEM_TILE * self.metrics.scale).round()
    }

    fn system_expand_width(&self) -> f32 {
        (design::SYSTEM_WIDE * self.metrics.scale).round() - self.system_width()
    }

    fn github_width(&self) -> f32 {
        self.github_size.0
    }

    fn github_expand_width(&self) -> f32 {
        (self.github_size.1 - self.github_size.0).max(0.0)
    }

    /// The GitHub tile widens only while it has a calendar to show.
    fn github_expandable(&self) -> bool {
        matches!(self.github, Some(crate::github::State::Shown(_)))
    }

    pub fn github_expanded(&self) -> bool {
        self.github_expanded
    }

    pub fn github(&self) -> Option<&crate::github::State> {
        self.github.as_ref()
    }

    /// Tells the GitHub tile what GitHub said (`None`: the tile is off the dock).
    pub fn set_github(&mut self, state: Option<crate::github::State>) -> Result<()> {
        if state == self.github {
            return Ok(());
        }
        let was_on = self.github.is_some();
        let size = self.github_size;
        self.github = state;
        let new_size = self.github_sizes()?;
        if was_on != self.github.is_some() || new_size != size {
            // A tile more or less, or one of another width.
            self.github_size = new_size;
            let entries = self.entries();
            return self.build(entries);
        }
        if !self.github_expandable() {
            self.expand(Grow::GitHub, false);
        }
        self.draw_github()
    }

    /// The pieces of the tile's line, left to right: a number (bright), a word (grey) or the
    /// flame, each with the room before it. Narrow, this week and the streak; widened,
    /// today first. Without a calendar, a short note.
    fn github_line(&self, wide: bool) -> Result<Vec<(f32, Text, bool)>> {
        use crate::github::State;
        let m = self.metrics;
        let font = design::GITHUB_FONT * m.scale;
        let gap = |units: f32| (units * m.scale).round();
        let white = color(0xFF, 0xF5, 0xF5, 0xF7);
        let number = |value: &str| self.gfx.text(value, crate::gfx::UI_FONT, font, 700, white);
        let word = |value: &str| self.gfx.text(value, crate::gfx::UI_FONT, font, 400, SECONDARY_TEXT);
        let mut line = Vec::new();
        match &self.github {
            Some(State::Shown(activity)) => {
                if wide {
                    line.push((0.0, number(&activity.today.to_string())?, false));
                    line.push((gap(design::GITHUB_WORD_GAP), word(words::github_today())?, false));
                }
                line.push((if wide { gap(design::GITHUB_GROUP_GAP) } else { 0.0 }, number(&activity.week.to_string())?, false));
                line.push((gap(design::GITHUB_WORD_GAP), word(words::github_week())?, false));
                let flame = self.gfx.text("\u{1F525}", "Segoe UI Emoji", font * 0.92, 400, white)?;
                line.push((gap(design::GITHUB_GROUP_GAP), flame, true));
                line.push((gap(design::GITHUB_FLAME_GAP), number(&activity.streak.to_string())?, false));
                line.push((gap(design::GITHUB_WORD_GAP), word(words::github_streak())?, false));
            }
            Some(State::Failed(_)) => {
                line.push((0.0, number("—")?, false));
                line.push((gap(design::GITHUB_WORD_GAP), word(words::github_week())?, false));
                line.push((gap(design::GITHUB_GROUP_GAP), number("—")?, false));
                line.push((gap(design::GITHUB_WORD_GAP), word(words::github_streak())?, false));
            }
            Some(State::NoKey) => line.push((0.0, word(words::github_key_needed())?, false)),
            Some(State::Rejected) => line.push((0.0, word(words::github_key_refused())?, false)),
            _ => line.push((0.0, word(words::connecting())?, false)),
        }
        Ok(line)
    }

    /// The tile's width narrow and widened: its line of numbers and the room either side.
    fn github_sizes(&self) -> Result<(f32, f32)> {
        if self.github.is_none() {
            return Ok((0.0, 0.0));
        }
        let pad = (design::GITHUB_PAD * self.metrics.scale).round();
        let width = |line: Vec<(f32, Text, bool)>| (line.iter().map(|(before, text, _)| before + text.width).sum::<f32>() + 2.0 * pad).ceil();
        let narrow = width(self.github_line(false)?);
        let wide = if self.github_expandable() { width(self.github_line(true)?).max(narrow) } else { narrow };
        Ok((narrow, wide))
    }

    fn github_tile(&mut self, width: f32) -> Result<(ContainerVisual, ShapeVisual)> {
        self.gfx.growing(self.growth.as_ref().map(|growth| (growth, "p.GitHub")));
        let base = self.tile(width);
        self.gfx.growing(None);
        let (tile, plate) = base?;
        let (_, height) = self.tile_box();
        let parts = self.gfx.compositor.CreateContainerVisual()?;
        parts.SetSize(v2(width, height))?;
        // Nothing in it is ever seen outside the tile, also while it widens or narrows.
        let radius = self.tile_radius();
        self.gfx.growing(self.growth.as_ref().map(|growth| (growth, "p.GitHub")));
        let shape = self.gfx.rounded_geometry(width, height, radius);
        self.gfx.growing(None);
        parts.SetClip(&self.gfx.compositor.CreateGeometricClipWithGeometry(&shape?)?)?;
        tile.Children()?.InsertAtTop(&parts)?;
        self.github_parts = Some(parts);
        self.draw_github()?;
        Ok((tile, plate))
    }

    /// Draws the GitHub tile: the line of numbers, and under it the last days, three to a
    /// column (the oldest top left, today bottom right) in GitHub's greens, as many columns
    /// as fit under the line. Widened under the pointer the line has today too and the grid
    /// more days; the wide contents fade in at the end of the widening as the narrow ones
    /// fade out.
    fn draw_github(&mut self) -> Result<()> {
        use crate::github::State;
        let (Some(container), Some(state)) = (self.github_parts.clone(), self.github.clone()) else { return Ok(()) };
        let m = self.metrics;
        let px = |units: f32| (units * m.scale).round();
        let height = self.tile_box().1;
        let full = self.github_expand_width().max(1.0);
        let children = container.Children()?;
        children.RemoveAll()?;
        let compositor = self.gfx.compositor.clone();
        let font = design::GITHUB_FONT * m.scale;
        let days: Vec<u32> = match &state {
            State::Shown(activity) => activity.weeks.iter().flat_map(|week| week.iter().flatten().copied()).collect(),
            _ => Vec::new(),
        };
        let pad = px(design::GITHUB_PAD);
        let cell = px(design::GITHUB_CELL).max(3.0);
        let gap = (design::GITHUB_CELL_GAP * m.scale).max(1.0).round();
        let grid_height = 3.0 * cell + 2.0 * gap;
        // The line's capitals and the grid, together in the middle of the tile.
        let cap = (font * 0.727).round();
        let block = cap + px(design::GITHUB_LINE_GAP) + grid_height;
        let line_top = ((height - block) / 2.0).round();
        let grid_top = line_top + cap + px(design::GITHUB_LINE_GAP);
        let draw = |into: &ContainerVisual, wide: bool| -> Result<()> {
            // The line.
            let mut x = pad;
            let middle = line_top + cap / 2.0;
            for (before, text, flame) in self.github_line(wide)? {
                x += before;
                let label = self.gfx.label(&text)?;
                let top = if flame { (middle - text.height / 2.0).round() } else { cap_top(middle, font) };
                label.SetOffset(v3(x.round(), top))?;
                into.Children()?.InsertAtTop(&label)?;
                x += text.width;
            }
            // The grid, as wide as the line.
            let room = x - pad;
            let columns = (((room + gap) / (cell + gap)).floor() as usize).max(1);
            let visual = compositor.CreateShapeVisual()?;
            visual.SetSize(v2(columns as f32 * (cell + gap), grid_height))?;
            visual.SetOffset(v3(pad, grid_top))?;
            let shapes = visual.Shapes()?;
            let shown = &days[days.len().saturating_sub(columns * 3)..];
            let most = shown.iter().copied().max().unwrap_or(0).max(1);
            let brushes: Vec<CompositionColorBrush> = std::iter::once(GITHUB_EMPTY).chain(GITHUB_GREENS).map(|colour| compositor.CreateColorBrushWithColor(colour)).collect::<Result<_>>()?;
            // Today in the last square: a short calendar starts its first column lower down.
            let missing = columns * 3 - shown.len();
            for index in 0..columns * 3 {
                let level = match index.checked_sub(missing).and_then(|day| shown.get(day)) {
                    // As GitHub does it: a quarter of the busiest day shown for each step up.
                    Some(&count) if count > 0 => ((count as f32 / most as f32 * 4.0).ceil() as usize).clamp(1, 4),
                    _ => 0,
                };
                let geometry = compositor.CreateRoundedRectangleGeometry()?;
                geometry.SetSize(v2(cell, cell))?;
                geometry.SetCornerRadius(v2(cell * 0.28, cell * 0.28))?;
                geometry.SetOffset(v2((index / 3) as f32 * (cell + gap), (index % 3) as f32 * (cell + gap)))?;
                let shape = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
                shape.SetFillBrush(&brushes[level])?;
                shapes.Append(&shape)?;
            }
            into.Children()?.InsertAtTop(&visual)?;
            Ok(())
        };
        let narrow = compositor.CreateContainerVisual()?;
        narrow.SetSize(v2(self.github_size.1.max(self.github_size.0), height))?;
        children.InsertAtTop(&narrow)?;
        draw(&narrow, false)?;
        if self.github_expandable() {
            self.tie(&narrow, "Opacity", format!("1 - Clamp(p.GitHub / {full:.3} / 0.45, 0, 1)"))?;
            let wide = compositor.CreateContainerVisual()?;
            wide.SetSize(v2(self.github_size.1, height))?;
            children.InsertAtTop(&wide)?;
            self.tie(&wide, "Opacity", format!("Clamp((p.GitHub / {full:.3} - 0.45) / 0.55, 0, 1)"))?;
            draw(&wide, true)?;
        }
        Ok(())
    }

    /// What the GitHub tile's label says.
    fn github_words(&self) -> String {
        use crate::github::State;
        match &self.github {
            Some(State::Shown(activity)) => words::github_label(&activity.login, activity.today),
            Some(State::NoKey) => words::github_key_needed().to_owned(),
            Some(State::Rejected) => words::github_key_refused().to_owned(),
            Some(State::Failed(why)) => format!("GitHub: {why}"),
            _ => words::connecting().to_owned(),
        }
    }

    pub fn system_expanded(&self) -> bool {
        self.system_expanded
    }

    pub fn system(&self) -> Option<&crate::system::Reading> {
        self.system.as_ref()
    }

    /// Tells the system tile the latest readings.
    pub fn set_system(&mut self, reading: Option<crate::system::Reading>) -> Result<()> {
        if reading == self.system {
            return Ok(());
        }
        self.system = reading;
        self.draw_system()
    }

    /// The system tile; what is in it is drawn by `draw_system`.
    fn system_tile(&mut self, width: f32) -> Result<(ContainerVisual, ShapeVisual)> {
        self.gfx.growing(self.growth.as_ref().map(|growth| (growth, "p.System")));
        let base = self.tile(width);
        self.gfx.growing(None);
        let (tile, plate) = base?;
        let (_, height) = self.tile_box();
        let parts = self.gfx.compositor.CreateContainerVisual()?;
        parts.SetSize(v2(width, height))?;
        let radius = self.tile_radius();
        self.gfx.growing(self.growth.as_ref().map(|growth| (growth, "p.System")));
        let shape = self.gfx.rounded_geometry(width, height, radius);
        self.gfx.growing(None);
        parts.SetClip(&self.gfx.compositor.CreateGeometricClipWithGeometry(&shape?)?)?;
        tile.Children()?.InsertAtTop(&parts)?;
        self.system_parts = Some(parts);
        self.draw_system()?;
        Ok((tile, plate))
    }

    /// Draws the readings into the system tile, as on the earlier one: on the left a ring
    /// for the graphics card's temperature (a full turn is 100 °C) with "GPU" and the degrees
    /// in it; then a row each for the processor and the memory, name and percentage.
    /// Widened under the pointer, a bar comes in between each name and its percentage.
    fn draw_system(&mut self) -> Result<()> {
        let Some(container) = self.system_parts.clone() else { return Ok(()) };
        let m = self.metrics;
        let px = |units: f32| (units * m.scale).round();
        let height = self.tile_box().1;
        let width = self.system_width();
        let full = self.system_expand_width().max(1.0);
        let children = container.Children()?;
        children.RemoveAll()?;
        let white = color(0xFF, 0xF5, 0xF5, 0xF7);
        let reading = self.system.clone();
        let middle = height / 2.0;

        // The ring and what is in it.
        let gpu = reading.as_ref().and_then(|reading| reading.gpu);
        let diameter = px(design::SYSTEM_RING);
        let ring_left = px(design::SYSTEM_RING_LEFT);
        let temperature = gpu.unwrap_or(0.0);
        let arc = match temperature {
            t if t >= 90.0 => USAGE_RED,
            t if t >= 75.0 => USAGE_ORANGE,
            _ => USAGE_GREEN,
        };
        let share = (temperature / 100.0).clamp(0.0, 1.0);
        let ring = self.gfx.ring(diameter, px(design::SYSTEM_RING_STROKE), share, color(0x24, 0xFF, 0xFF, 0xFF), arc)?;
        ring.SetOffset(v3(ring_left, ((height - diameter) / 2.0).round()))?;
        children.InsertAtTop(&ring)?;
        let centre = ring_left + diameter / 2.0;
        let small = design::SYSTEM_GPU_FONT * m.scale;
        let label = self.gfx.text("GPU", crate::gfx::UI_FONT, small, 500, SECONDARY_TEXT)?;
        let sprite = self.gfx.label(&label)?;
        sprite.SetOffset(v3((centre - label.width / 2.0).round(), cap_top(middle - px(design::SYSTEM_GPU_RISE), small)))?;
        children.InsertAtTop(&sprite)?;
        let degrees = gpu.map_or("—".to_owned(), |gpu| format!("{}°", gpu.round() as i32));
        let big = design::SYSTEM_TEMP_FONT * m.scale;
        let text = self.gfx.text(&degrees, crate::gfx::UI_FONT, big, 700, white)?;
        let sprite = self.gfx.label(&text)?;
        sprite.SetOffset(v3((centre - text.width / 2.0).round(), cap_top(middle + px(design::SYSTEM_TEMP_DROP), big)))?;
        children.InsertAtTop(&sprite)?;

        // The rows; the bars fade in as the tile widens, the percentages ride its end.
        let bars = self.gfx.compositor.CreateContainerVisual()?;
        bars.SetSize(v2(width + full, height))?;
        children.InsertAtTop(&bars)?;
        self.tie(&bars, "Opacity", format!("Clamp((p.System / {full:.3} - 0.25) / 0.75, 0, 1)"))?;
        let font = design::CLAUDE_FONT * m.scale;
        let step = px(design::SYSTEM_ROWS);
        let rows = [("CPU", reading.as_ref().map(|reading| reading.cpu)), ("RAM", reading.as_ref().map(|reading| reading.ram))];
        for (row, (name, value)) in rows.into_iter().enumerate() {
            let middle = middle + (row as f32 - 0.5) * step;
            let text = self.gfx.text(name, crate::gfx::UI_FONT, font, 500, white)?;
            let sprite = self.gfx.label(&text)?;
            sprite.SetOffset(v3(px(design::SYSTEM_TEXT), cap_top(middle, font)))?;
            children.InsertAtTop(&sprite)?;
            self.meter(&bars, px(design::SYSTEM_BAR_LEFT), middle, px(design::SYSTEM_BAR), value, SYSTEM_BLUE)?;
            // Written as on the earlier tile: "54%".
            let shown = value.map_or("—".to_owned(), |value| format!("{}%", value.round() as i32));
            let text = self.gfx.text(&shown, crate::gfx::UI_FONT, font, 600, white)?;
            let sprite = self.gfx.label(&text)?;
            let (left, top) = ((width - px(design::SYSTEM_END) - text.width).round(), cap_top(middle, font));
            sprite.SetOffset(v3(left, top))?;
            self.tie(&sprite, "Offset", format!("Vector3({left:.3} + p.System, {top:.3}, 0)"))?;
            children.InsertAtTop(&sprite)?;
        }
        Ok(())
    }

    /// What the system tile's label says: the card's temperature, the processor, and the
    /// memory in gigabytes.
    fn system_words(&self) -> String {
        match &self.system {
            Some(reading) => words::system(reading.gpu, &reading.gpu_name, reading.cpu, reading.ram_used, reading.ram_total),
            None => String::new(),
        }
    }

    /// How wide the Claude usage tile is.
    fn claude_width(&self) -> f32 {
        (design::CLAUDE_TILE * self.metrics.scale).round()
    }

    /// How much wider the Claude tile gets under the pointer: back to the earlier tile's
    /// width, with the week's row.
    fn claude_expand_width(&self) -> f32 {
        (design::CLAUDE_WIDE * self.metrics.scale).round() - self.claude_width()
    }

    /// Whether the Claude tile has more to show under the pointer: only with the usage.
    fn claude_expandable(&self) -> bool {
        matches!(self.claude, Some(crate::claude::State::Shown(_)))
    }

    /// Turns the Claude usage tile on (with what it shows) or off (`None`).
    pub fn set_claude(&mut self, state: Option<crate::claude::State>) -> Result<()> {
        let was_on = self.claude.is_some();
        if state == self.claude {
            return Ok(());
        }
        self.claude = state;
        if was_on != self.claude.is_some() {
            // The bar has a tile more or less.
            let entries = self.entries();
            return self.build(entries);
        }
        if !self.claude_expandable() {
            self.expand(Grow::Claude, false);
        }
        self.draw_claude()
    }

    pub fn claude(&self) -> Option<crate::claude::State> {
        self.claude
    }

    /// A minute went by: the time left on the Claude tile moves on.
    pub fn claude_tick(&mut self) -> Result<()> {
        if self.claude_expandable() {
            self.draw_claude()?;
        }
        Ok(())
    }

    /// The Claude usage tile; what is in it is drawn by `draw_claude`.
    fn claude_tile(&mut self, width: f32) -> Result<(ContainerVisual, ShapeVisual)> {
        // Its background widens with the pointer on it.
        self.gfx.growing(self.growth.as_ref().map(|growth| (growth, "p.Claude")));
        let base = self.tile(width);
        self.gfx.growing(None);
        let (tile, plate) = base?;
        let (_, height) = self.tile_box();
        let parts = self.gfx.compositor.CreateContainerVisual()?;
        parts.SetSize(v2(width, height))?;
        // Nothing in it is ever seen outside the tile, also while it widens or narrows.
        let radius = self.tile_radius();
        self.gfx.growing(self.growth.as_ref().map(|growth| (growth, "p.Claude")));
        let shape = self.gfx.rounded_geometry(width, height, radius);
        self.gfx.growing(None);
        parts.SetClip(&self.gfx.compositor.CreateGeometricClipWithGeometry(&shape?)?)?;
        tile.Children()?.InsertAtTop(&parts)?;
        self.claude_parts = Some(parts);
        self.draw_claude()?;
        Ok((tile, plate))
    }

    /// Draws the Claude usage into its tile. Narrow: Claude's icon, the session's name and
    /// time left over its bar and percentage. Widened under the pointer: the earlier tile's
    /// two rows, the session and the week (name, bar, percentage), which fade in at the end
    /// of the widening as the narrow ones fade out. When the usage cannot be shown the
    /// narrow rows keep a dash; when Claude Code has to be opened (or while asking again
    /// after a click), a short note takes their place.
    fn draw_claude(&mut self) -> Result<()> {
        use crate::claude::State;
        let (Some(container), Some(state)) = (self.claude_parts.clone(), self.claude) else { return Ok(()) };
        let m = self.metrics;
        let px = |units: f32| (units * m.scale).round();
        let height = self.tile_box().1;
        let width = self.claude_width();
        let full = self.claude_expand_width().max(1.0);
        let children = container.Children()?;
        children.RemoveAll()?;
        let compositor = self.gfx.compositor.clone();

        let size = px(design::CLAUDE_ICON);
        let brush = self.claude_icon.clone().and_then(|file| {
            let pixels = icons::load(&file, size as u32)?;
            self.gfx.bitmap_brush(&pixels, size as u32, size as u32).ok()
        });
        let icon: windows::UI::Composition::Visual = match brush {
            Some(brush) => {
                let sprite = compositor.CreateSpriteVisual()?;
                sprite.SetSize(v2(size, size))?;
                sprite.SetBrush(&brush)?;
                sprite.cast()?
            }
            None => self.gfx.rounded_rect(size, size, (size * 0.24).round(), CLAUDE_ORANGE)?.cast()?,
        };
        icon.SetOffset(v3(px(design::CLAUDE_PAD), ((height - size) / 2.0).round()))?;
        children.InsertAtTop(&icon)?;

        let (font, small) = (design::CLAUDE_FONT * m.scale, design::CLAUDE_SMALL * m.scale);
        let white = color(0xFF, 0xF5, 0xF5, 0xF7);
        let note = match state {
            State::Expired | State::SignedOut => Some(words::open_claude_code()),
            State::Connecting => Some(words::connecting()),
            _ => None,
        };
        if let Some(note) = note {
            let room = width - px(design::CLAUDE_TEXT) - px(design::CLAUDE_PAD);
            let text = self.gfx.text_within(note, crate::gfx::UI_FONT, small, 400, SECONDARY_TEXT, Some(room))?;
            let label = self.gfx.label(&text)?;
            label.SetOffset(v3(px(design::CLAUDE_TEXT), cap_top(height / 2.0, small)))?;
            children.InsertAtTop(&label)?;
            return Ok(());
        }
        let usage = match state {
            State::Shown(usage) => Some(usage),
            _ => None,
        };
        let step = px(design::CLAUDE_ROWS);
        let (upper, lower) = (height / 2.0 - step / 2.0, height / 2.0 + step / 2.0);
        let percent = |limit: Option<crate::claude::Limit>| match limit {
            Some(limit) => words::percent(limit.used.round() as u32),
            None => "—".to_owned(),
        };

        // Narrow: the session only.
        let narrow = compositor.CreateContainerVisual()?;
        narrow.SetSize(v2(width + full, height))?;
        children.InsertAtTop(&narrow)?;
        self.tie(&narrow, "Opacity", format!("1 - Clamp(p.Claude / {full:.3} / 0.45, 0, 1)"))?;
        let session = usage.map(|usage| usage.session);
        self.claude_text(&narrow, words::session(), font, 500, white, upper, None)?;
        if let Some(resets) = session.and_then(|limit| limit.resets) {
            let left = words::time_left(resets - crate::claude::now_seconds());
            self.claude_text(&narrow, &left, small, 400, SECONDARY_TEXT, upper, Some(width))?;
        }
        self.meter(&narrow, px(design::CLAUDE_TEXT), lower, px(design::CLAUDE_NARROW_BAR), session.map(|limit| limit.used), USAGE_GREEN)?;
        self.claude_text(&narrow, &percent(session), font, 600, white, lower, Some(width))?;

        // Widened: both rows, as on the earlier tile.
        if let Some(usage) = usage {
            let wide = compositor.CreateContainerVisual()?;
            wide.SetSize(v2(width + full, height))?;
            children.InsertAtTop(&wide)?;
            self.tie(&wide, "Opacity", format!("Clamp((p.Claude / {full:.3} - 0.45) / 0.55, 0, 1)"))?;
            for (name, limit, middle) in [(words::session(), usage.session, upper), (words::weekly(), usage.weekly, lower)] {
                self.claude_text(&wide, name, font, 500, white, middle, None)?;
                self.meter(&wide, px(design::CLAUDE_BAR_LEFT), middle, px(design::CLAUDE_BAR), Some(limit.used), USAGE_GREEN)?;
                self.claude_text(&wide, &percent(Some(limit)), font, 600, white, middle, Some(width))?;
            }
        }
        Ok(())
    }

    /// A line of the Claude tile with its capitals' middle at `middle`: from the text
    /// column, or (with the tile's narrow width) ending at the tile's end, which moves as
    /// the tile widens.
    fn claude_text(&self, into: &ContainerVisual, text: &str, size: f32, weight: i32, colour: windows::UI::Color, middle: f32, ending: Option<f32>) -> Result<()> {
        let px = |units: f32| (units * self.metrics.scale).round();
        let text = self.gfx.text(text, crate::gfx::UI_FONT, size, weight, colour)?;
        let label = self.gfx.label(&text)?;
        let top = cap_top(middle, size);
        match ending {
            None => label.SetOffset(v3(px(design::CLAUDE_TEXT), top))?,
            Some(width) => {
                let left = (width - px(design::CLAUDE_END) - text.width).round();
                label.SetOffset(v3(left, top))?;
                self.tie(&label, "Offset", format!("Vector3({left:.3} + p.Claude, {top:.3}, 0)"))?;
            }
        }
        into.Children()?.InsertAtTop(&label)?;
        Ok(())
    }

    /// A bar: a faint track, filled as far as `value` (0 to 100) goes, in `colour` (orange
    /// from 75, red from 90), rounded at the ends.
    fn meter(&self, into: &ContainerVisual, left: f32, middle: f32, length: f32, value: Option<f32>, colour: windows::UI::Color) -> Result<()> {
        let thickness = (design::CLAUDE_BAR_HEIGHT * self.metrics.scale).round();
        let top = (middle - thickness / 2.0).round();
        let children = into.Children()?;
        let track = self.gfx.rounded_rect(length, thickness, thickness / 2.0, color(0x26, 0xFF, 0xFF, 0xFF))?;
        track.SetOffset(v3(left, top))?;
        children.InsertAtTop(&track)?;
        if let Some(value) = value.filter(|value| *value > 0.0) {
            let colour = match value {
                value if value >= 90.0 => USAGE_RED,
                value if value >= 75.0 => USAGE_ORANGE,
                _ => colour,
            };
            // Rounded at its end, and kept inside the track's rounded shape.
            let filled = (length * value.min(100.0) / 100.0).max(1.0);
            let fill = self.gfx.rounded_rect(filled, thickness, (thickness / 2.0).min(filled / 2.0), colour)?;
            fill.SetOffset(v3(left, top))?;
            let shape = self.gfx.rounded_geometry(length, thickness, thickness / 2.0)?;
            fill.SetClip(&self.gfx.compositor.CreateGeometricClipWithGeometry(&shape)?)?;
            children.InsertAtTop(&fill)?;
        }
        Ok(())
    }

    /// What the Claude tile's label says: when the limits start afresh, or why there are
    /// no numbers.
    fn claude_words(&self) -> String {
        use crate::claude::{Failure, State};
        match self.claude {
            None => String::new(),
            Some(State::Waiting | State::Connecting) => words::connecting().to_owned(),
            Some(State::Shown(usage)) => {
                let now = crate::claude::now_seconds();
                let left = |resets: Option<i64>| resets.map(|resets| words::time_left(resets - now));
                words::claude_resets(left(usage.session.resets), left(usage.weekly.resets))
            }
            Some(State::Expired) => words::claude_expired().to_owned(),
            Some(State::SignedOut) => words::claude_signed_out().to_owned(),
            Some(State::Failed(Failure::Offline)) => words::claude_offline().to_owned(),
            Some(State::Failed(Failure::Busy)) => words::claude_busy().to_owned(),
            Some(State::Failed(Failure::Refused(status))) => words::claude_refused(status),
            Some(State::Failed(Failure::Unreadable)) => words::claude_unreadable().to_owned(),
        }
    }

    /// The media tile; what is in it is drawn by `draw_media`.
    fn media_tile(&mut self, width: f32) -> Result<(ContainerVisual, ShapeVisual)> {
        // Its background widens with the pointer on it; what is in it is placed by
        // `draw_media`.
        self.gfx.growing(self.growth.as_ref().map(|growth| (growth, "p.Media")));
        let base = self.tile(width);
        self.gfx.growing(None);
        let (tile, plate) = base?;
        let parts = self.gfx.compositor.CreateContainerVisual()?;
        let (_, height) = self.tile_box();
        parts.SetSize(v2(width, height))?;
        // Nothing in it is ever seen outside the tile, also while it widens or narrows.
        let radius = self.tile_radius();
        self.gfx.growing(self.growth.as_ref().map(|growth| (growth, "p.Media")));
        let shape = self.gfx.rounded_geometry(width, height, radius);
        self.gfx.growing(None);
        parts.SetClip(&self.gfx.compositor.CreateGeometricClipWithGeometry(&shape?)?)?;
        tile.Children()?.InsertAtTop(&parts)?;
        self.media_parts = Some(parts);
        self.draw_media()?;
        Ok((tile, plate))
    }

    /// Draws what is playing into the media tile: the cover, the title and the artist, the
    /// buttons, and along the bottom how far the track has got (moving on its own while it
    /// plays). With nothing playing: an empty cover and the play button only.
    fn draw_media(&mut self) -> Result<()> {
        let Some(container) = self.media_parts.clone() else { return Ok(()) };
        let m = self.metrics;
        let px = |units: f32| (units * m.scale).round();
        let (_, height) = self.tile_box();
        let width = px(design::MEDIA_TILE);
        let children = container.Children()?;
        children.RemoveAll()?;
        let compositor = self.gfx.compositor.clone();
        let now = self.media.clone();
        self.media_sources = None;
        self.media_arrow = None;

        // The cover, round-cornered.
        let inset = px(design::MEDIA_INSET);
        // Clear of the progress line along the bottom.
        let bar = px(design::MEDIA_BAR).max(2.0);
        let side = height - bar - 1.0 - px(design::MEDIA_COVER_GAP) - inset;
        let corner = px(design::MEDIA_COVER_CORNER);
        match now.as_ref().and_then(|now| now.cover.as_ref()) {
            Some(pixels) => {
                let sprite = compositor.CreateSpriteVisual()?;
                sprite.SetSize(v2(side, side))?;
                sprite.SetBrush(&self.gfx.bitmap_brush(pixels, crate::media::COVER, crate::media::COVER)?)?;
                sprite.SetOffset(v3(inset, inset))?;
                sprite.SetClip(&compositor.CreateGeometricClipWithGeometry(&self.gfx.rounded_geometry(side, side, corner)?)?)?;
                children.InsertAtTop(&sprite)?;
            }
            // No picture (nothing playing, or an app that gives none): a small empty tile in
            // the tiles' own style, darker, with their edge.
            None => {
                let slot = compositor.CreateContainerVisual()?;
                slot.SetSize(v2(side, side))?;
                slot.SetOffset(v3(inset, inset))?;
                slot.Children()?.InsertAtTop(&self.gfx.rounded_rect(side, side, corner, COVER_SHADE)?)?;
                slot.Children()?.InsertAtTop(&self.gfx.edge_line(side, side, corner, &[(0.0, 0x4A), (0.3, 0x26), (0.7, 0x26), (1.0, 0x32)])?)?;
                children.InsertAtTop(&slot)?;
            }
        }

        // The buttons, from the end: next, play or pause in its circle, previous. With
        // nothing playing only the circle, where the earlier tile had it.
        // Narrow, only play or pause in its circle, where the earlier tile had it. Widened
        // under the pointer, previous and next fade in on either side and the circle moves
        // over between them.
        let (circle, skip, end) = (px(design::MEDIA_BUTTON), px(design::MEDIA_SKIP), px(design::MEDIA_END));
        let full = self.media_expand_width();
        let white = color(0xFF, 0xF5, 0xF5, 0xF7);
        let circle_left = width - end - circle;
        let middle = ((height - circle) / 2.0).round();
        let group = compositor.CreateContainerVisual()?;
        group.SetSize(v2(circle, circle))?;
        self.tie(&group, "Offset", format!("Vector3({circle_left:.3} + p.Media / 2, {middle:.3}, 0)"))?;
        children.InsertAtTop(&group)?;
        // As on the earlier tile: a faint circle with nothing to play, a clear one (22%
        // white, measured) while there is.
        let ring = if now.is_some() { 0x38 } else { 0x18 };
        group.Children()?.InsertAtTop(&self.gfx.rounded_rect(circle, circle, circle / 2.0, color(ring, 0xFF, 0xFF, 0xFF))?)?;
        let sign = |code: char, size: f32, centre: f32| -> Result<windows::UI::Composition::SpriteVisual> {
            let text = self.gfx.text(&code.to_string(), "Segoe Fluent Icons", size, 400, white)?;
            let label = self.gfx.label(&text)?;
            label.SetOffset(v3((centre - text.width / 2.0).round(), ((height - text.height) / 2.0).round()))?;
            Ok(label)
        };
        let playing = now.as_ref().is_some_and(|now| now.playing);
        // The solid signs, as on the earlier tile: play, pause, previous, next.
        let play = sign(if playing { '\u{F8AE}' } else { '\u{F5B0}' }, px(12.0), circle / 2.0)?;
        play.SetOffset(v3(play.Offset()?.X, play.Offset()?.Y - middle))?;
        play.SetOpacity(if now.is_some() { 1.0 } else { 0.4 })?;
        group.Children()?.InsertAtTop(&play)?;
        if let Some(now) = &now {
            // They show only in the last part of the widening and are gone early in the
            // narrowing; next rides on the tile's moving end, so it never leaves the tile.
            for (code, centre, can, follows_end) in [
                ('\u{F8AC}', circle_left + skip / 2.0, now.can_previous, false),
                ('\u{F8AD}', circle_left + skip + circle + skip / 2.0, now.can_next, true),
            ] {
                let label = sign(code, px(10.0), centre)?;
                let strength = if can { 0.9 } else { 0.35 };
                label.SetOpacity(0.0)?;
                self.tie(&label, "Opacity", format!("{strength:.3} * Clamp((p.Media / {full:.3} - 0.45) / 0.55, 0, 1)"))?;
                if follows_end {
                    let place = label.Offset()?;
                    self.tie(&label, "Offset", format!("Vector3({:.3} + p.Media - {full:.3}, {:.3}, 0)", place.X, place.Y))?;
                }
                children.InsertAtTop(&label)?;
            }
            let words_end = circle_left;

            // With more than one app playing: the arrow for choosing, beside the cover.
            let mut left = inset + side + px(design::MEDIA_TEXT_GAP);
            self.media_sources = None;
            if now.sources.len() >= 2 {
                let stroke = px(design::MEDIA_SOURCES_STROKE).max(1.0);
                let arrow = self.gfx.chevron_glyph(px(design::MEDIA_SOURCES_WIDTH), px(design::MEDIA_SOURCES_HEIGHT), stroke, color(0xCC, 0xFF, 0xFF, 0xFF))?;
                let size = arrow.Size()?;
                let x = inset + side + px(design::MEDIA_SOURCES_GAP);
                let y = (inset + side / 2.0 - size.Y / 2.0).round();
                // A faint plate under it while the pointer is on it, so it reads as a button.
                let (plate_width, plate_height) = (size.X + px(6.4), px(19.2));
                let plate = self.gfx.rounded_rect(plate_width, plate_height, px(4.8), color(0x24, 0xFF, 0xFF, 0xFF))?;
                plate.SetOffset(v3((x + size.X / 2.0 - plate_width / 2.0).round(), (y + size.Y / 2.0 - plate_height / 2.0).round()))?;
                plate.SetOpacity(if self.sources_hot { 1.0 } else { 0.0 })?;
                children.InsertAtTop(&plate)?;
                arrow.SetOffset(v3(x, y))?;
                // It turns about its own middle to point down while the list is up.
                arrow.SetCenterPoint(windows_numerics::Vector3 { X: size.X / 2.0, Y: size.Y / 2.0, Z: 0.0 })?;
                arrow.SetRotationAngleInDegrees(if self.sources_open { 180.0 } else { 0.0 })?;
                children.InsertAtTop(&arrow)?;
                self.media_arrow = Some((arrow, plate));
                left = x + size.X + px(design::MEDIA_SOURCES_TEXT_GAP);
                self.media_sources = Some((inset + side, left));
            }

            // The title over the artist, side by side with the cover.
            let room = (words_end - left - px(4.0)).max(0.0);
            let title = self.gfx.text_within(&now.title, crate::gfx::UI_FONT, px(12.5), 600, white, Some(room))?;
            let artist = self.gfx.text_within(&now.artist, crate::gfx::UI_FONT, px(11.0), 400, crate::gfx::QUIET_TEXT, Some(room))?;
            let overlap = px(2.0);
            let block = if now.artist.is_empty() { title.height } else { title.height + artist.height - overlap };
            // Level with the middle of the cover.
            let first = (inset + side / 2.0 - block / 2.0).round();
            let label = self.gfx.label(&title)?;
            label.SetOffset(v3(left, first))?;
            children.InsertAtTop(&label)?;
            if !now.artist.is_empty() {
                let label = self.gfx.label(&artist)?;
                label.SetOffset(v3(left, first + title.height - overlap))?;
                children.InsertAtTop(&label)?;
            }

            // How far the track has got: a pink line along the bottom with a round end, cut
            // by the tile's own round corners at the start, as on the earlier tile.
            if now.length > 0.0 {
                let radius = self.tile_radius();
                let line = compositor.CreateShapeVisual()?;
                line.SetSize(v2(width, height))?;
                // Stretched along with the tile when it widens; a pixel thinner while the tile
                // is narrow, its full thickness under the pointer (kept on its lower edge).
                let thin = ((bar - 1.0) / bar).clamp(0.5, 1.0);
                line.SetCenterPoint(windows_numerics::Vector3 { X: 0.0, Y: height - 1.0, Z: 0.0 })?;
                self.tie(
                    &line,
                    "Scale",
                    format!("Vector3(({width:.3} + p.Media) / {width:.3}, {thin:.4} + (1 - {thin:.4}) * p.Media / {full:.3}, 1)"),
                )?;
                line.SetClip(&compositor.CreateGeometricClipWithGeometry(&self.gfx.rounded_geometry(width, height, radius)?)?)?;
                let fraction = (crate::media::expected(now) / now.length).clamp(0.0, 1.0) as f32;
                let geometry = self.gfx.rounded_geometry((width * fraction).max(bar), bar, bar / 2.0)?;
                geometry.SetOffset(v2(0.0, height - bar - 1.0))?;
                let shape = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
                let (a, r, g, b) = self.look.media_line;
                shape.SetFillBrush(&compositor.CreateColorBrushWithColor(color(a, r, g, b))?)?;
                line.Shapes()?.Append(&shape)?;
                let left_to_play = now.length - crate::media::expected(now);
                if now.playing && left_to_play > 0.05 {
                    let motion = compositor.CreateVector2KeyFrameAnimation()?;
                    motion.InsertKeyFrame(0.0, v2((width * fraction).max(bar), bar))?;
                    motion.InsertKeyFrameWithEasingFunction(1.0, v2(width, bar), &compositor.CreateLinearEasingFunction()?)?;
                    motion.SetDuration(Duration::from_secs_f64(left_to_play).into())?;
                    geometry.StartAnimation(&HSTRING::from("Size"), &motion)?;
                }
                children.InsertAtTop(&line)?;
            }
        } else {
            // Nothing playing: a quiet word beside the empty cover, so the tile does not look
            // unfinished. The play button resumes whatever played last.
            let left = inset + side + px(design::MEDIA_TEXT_GAP);
            let size = 12.5 * m.scale;
            let text = self.gfx.text_within(words::not_playing(), crate::gfx::UI_FONT, size, 500, SECONDARY_TEXT, Some((circle_left - left - px(4.0)).max(0.0)))?;
            let label = self.gfx.label(&text)?;
            label.SetOffset(v3(left, cap_top(inset + side / 2.0, size)))?;
            children.InsertAtTop(&label)?;
        }
        self.media_buttons = vec![(MediaPart::PlayPause, circle_left, circle_left + circle)];
        Ok(())
    }

    /// How much wider the media tile gets under the pointer: room for previous and next.
    fn media_expand_width(&self) -> f32 {
        2.0 * (design::MEDIA_SKIP * self.metrics.scale).round()
    }

    /// Ties a property of `object` to the bar's growth with a compositor expression in which
    /// `p.Media` and `p.Claude` are how much wider the media tile and the Claude tile are
    /// just now.
    fn tie(&self, object: &impl Interface, property: &str, expression: String) -> Result<()> {
        let Some(growth) = &self.growth else { return Ok(()) };
        let object: windows::UI::Composition::CompositionObject = object.cast()?;
        let tie = self.gfx.compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(expression))?;
        tie.SetReferenceParameter(&HSTRING::from("p"), growth)?;
        object.StartAnimation(&HSTRING::from(property), &tie)
    }

    pub fn media_expanded(&self) -> bool {
        self.media_expanded
    }

    pub fn claude_expanded(&self) -> bool {
        self.claude_expanded
    }

    /// Whether a tile widens under the pointer.
    pub fn expanded(&self, which: Grow) -> bool {
        match which {
            Grow::Media => self.media_expanded,
            Grow::Claude => self.claude_expanded,
            Grow::System => self.system_expanded,
            Grow::GitHub => self.github_expanded,
        }
    }

    /// Widens the media tile (or narrows it back), the bar with it. Only while something
    /// plays. Returns whether anything changed.
    pub fn expand_media(&mut self, expand: bool) -> bool {
        self.expand(Grow::Media, expand)
    }

    /// Widens a tile under the pointer (or narrows it back), the bar with it: the media tile
    /// only while something plays, the Claude tile only while it has the usage to show.
    /// Returns whether anything changed.
    pub fn expand(&mut self, which: Grow, expand: bool) -> bool {
        let (target, allowed, expanded, current, full) = match which {
            Grow::Media => (Target::Media, self.media.is_some(), self.media_expanded, self.media_extra, self.media_expand_width()),
            Grow::Claude => (Target::Claude, self.claude_expandable(), self.claude_expanded, self.claude_extra, self.claude_expand_width()),
            Grow::System => (Target::System, true, self.system_expanded, self.system_extra, self.system_expand_width()),
            Grow::GitHub => (Target::GitHub, self.github_expandable(), self.github_expanded, self.github_extra, self.github_expand_width()),
        };
        let expand = expand && allowed && !self.still();
        if expand == expanded {
            return false;
        }
        let Some(growth) = self.growth.clone() else { return false };
        let Some(tile_left) = self.cells.iter().find(|cell| cell.target == target).map(|cell| cell.left) else { return false };
        let to = if expand { full } else { 0.0 };
        let delta = to - current;
        // Where things are from now on, for the pointer; the eye follows in a moment. The
        // bar stays centred: what is left of the tile moves left by half, what is right of
        // it moves right by half.
        for cell in &mut self.cells {
            if cell.target == target {
                cell.left -= delta / 2.0;
                cell.width += delta;
            } else if cell.left < tile_left {
                cell.left -= delta / 2.0;
            } else {
                cell.left += delta / 2.0;
            }
        }
        self.pill_left -= delta / 2.0;
        self.extra += delta;
        let property = match which {
            Grow::Media => {
                self.media_extra = to;
                self.media_expanded = expand;
                "Media"
            }
            Grow::Claude => {
                self.claude_extra = to;
                self.claude_expanded = expand;
                "Claude"
            }
            Grow::System => {
                self.system_extra = to;
                self.system_expanded = expand;
                "System"
            }
            Grow::GitHub => {
                self.github_extra = to;
                self.github_expanded = expand;
                "GitHub"
            }
        };
        let compositor = &self.gfx.compositor;
        let motion = compositor.CreateScalarKeyFrameAnimation().and_then(|motion| {
            let ease = compositor.CreateCubicBezierEasingFunction(v2(0.2, 0.8), v2(0.2, 1.0))?;
            motion.InsertKeyFrameWithEasingFunction(1.0, to, &ease)?;
            motion.SetDuration(self.timing(MEDIA_MOTION))?;
            Ok(motion)
        });
        if let Ok(motion) = motion {
            let _ = growth.StartAnimation(&HSTRING::from(property), &motion);
        }
        true
    }

    /// Tells the media tile what is playing now.
    pub fn set_media(&mut self, now: Option<crate::media::Now>) -> Result<()> {
        if now.is_none() {
            self.expand_media(false);
        }
        self.media = now;
        // Something plays again: the tile comes back at once.
        if self.media.is_some() && self.media_away {
            return self.set_media_away(false);
        }
        self.draw_media()
    }

    /// Takes the media tile off the bar (nothing has played for a while and the user wants
    /// it gone then), or puts it back.
    pub fn set_media_away(&mut self, away: bool) -> Result<()> {
        let away = away && self.look.media_idle_hide && self.media.is_none();
        if away == self.media_away {
            return Ok(());
        }
        self.media_away = away;
        if self.cells.is_empty() {
            return Ok(());
        }
        let entries = self.entries();
        self.build(entries)
    }

    pub fn media_away(&self) -> bool {
        self.media_away
    }

    pub fn media(&self) -> Option<&crate::media::Now> {
        self.media.as_ref()
    }

    /// The middle of the arrow for choosing the app, in window pixels, when it shows.
    pub fn media_sources_at(&self) -> Option<i32> {
        let cell = self.cells.iter().find(|cell| cell.target == Target::Media)?;
        self.media_sources.map(|(from, to)| (cell.left + (from + to) / 2.0).round() as i32)
    }

    /// Which part of the media tile is at `x` (window pixels from the left).
    pub fn media_part(&self, x: i32) -> MediaPart {
        let Some(cell) = self.cells.iter().find(|cell| cell.target == Target::Media) else { return MediaPart::Source };
        let x = x as f32 - cell.left;
        // Widening moves the arrow left by half the growth, out from under a pointer that
        // was on it: where it was still counts as the arrow.
        let reach = if self.media_expanded { self.media_extra / 2.0 } else { 0.0 };
        if self.media_sources.is_some_and(|(from, to)| x >= from && x < to + reach) {
            return MediaPart::Sources;
        }
        let mut buttons = self.media_buttons.clone();
        if self.media_expanded {
            // Widened: previous where the circle was, the circle one step over, next after it.
            let skip = (design::MEDIA_SKIP * self.metrics.scale).round();
            if let Some((_, from, to)) = buttons.first().copied() {
                buttons = vec![
                    (MediaPart::Previous, from, from + skip),
                    (MediaPart::PlayPause, from + skip, to + skip),
                    (MediaPart::Next, to + skip, to + 2.0 * skip),
                ];
            }
        }
        buttons
            .iter()
            .find(|(_, from, to)| x >= *from && x < *to)
            .map(|(part, _, _)| *part)
            .unwrap_or(MediaPart::Source)
    }

    /// The date and time tile: its visual and the plate shown while the pointer is on it.
    fn clock_tile(&mut self, face: &crate::clock::Face, width: f32) -> Result<(ContainerVisual, ShapeVisual)> {
        let (tile, plate) = self.tile(width)?;
        let children = tile.Children()?;
        let texts = self.clock_texts(face)?;
        let places = self.clock_places(&texts, width);
        let mut sprites = Vec::new();
        for (text, (left, top)) in texts.iter().zip(places) {
            let sprite = self.gfx.label(text)?;
            sprite.SetOffset(v3(left, top))?;
            children.InsertAtTop(&sprite)?;
            sprites.push(sprite);
        }
        let mut sprites = sprites.into_iter();
        if let (Some(day), Some(date), Some(time)) = (sprites.next(), sprites.next(), sprites.next()) {
            self.clock = Some(ClockParts { face: face.clone(), width, day, date, time });
        }
        Ok((tile, plate))
    }

    /// Brings the date and time up to date. Returns whether anything changed.
    pub fn tick(&mut self) -> Result<bool> {
        let face = crate::clock::now();
        let Some(parts) = &self.clock else { return Ok(false) };
        if parts.face == face {
            return Ok(false);
        }
        // A tile that has to change width means a new layout of the bar; not in the middle
        // of a drag, though: the next minute will do.
        if self.clock_width(&face)? != parts.width {
            if self.drag.is_some() {
                return Ok(false);
            }
            let entries = self.entries();
            self.build(entries)?;
            return Ok(true);
        }
        let texts = self.clock_texts(&face)?;
        let places = self.clock_places(&texts, parts.width);
        for ((text, (left, top)), sprite) in texts.iter().zip(places).zip([&parts.day, &parts.date, &parts.time]) {
            sprite.SetBrush(&text.brush)?;
            sprite.SetSize(v2(text.width, text.height))?;
            sprite.SetOffset(v3(left, top))?;
        }
        if let Some(parts) = &mut self.clock {
            parts.face = face;
        }
        Ok(true)
    }

    /// What the date and time tile says, for the test program.
    pub fn clock_face(&self) -> Option<crate::clock::Face> {
        self.clock.as_ref().map(|parts| parts.face.clone())
    }

    /// A cell's left edge inside the pill.
    fn slot(&self, index: usize) -> f32 {
        // After Start and Search comes the media tile.
        let lead = if index >= 2 { self.lead } else { 0.0 };
        self.metrics.inset + index as f32 * (self.metrics.cell + self.metrics.gap) + lead
    }

    fn slide(&self, visual: &ContainerVisual, left: f32, milliseconds: u64) -> Result<()> {
        let animation = self.gfx.compositor.CreateVector3KeyFrameAnimation()?;
        animation.InsertKeyFrame(1.0, v3(left, self.metrics.inset))?;
        animation.SetDuration(self.timing(Duration::from_millis(milliseconds)))?;
        visual.StartAnimation(&HSTRING::from("Offset"), &animation)
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Starts dragging the cell at `index` if it is an app, pinned or not (it moves among
    /// the apps, as on the Windows taskbar). `pointer` is where the button went down
    /// (window pixels from the left).
    pub fn drag_begin(&mut self, index: usize, pointer: i32) -> bool {
        let pinned = |cell: &Cell| matches!(&cell.target, Target::App(_));
        let Some(cell) = self.cells.get(index).filter(|cell| pinned(cell)) else {
            return false;
        };
        let (Some(first), Some(last)) = (self.cells.iter().position(pinned), self.cells.iter().rposition(pinned)) else {
            return false;
        };
        // Above its neighbours while it moves.
        if let Some(right) = &self.right {
            if let Ok(children) = right.Children() {
                let _ = children.Remove(&cell.visual);
                let _ = children.InsertAtTop(&cell.visual);
            }
        }
        let grab = pointer as f32 - cell.left;
        let left = cell.left - self.apps_origin();
        self.drag = Some(Drag { index, grab, first, last, over: None, armed: false, left });
        self.hide_tip();
        true
    }

    /// The pointer moved during a drag: the cell follows it, and the others make room.
    pub fn drag_move(&mut self, pointer: i32) {
        let Some(drag) = &self.drag else { return };
        let (mut from, grab, first, last) = (drag.index, drag.grab, drag.first, drag.last);
        let gap = self.metrics.gap;
        // The apps hang from the layer that moves with the tiles that widen left of them.
        let origin = self.apps_origin();
        let width = self.cells[from].width;
        let start = self.home(first);
        let end = self.home(last) + self.cells[last].width;
        // An app may go a little past the first and last places, far enough to pass the app
        // at the end (it passes only beyond the other's middle).
        let can_group = matches!(&self.cells[from].target, Target::App(entry) if entry.group.is_none());
        let slack = if can_group { 0.4 * width + 1.0 } else { 0.0 };
        let left = (pointer as f32 - grab - origin).clamp(start - slack, (end - width).max(start) + slack);
        let visual = self.cells[from].visual.clone();
        let _ = visual.StopAnimation(&HSTRING::from("Offset"));
        let _ = visual.SetOffset(v3(left, self.metrics.inset));

        if let Some(drag) = &mut self.drag {
            drag.left = left;
        }

        // An app (not a group) rests on a neighbour while its middle is near the
        // neighbour's middle, and passes it only beyond that; a group passes a neighbour once
        // it is half over it, as before.
        let centre = left + width / 2.0;
        let was = from;
        let mut resting = None;
        loop {
            let away = left - self.home(from);
            let (neighbour, ahead) = if away > 0.0 && from < last {
                (from + 1, 1.0)
            } else if away < 0.0 && from > first {
                (from - 1, -1.0)
            } else {
                break;
            };
            let other = self.cells[neighbour].width;
            let passes = if can_group {
                let beyond = (centre - (self.home(neighbour) + other / 2.0)) * ahead;
                let zone = REST_ZONE * other;
                if beyond >= -zone && beyond <= zone {
                    resting = Some(neighbour);
                }
                beyond > zone
            } else {
                away.abs() / (other + gap) >= 0.5
            };
            if !passes {
                break;
            }
            if from == was {
                self.rest_on(None);
            }
            resting = None;
            let moved = self.cells.remove(from);
            self.cells.insert(neighbour, moved);
            from = neighbour;
        }
        if from == was {
            self.rest_on(resting);
            return;
        }
        // The others slide to their new places.
        for index in was.min(from)..=was.max(from) {
            let home = self.home(index);
            self.cells[index].left = origin + home;
            if index != from {
                let _ = self.slide(&self.cells[index].visual, home, 160);
            }
        }
        self.hovered = Some(from);
        if let Some(drag) = &mut self.drag {
            drag.index = from;
        }
        self.rest_on(resting);
    }

    /// Where the app at `index` belongs in the apps' layer: after the places of the apps
    /// before it, as wide as each is.
    fn home(&self, index: usize) -> f32 {
        let gap = self.metrics.gap;
        self.slot(2) + self.cells.iter().take(index).skip(2).map(|cell| cell.width + gap).sum::<f32>()
    }

    /// The dragged app rests on another cell now (or on none): a new wait before it can make
    /// a group there.
    fn rest_on(&mut self, over: Option<usize>) {
        let Some(drag) = &mut self.drag else { return };
        if drag.over.map(|(index, _)| index) == over {
            return;
        }
        let (was, armed, dragged) = (drag.over.map(|(index, _)| index), drag.armed, drag.index);
        drag.over = over.map(|index| (index, Instant::now()));
        drag.armed = false;
        if armed {
            if let Some(index) = was {
                self.highlight(index, dragged, false);
            }
        }
    }

    /// Called while a drag goes on: once the app has rested long enough on another, that
    /// one lights up and grows a little. Says whether it just did.
    pub fn drag_tick(&mut self) -> bool {
        let Some(drag) = &mut self.drag else { return false };
        let Some((index, since)) = drag.over else { return false };
        if drag.armed || since.elapsed() < GROUP_HOLD {
            return false;
        }
        drag.armed = true;
        let dragged = drag.index;
        self.highlight(index, dragged, true);
        true
    }

    /// Shows (or stops showing) that letting go here makes a group.
    fn highlight(&self, index: usize, dragged: usize, on: bool) {
        let m = self.metrics;
        let (Some(cell), Some(moving)) = (self.cells.get(index), self.cells.get(dragged)) else { return };
        let _ = cell.visual.SetCenterPoint(windows_numerics::Vector3 { X: m.cell / 2.0, Y: m.cell / 2.0, Z: 0.0 });
        if let Ok(animation) = self.gfx.compositor.CreateVector3KeyFrameAnimation() {
            let scale = if on { 1.14 } else { 1.0 };
            let _ = animation.InsertKeyFrame(1.0, windows_numerics::Vector3 { X: scale, Y: scale, Z: 1.0 });
            let _ = animation.SetDuration(self.timing(Duration::from_millis(140)));
            let _ = cell.visual.StartAnimation(&HSTRING::from("Scale"), &animation);
        }
        let _ = self.fade(&cell.plate, if on { 1.0 } else { 0.0 }, 120);
        let _ = moving.visual.SetOpacity(if on { 0.75 } else { 1.0 });
    }

    /// The drag is over: the cell settles into its place, or goes into a group.
    pub fn drag_end(&mut self) -> Option<DragEnd> {
        let drag = self.drag.take()?;
        if let (true, Some((onto, _))) = (drag.armed, drag.over) {
            self.highlight(onto, drag.index, false);
            if let (Target::App(app), Target::App(group)) = (&self.cells[drag.index].target, &self.cells[onto].target) {
                let _ = self.cells[drag.index].visual.SetOpacity(0.0);
                return Some(DragEnd::Group { app: app.clone(), onto: group.clone() });
            }
        }
        // Let go past the middle of the app it rested on (without making a group): it takes
        // that app's place, as it would have a moment later.
        let origin = self.apps_origin();
        let mut index = drag.index;
        if let Some((onto, _)) = drag.over {
            let centre = drag.left + self.cells[index].width / 2.0;
            let middle = self.home(onto) + self.cells[onto].width / 2.0;
            let ahead = if onto > index { 1.0 } else { -1.0 };
            if (centre - middle) * ahead >= 0.0 {
                let moved = self.cells.remove(index);
                self.cells.insert(onto, moved);
                let home = self.home(index);
                self.cells[index].left = origin + home;
                let _ = self.slide(&self.cells[index].visual, home, 160);
                index = onto;
                self.hovered = Some(index);
            }
        }
        let home = self.home(index);
        self.cells[index].left = origin + home;
        let _ = self.slide(&self.cells[index].visual, home, 140);
        let mut pins = Vec::new();
        let mut keys = Vec::new();
        for cell in &mut self.cells {
            if let Target::App(entry) = &mut cell.target {
                keys.push(entry.key());
                if let Some(former) = entry.pin {
                    entry.pin = Some(pins.len());
                    pins.push(former);
                }
            }
        }
        Some(DragEnd::Order(pins, keys))
    }

    /// Whether the tiles keep their size just now: the dock is being edited, or a widget
    /// is being dragged.
    fn still(&self) -> bool {
        self.editing || self.widget_drag.is_some()
    }

    pub fn editing(&self) -> bool {
        self.editing
    }

    /// The dock is being edited (the Gallery or the Widgets page is open), or not any more:
    /// the widgets get their "−" (and every wide tile narrows), or lose it.
    pub fn set_editing(&mut self, on: bool) -> Result<()> {
        if self.editing == on {
            return Ok(());
        }
        self.editing = on;
        self.badges_fresh = on;
        if self.cells.is_empty() {
            return Ok(());
        }
        self.rebuild_flowing(None)
    }

    /// A "−" badge `size` pixels across: a red round plate (Burak's #C33801) with a faint
    /// light rim and a white line, as on a phone's home screen.
    fn badge(&self, size: f32) -> Result<ContainerVisual> {
        let compositor = &self.gfx.compositor;
        let badge = compositor.CreateContainerVisual()?;
        badge.SetSize(v2(size, size))?;
        let children = badge.Children()?;
        children.InsertAtTop(&self.gfx.rounded_rect(size, size, size / 2.0, color(0x47, 0xFF, 0xFF, 0xFF))?)?;
        let rim = (self.metrics.scale).round().max(1.0);
        let (r, g, b) = BADGE_RED;
        let inner = self.gfx.rounded_rect(size - 2.0 * rim, size - 2.0 * rim, (size - 2.0 * rim) / 2.0, color(0xFF, r, g, b))?;
        inner.SetOffset(v3(rim, rim))?;
        children.InsertAtTop(&inner)?;
        let (long, thick) = ((size * 0.46).round(), (1.6 * self.metrics.scale).round().max(2.0));
        let line = self.gfx.rounded_rect(long, thick, thick / 2.0, color(0xFF, 0xF5, 0xF5, 0xF7))?;
        line.SetOffset(v3(((size - long) / 2.0).round(), ((size - thick) / 2.0).round()))?;
        children.InsertAtTop(&line)?;
        Ok(badge)
    }

    /// A badge grows into place from its middle.
    fn pop_in(&self, visual: &ContainerVisual, size: f32) -> Result<()> {
        let compositor = &self.gfx.compositor;
        visual.SetCenterPoint(windows_numerics::Vector3 { X: size / 2.0, Y: size / 2.0, Z: 0.0 })?;
        let grow = compositor.CreateVector3KeyFrameAnimation()?;
        let ease = compositor.CreateCubicBezierEasingFunction(v2(0.2, 0.8), v2(0.2, 1.0))?;
        grow.InsertKeyFrame(0.0, windows_numerics::Vector3 { X: 0.3, Y: 0.3, Z: 1.0 })?;
        grow.InsertKeyFrameWithEasingFunction(1.0, windows_numerics::Vector3 { X: 1.0, Y: 1.0, Z: 1.0 }, &ease)?;
        grow.SetDuration(self.timing(Duration::from_millis(200)))?;
        visual.StartAnimation(&HSTRING::from("Scale"), &grow)?;
        let fade = compositor.CreateScalarKeyFrameAnimation()?;
        fade.InsertKeyFrame(0.0, 0.0)?;
        fade.InsertKeyFrame(1.0, 1.0)?;
        fade.SetDuration(self.timing(Duration::from_millis(160)))?;
        visual.StartAnimation(&HSTRING::from("Opacity"), &fade)
    }

    /// Builds the bar again, and everything that moved because of it glides from where it
    /// was to its new place instead of jumping. `dragged_from`: where the widget that was
    /// being dragged is on screen just now (its place on the bar was empty).
    fn rebuild_flowing(&mut self, dragged_from: Option<(Widget, f32)>) -> Result<()> {
        let widgets_before: Vec<(Widget, f32)> = self.placed.iter().map(|item| (item.widget, item.left)).collect();
        let key = |target: &Target| match target {
            Target::App(entry) => Some(entry.key()),
            Target::Start => Some("<start>".to_string()),
            Target::Search => Some("<search>".to_string()),
            _ => None,
        };
        let cells_before: Vec<(String, f32)> = self.cells.iter().filter_map(|cell| Some((key(&cell.target)?, cell.left))).collect();
        let entries = self.entries();
        self.build(entries)?;
        let glide = |visual: &ContainerVisual, dx: f32| -> Result<()> {
            if dx.abs() < 0.5 {
                return Ok(());
            }
            let now = visual.Offset()?;
            let animation = self.gfx.compositor.CreateVector3KeyFrameAnimation()?;
            let ease = self.gfx.compositor.CreateCubicBezierEasingFunction(v2(0.2, 0.8), v2(0.2, 1.0))?;
            animation.InsertKeyFrame(0.0, windows_numerics::Vector3 { X: now.X + dx, ..now })?;
            animation.InsertKeyFrameWithEasingFunction(1.0, now, &ease)?;
            animation.SetDuration(self.timing(Duration::from_millis(180)))?;
            visual.StartAnimation(&HSTRING::from("Offset"), &animation)
        };
        let moving = self.widget_drag.as_ref().map(|drag| drag.widget);
        for item in &self.placed {
            if Some(item.widget) == moving {
                continue;
            }
            let was = match dragged_from {
                Some((widget, x)) if widget == item.widget => Some(x),
                _ => widgets_before.iter().find(|(widget, _)| *widget == item.widget).map(|(_, x)| *x),
            };
            if let Some(was) = was {
                glide(&item.visual, was - item.left)?;
            }
        }
        for cell in &self.cells {
            let Some(name) = key(&cell.target) else { continue };
            if let Some((_, was)) = cells_before.iter().find(|(known, _)| *known == name) {
                glide(&cell.visual, was - cell.left)?;
            }
        }
        // The widget let go: it settles from the size it was lifted to.
        if let Some((widget, _)) = dragged_from {
            if let Some(item) = self.placed.iter().find(|item| item.widget == widget) {
                let size = item.visual.Size()?;
                item.visual.SetCenterPoint(windows_numerics::Vector3 { X: size.X / 2.0, Y: size.Y / 2.0, Z: 0.0 })?;
                let settle = self.gfx.compositor.CreateVector3KeyFrameAnimation()?;
                settle.InsertKeyFrame(0.0, windows_numerics::Vector3 { X: LIFT, Y: LIFT, Z: 1.0 })?;
                settle.InsertKeyFrame(1.0, windows_numerics::Vector3 { X: 1.0, Y: 1.0, Z: 1.0 })?;
                settle.SetDuration(self.timing(Duration::from_millis(180)))?;
                item.visual.StartAnimation(&HSTRING::from("Scale"), &settle)?;
            }
        }
        Ok(())
    }

    /// What is under the pointer among the widgets: a "−" (only while the dock is being
    /// edited), a widget, or a separator.
    pub fn edit_hit(&self, x: i32, y: i32) -> Option<EditHit> {
        let (x, y) = (x as f32, y as f32);
        for item in &self.placed {
            if let Some((left, top, size)) = item.badge {
                if x >= left && x < left + size && y >= top && y < top + size {
                    return Some(EditHit::Remove(item.widget));
                }
            }
        }
        let m = self.metrics;
        // A separator is a thin line: the room around it counts too.
        let reach = (design::SEPARATOR_REACH * m.scale).round();
        self.placed
            .iter()
            .find(|item| {
                let slack = if matches!(item.widget, Widget::Separator(_)) { reach } else { 0.0 };
                x >= item.left - slack && x < item.left + item.width + slack && y >= 0.0 && y < m.bar
            })
            .map(|item| EditHit::Widget(item.widget))
    }

    /// Lifts a widget off the bar to drag it; `pointer` is where the button went down.
    pub fn widget_drag_begin(&mut self, widget: Widget, pointer: i32) -> Result<bool> {
        let Some(item) = self.placed.iter().find(|item| item.widget == widget) else {
            return Ok(false);
        };
        let (left, width) = (item.left, item.width);
        let float = self.gfx.compositor.CreateContainerVisual()?;
        let height = self.metrics.bar;
        float.SetSize(v2(width, height))?;
        float.SetCenterPoint(windows_numerics::Vector3 { X: width / 2.0, Y: height / 2.0, Z: 0.0 })?;
        self.widget_drag = Some(WidgetDrag { widget, grab: pointer as f32 - left, width, pointer: pointer as f32, float: float.clone(), order_before: self.widgets.clone() });
        self.hide_tip();
        self.hover(None);
        self.rebuild_flowing(None)?;
        let lift = self.gfx.compositor.CreateVector3KeyFrameAnimation()?;
        lift.InsertKeyFrame(1.0, windows_numerics::Vector3 { X: LIFT, Y: LIFT, Z: 1.0 })?;
        lift.SetDuration(self.timing(Duration::from_millis(120)))?;
        float.StartAnimation(&HSTRING::from("Scale"), &lift)?;
        float.SetOpacity(0.94)?;
        Ok(true)
    }

    /// The pointer moved while a widget is dragged: it follows, and once its middle passes
    /// another item's middle the two change places (the bar is laid out afresh, everything
    /// gliding to its new place).
    pub fn widget_drag_move(&mut self, pointer: i32) -> Result<()> {
        let Some(drag) = &mut self.widget_drag else { return Ok(()) };
        drag.pointer = pointer as f32;
        let (widget, grab, width, float) = (drag.widget, drag.grab, drag.width, drag.float.clone());
        let left = (pointer as f32 - grab).clamp(0.0, (self.window_width - width).max(0.0));
        float.SetOffset(v3(left, 0.0))?;
        let centre = left + width / 2.0;
        // The apps take part as one item: from their first place to their last.
        let apps: Vec<&Cell> = self.cells.iter().filter(|cell| matches!(cell.target, Target::App(_))).collect();
        let apps_middle = match (apps.first(), apps.last()) {
            (Some(first), Some(last)) => (first.left + last.left + last.width) / 2.0,
            _ => self.apps_origin() + self.slot(2),
        };
        let others: Vec<Widget> = self.widgets.iter().copied().filter(|other| *other != widget).collect();
        let middle_of = |other: Widget| -> f32 {
            if other == Widget::Apps {
                return apps_middle;
            }
            self.placed.iter().find(|item| item.widget == other).map_or(f32::MAX, |item| item.left + item.width / 2.0)
        };
        // Widgets the bar does not show (an idle media tile taken off it) stay where they are.
        let at = others.iter().filter(|other| middle_of(**other) < centre).count();
        let now = self.widgets.iter().position(|other| *other == widget).unwrap_or(0);
        if at == now {
            return Ok(());
        }
        let mut order = others;
        order.insert(at.min(order.len()), widget);
        self.widgets = order;
        self.rebuild_flowing(None)
    }

    /// The widget is let go: it settles into its place. Returns the new order if it
    /// changed.
    pub fn widget_drag_end(&mut self) -> Result<Option<Vec<Widget>>> {
        let Some(drag) = self.widget_drag.take() else { return Ok(None) };
        let at = drag.float.Offset().map(|offset| offset.X).unwrap_or(drag.pointer - drag.grab);
        self.rebuild_flowing(Some((drag.widget, at)))?;
        Ok((self.widgets != drag.order_before).then(|| self.widgets.clone()))
    }

    /// The widgets where the bar has them (for the test): name, left edge and width across
    /// the window, and the "−" (left edge and size) while the dock is being edited.
    pub fn edit_layout(&self) -> Vec<(String, f32, f32, Option<(f32, f32, f32)>)> {
        self.placed.iter().map(|item| (item.widget.id(), item.left, item.width, item.badge)).collect()
    }

    pub fn widget_dragging(&self) -> bool {
        self.widget_drag.is_some()
    }

    /// How large an app's icon is on this dock, in pixels (a group's panel draws them so).
    pub fn icon_size(&self) -> u32 {
        self.metrics.icon as u32
    }

    /// The middle of a cell, in window pixels from the left.
    pub fn cell_centre(&self, index: usize) -> Option<i32> {
        self.cells.get(index).map(|cell| (cell.left + cell.width / 2.0) as i32)
    }

    /// What draws the dock; panels that open above the bar draw with a copy of it.
    pub fn gfx(&self) -> &Gfx {
        &self.gfx
    }

    pub fn hovered(&self) -> Option<usize> {
        self.hovered
    }

    pub fn tip_shown(&self) -> bool {
        self.tip_shown
    }

    /// Shows the name of a cell's app in the label above it.
    pub fn show_tip(&mut self, index: usize) -> Result<()> {
        let (Some(_), Some(cell)) = (&self.tip, self.cells.get(index)) else {
            return Ok(());
        };
        let name = match &cell.target {
            Target::Start => words::start().to_owned(),
            Target::Search => words::search().to_owned(),
            Target::App(entry) => entry.name.clone(),
            Target::Tray => words::show_hidden_icons().to_owned(),
            Target::Desktop => words::show_desktop().to_owned(),
            Target::Battery => words::battery(&self.battery),
            Target::Status => self.status_words(),
            Target::Media => match &self.media {
                Some(now) if !now.artist.is_empty() => format!("{} — {}", now.title, now.artist),
                Some(now) => now.title.clone(),
                None => words::nothing_playing().to_owned(),
            },
            Target::Claude => self.claude_words(),
            Target::System => self.system_words(),
            Target::GitHub => self.github_words(),
            Target::Clock => String::new(),
        };
        if name.is_empty() {
            return Ok(());
        }
        let mut dock = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.window, &mut dock);
        }
        let centre = (dock.left as f32 + cell.left + cell.width / 2.0).round() as i32;
        self.show_label(&name, centre, dock.top)
    }

    /// Shows a label with `name`, centred on `centre` and just above `above` (screen pixels).
    pub fn show_label(&mut self, name: &str, centre: i32, above: i32) -> Result<()> {
        let Some(tip) = &self.tip else { return Ok(()) };
        let m = self.metrics;
        let px = |units: f32| (units * m.scale).round();
        let text = self.gfx.text(name, crate::gfx::UI_FONT, px(12.0), 400, color(0xFF, 0xF5, 0xF5, 0xF7))?;
        let (width, height) = (text.width + 2.0 * px(10.0), text.height + 2.0 * px(5.0));
        let children = tip.root.Children()?;
        children.RemoveAll()?;
        children.InsertAtTop(&self.gfx.rounded_rect(width, height, px(8.0), color(0xF2, 0x1C, 0x1C, 0x20))?)?;
        let label = self.gfx.compositor.CreateSpriteVisual()?;
        label.SetSize(v2(text.width, text.height))?;
        label.SetOffset(v3(px(10.0), px(5.0)))?;
        label.SetBrush(&text.brush)?;
        children.InsertAtTop(&label)?;

        unsafe {
            let _ = SetWindowPos(
                tip.window,
                Some(HWND_TOPMOST),
                (centre as f32 - width / 2.0).round() as i32,
                above - height as i32 - px(8.0) as i32,
                width as i32,
                height as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        self.tip_shown = true;
        Ok(())
    }

    pub fn hide_tip(&mut self) {
        if let Some(tip) = &self.tip {
            if self.tip_shown {
                unsafe {
                    let _ = ShowWindow(tip.window, SW_HIDE);
                }
            }
        }
        self.tip_shown = false;
    }

    pub fn target(&self, index: usize) -> Option<&Target> {
        self.cells.get(index).map(|cell| &cell.target)
    }

    /// Lights the plate under the pointer (and lets the previous one fade). Says whether
    /// the pointer moved to another cell.
    pub fn hover(&mut self, index: Option<usize>) -> bool {
        if index == self.hovered {
            return false;
        }
        if let Some(cell) = self.hovered.and_then(|old| self.cells.get(old)) {
            let _ = self.fade(&cell.plate, 0.0, 180);
        }
        if let Some(cell) = index.and_then(|new| self.cells.get(new)) {
            let _ = self.fade(&cell.plate, 1.0, 90);
        }
        self.hovered = index;
        true
    }

    fn fade(&self, visual: &ShapeVisual, opacity: f32, milliseconds: u64) -> Result<()> {
        let animation = self.gfx.compositor.CreateScalarKeyFrameAnimation()?;
        animation.InsertKeyFrame(1.0, opacity)?;
        animation.SetDuration(self.timing(Duration::from_millis(milliseconds)))?;
        visual.StartAnimation(&HSTRING::from("Opacity"), &animation)
    }
}
