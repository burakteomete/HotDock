//! The dock as it appears: the glass pill, a cell per app with its icon, the plate that
//! lights up under the pointer and the dot under an app that is running.

use std::collections::HashMap;
use std::time::Duration;

use windows::core::{Result, HSTRING};
use windows::UI::Composition::{CompositionSurfaceBrush, ContainerVisual, ShapeVisual};
use windows::Win32::Foundation::HWND;

use crate::apps::Entry;
use crate::gfx::{color, v2, v3, Gfx};
use crate::icons;

/// The "Medium" size from the design, in pixels at 100% scale.
mod design {
    pub const BAR: f32 = 54.0;
    pub const CELL: f32 = 42.0;
    /// From the bar's edge to a cell, vertically and at both ends.
    pub const INSET: f32 = 6.0;
    pub const CELL_GAP: f32 = 3.0;
    pub const ICON: f32 = 27.0;
    pub const CORNER: f32 = 20.0;
    pub const DOT: f32 = 4.0;
}

#[derive(Clone, Copy)]
struct Metrics {
    bar: f32,
    cell: f32,
    inset: f32,
    gap: f32,
    icon: f32,
    corner: f32,
    dot: f32,
}

impl Metrics {
    fn at(dpi: u32) -> Metrics {
        let px = |dip: f32| (dip * dpi as f32 / 96.0).round();
        Metrics {
            bar: px(design::BAR),
            cell: px(design::CELL),
            inset: px(design::INSET),
            gap: px(design::CELL_GAP),
            icon: px(design::ICON),
            corner: px(design::CORNER),
            dot: px(design::DOT),
        }
    }
}

/// What a cell of the dock is, and so what a click on it does.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Opens the Windows Start menu.
    Start,
    /// Opens Windows Search.
    Search,
    App(Entry),
}

struct Cell {
    target: Target,
    /// Left edge, in window pixels.
    left: f32,
    plate: ShapeVisual,
}

pub struct Ui {
    gfx: Gfx,
    metrics: Metrics,
    window_width: f32,
    cells: Vec<Cell>,
    hovered: Option<usize>,
    icons: HashMap<String, CompositionSurfaceBrush>,
}

impl Ui {
    pub fn new(window: HWND, dpi: u32, window_width: i32) -> Result<Ui> {
        Ok(Ui {
            gfx: Gfx::new(window)?,
            metrics: Metrics::at(dpi),
            window_width: window_width as f32,
            cells: Vec::new(),
            hovered: None,
            icons: HashMap::new(),
        })
    }

    /// The window moved to a screen of another size or scale.
    pub fn resize(&mut self, dpi: u32, window_width: i32) -> Result<()> {
        self.metrics = Metrics::at(dpi);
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

    /// Shows these apps. Does nothing if they are what is shown already.
    pub fn show(&mut self, entries: Vec<Entry>) -> Result<bool> {
        if !self.cells.is_empty() && self.entries() == entries {
            return Ok(false);
        }
        self.build(entries)?;
        Ok(true)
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

    fn build(&mut self, entries: Vec<Entry>) -> Result<()> {
        let m = self.metrics;
        let compositor = self.gfx.compositor.clone();
        // Start and Search come first, then the apps.
        let targets: Vec<Target> = [Target::Start, Target::Search]
            .into_iter()
            .chain(entries.into_iter().map(Target::App))
            .collect();
        let count = targets.len() as f32;
        let pill_width = 2.0 * m.inset + count * m.cell + (count - 1.0) * m.gap;
        let pill_left = ((self.window_width - pill_width) / 2.0).round();

        let pill: ContainerVisual = compositor.CreateContainerVisual()?;
        pill.SetSize(v2(pill_width, m.bar))?;
        pill.SetOffset(v3(pill_left, 0.0))?;
        // Attached to the screen edge: the shape runs past the bottom of the window, so only
        // the top corners are round.
        let tall = m.bar + m.corner;
        pill.Children()?.InsertAtTop(&self.gfx.glass(pill_width, m.bar, tall, m.corner)?)?;
        pill.Children()?.InsertAtTop(&self.gfx.rounded_rect(pill_width, tall, m.corner, color(0x8C, 0x1C, 0x1C, 0x20))?)?;

        let mut cells = Vec::with_capacity(targets.len());
        let glyph_colour = color(0xFF, 0xF5, 0xF5, 0xF7);
        for (index, target) in targets.into_iter().enumerate() {
            let left = m.inset + index as f32 * (m.cell + m.gap);
            let cell = compositor.CreateContainerVisual()?;
            cell.SetSize(v2(m.cell, m.cell))?;
            cell.SetOffset(v3(left, m.inset))?;

            // Concentric with the bar's corner.
            let plate = self.gfx.rounded_rect(m.cell, m.cell, (m.corner - m.inset).max(0.0), color(0x24, 0xFF, 0xFF, 0xFF))?;
            plate.SetOpacity(0.0)?;
            cell.Children()?.InsertAtTop(&plate)?;

            match &target {
                Target::Start | Target::Search => {
                    // A little smaller than an app icon, as glyphs fill their box edge to edge.
                    let size = (m.icon * 0.74).round();
                    let glyph = if target == Target::Start {
                        self.gfx.grid_glyph(size, glyph_colour)?
                    } else {
                        self.gfx.search_glyph(size, glyph_colour)?
                    };
                    let margin = ((m.cell - size) / 2.0).round();
                    glyph.SetOffset(v3(margin, margin))?;
                    cell.Children()?.InsertAtTop(&glyph)?;
                }
                Target::App(entry) => {
                    if let Some(brush) = self.icon_brush(&entry.icon) {
                        let icon = compositor.CreateSpriteVisual()?;
                        icon.SetSize(v2(m.icon, m.icon))?;
                        let margin = ((m.cell - m.icon) / 2.0).round();
                        icon.SetOffset(v3(margin, margin))?;
                        icon.SetBrush(&brush)?;
                        cell.Children()?.InsertAtTop(&icon)?;
                    }
                    if !entry.windows.is_empty() {
                        let dot = self.gfx.rounded_rect(m.dot, m.dot, m.dot / 2.0, color(0xFF, 0x0A, 0x84, 0xFF))?;
                        dot.SetOffset(v3(((m.cell - m.dot) / 2.0).round(), m.cell - m.dot - (m.dot / 2.0).round()))?;
                        cell.Children()?.InsertAtTop(&dot)?;
                    }
                }
            }

            pill.Children()?.InsertAtTop(&cell)?;
            cells.push(Cell { target, left: pill_left + left, plate });
        }

        let root = self.gfx.root.Children()?;
        root.RemoveAll()?;
        root.InsertAtTop(&pill)?;
        self.cells = cells;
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
            .position(|cell| x >= cell.left - m.gap / 2.0 && x < cell.left + m.cell + m.gap / 2.0)
    }

    /// Each app with the middle of its cell (window pixels, from the left), for the test program.
    pub fn layout(&self) -> Vec<(Entry, i32)> {
        self.cells
            .iter()
            .filter_map(|cell| match &cell.target {
                Target::App(entry) => Some((entry.clone(), (cell.left + self.metrics.cell / 2.0) as i32)),
                _ => None,
            })
            .collect()
    }

    pub fn target(&self, index: usize) -> Option<&Target> {
        self.cells.get(index).map(|cell| &cell.target)
    }

    /// Lights the plate under the pointer (and lets the previous one fade).
    pub fn hover(&mut self, index: Option<usize>) {
        if index == self.hovered {
            return;
        }
        if let Some(cell) = self.hovered.and_then(|old| self.cells.get(old)) {
            let _ = self.fade(&cell.plate, 0.0, 180);
        }
        if let Some(cell) = index.and_then(|new| self.cells.get(new)) {
            let _ = self.fade(&cell.plate, 1.0, 90);
        }
        self.hovered = index;
    }

    fn fade(&self, visual: &ShapeVisual, opacity: f32, milliseconds: u64) -> Result<()> {
        let animation = self.gfx.compositor.CreateScalarKeyFrameAnimation()?;
        animation.InsertKeyFrame(1.0, opacity)?;
        animation.SetDuration(Duration::from_millis(milliseconds).into())?;
        visual.StartAnimation(&HSTRING::from("Opacity"), &animation)
    }
}
