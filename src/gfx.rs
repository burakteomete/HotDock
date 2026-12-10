//! Drawing. The dock is a tree of composition visuals (Windows.UI.Composition) hosted in a
//! window that has no surface of its own, so everything not drawn is truly transparent and
//! all movement is animated by the system compositor, off the dock's own thread.
//! Bitmaps (icons) get into the tree through Direct2D.

use std::ffi::c_void;

use windows::core::{w, Interface, Result, PCWSTR};
use windows::Foundation::Size;
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::System::DispatcherQueueController;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBrush, CompositionGraphicsDevice, CompositionMappingMode,
    CompositionRoundedRectangleGeometry, CompositionStrokeCap,
    CompositionSurfaceBrush, Compositor, ContainerVisual, ShapeVisual, SpriteVisual,
};
use windows::core::BOOL;
use windows::Win32::Foundation::{HMODULE, HWND, POINT};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, ID2D1RenderTarget,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFactory5, IDWriteFontCollection, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Composition::{
    ICompositionDrawingSurfaceInterop, ICompositorDesktopInterop, ICompositorInterop,
};
use windows_numerics::{Vector2, Vector3};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
};

pub fn color(alpha: u8, red: u8, green: u8, blue: u8) -> Color {
    Color { A: alpha, R: red, G: green, B: blue }
}

pub fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

pub fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

/// Lets a window show what is behind it, blurred ("glass"), where its visuals ask for it.
pub fn allow_glass(window: HWND) {
    let on = BOOL(1);
    unsafe {
        let _ = DwmSetWindowAttribute(window, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const BOOL as *const c_void, std::mem::size_of::<BOOL>() as u32);
    }
}

/// The glass of panels that open above the bar: a little denser than the bar's own.
pub const PANEL_TINT: Color = Color { A: 0x9E, R: 0x1C, G: 0x1C, B: 0x20 };
/// The plate under whatever the pointer is on, as on the bar.
pub const PLATE: Color = Color { A: 0x24, R: 0xFF, G: 0xFF, B: 0xFF };
pub const TEXT: Color = Color { A: 0xFF, R: 0xF5, G: 0xF5, B: 0xF7 };
/// The typeface of everything the dock writes: Inter, which travels inside the program
/// (see assets/fonts). Where it cannot be loaded, Windows' own Segoe UI stands in.
pub const UI_FONT: &str = "Inter";
pub static INTER: &[u8] = include_bytes!("../assets/fonts/Inter.ttf");

/// Makes the built-in typeface known to DirectWrite, as a collection of its own.
unsafe fn own_font(factory: &IDWriteFactory) -> Result<IDWriteFontCollection> {
    let factory: IDWriteFactory5 = factory.cast()?;
    let loader = factory.CreateInMemoryFontFileLoader()?;
    factory.RegisterFontFileLoader(&loader)?;
    let file = loader.CreateInMemoryFontFileReference(&factory, INTER.as_ptr() as *const c_void, INTER.len() as u32, None::<&windows::core::IUnknown>)?;
    let builder = factory.CreateFontSetBuilder()?;
    builder.AddFontFile(&file)?;
    let set = builder.CreateFontSet()?;
    factory.CreateFontCollectionFromFontSet(&set)?.cast()
}
pub const QUIET_TEXT: Color = Color { A: 0xB4, R: 0xF5, G: 0xF5, B: 0xF7 };

#[derive(Clone)]
pub struct Gfx {
    // Kept alive for the life of the window, in this order.
    _queue: DispatcherQueueController,
    _target: DesktopWindowTarget,
    _d2d: ID2D1Device,
    graphics: CompositionGraphicsDevice,
    text: IDWriteFactory,
    /// The built-in typeface, if it could be loaded.
    font: Option<IDWriteFontCollection>,
    pub compositor: Compositor,
    /// Everything on screen hangs below this.
    pub root: ContainerVisual,
    /// While set, what is drawn grows in width with this property set's "Extra" (a tile
    /// that widens under the pointer, and the bar around it).
    /// While set: the property set things grow with, and the expression (over it, as `p`)
    /// of how much wider they are just now.
    growth: std::cell::RefCell<Option<(windows::UI::Composition::CompositionPropertySet, String)>>,
    /// The last grain drawn, by its width, height and strength: the bar is drawn again often,
    /// and the same speckle can be shown again rather than made anew.
    grain: std::cell::RefCell<Option<((u32, u32, u8), CompositionSurfaceBrush)>>,
}

impl Gfx {
    /// The same compositor and devices drawing into another window of the same thread, with
    /// a root of its own (a thread can only have one compositor set up for it).
    pub fn for_window(&self, window: HWND) -> Result<Gfx> {
        let (target, root) = self.attach(window)?;
        let mut other = self.clone();
        other._target = target;
        other.root = root;
        other.growth = std::cell::RefCell::new(None);
        Ok(other)
    }

    /// Sets the compositor up for `window`. Must run on the window's thread.
    pub fn new(window: HWND) -> Result<Gfx> {
        let options = DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        };
        let queue = unsafe { CreateDispatcherQueueController(options)? };
        let compositor = Compositor::new()?;
        let desktop: ICompositorDesktopInterop = compositor.cast()?;
        let target = unsafe { desktop.CreateDesktopWindowTarget(window, false)? };
        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;

        let mut d3d: Option<ID3D11Device> = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )?;
        }
        let dxgi: IDXGIDevice = d3d.ok_or_else(windows::core::Error::empty)?.cast()?;
        let factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let d2d = unsafe { factory.CreateDevice(&dxgi)? };
        let interop: ICompositorInterop = compositor.cast()?;
        let graphics = unsafe { interop.CreateGraphicsDevice(&d2d)? };

        let text: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let font = match unsafe { own_font(&text) } {
            Ok(font) => Some(font),
            Err(error) => {
                crate::log::warn(&format!("The built-in typeface could not be loaded ({error}); using Segoe UI."));
                None
            }
        };

        Ok(Gfx { _queue: queue, _target: target, _d2d: d2d, graphics, text, font, compositor, root, growth: Default::default(), grain: Default::default() })
    }

    /// From now on (until `None`), what is drawn grows in width by an expression over a
    /// property set (named `p` in it), such as "p.Media".
    pub fn growing(&self, with: Option<(&windows::UI::Composition::CompositionPropertySet, &str)>) {
        *self.growth.borrow_mut() = with.map(|(set, extra)| (set.clone(), extra.to_owned()));
    }

    /// Gives `object` its size, and if things grow just now, ties its width to the growth.
    fn sized(&self, object: &impl Interface, width: f32, height: f32) -> Result<()> {
        let object: windows::UI::Composition::CompositionObject = object.cast()?;
        let size = v2(width, height);
        if let Ok(visual) = object.cast::<windows::UI::Composition::Visual>() {
            visual.SetSize(size)?;
        } else if let Ok(geometry) = object.cast::<CompositionRoundedRectangleGeometry>() {
            geometry.SetSize(size)?;
        }
        let Some((growth, extra)) = self.growth.borrow().clone() else { return Ok(()) };
        let tie = self
            .compositor
            .CreateExpressionAnimationWithExpression(&windows::core::HSTRING::from(format!("Vector2({width:.3} + {extra}, {height:.3})")))?;
        tie.SetReferenceParameter(&windows::core::HSTRING::from("p"), &growth)?;
        object.StartAnimation(&windows::core::HSTRING::from("Size"), &tie)
    }

    pub fn rounded_geometry(&self, width: f32, height: f32, radius: f32) -> Result<CompositionRoundedRectangleGeometry> {
        let geometry = self.compositor.CreateRoundedRectangleGeometry()?;
        self.sized(&geometry, width, height)?;
        geometry.SetCornerRadius(v2(radius, radius))?;
        Ok(geometry)
    }

    /// A filled rounded rectangle.
    pub fn rounded_rect(&self, width: f32, height: f32, radius: f32, fill: Color) -> Result<ShapeVisual> {
        let shape = self
            .compositor
            .CreateSpriteShapeWithGeometry(&self.rounded_geometry(width, height, radius)?)?;
        shape.SetFillBrush(&self.compositor.CreateColorBrushWithColor(fill)?)?;
        let visual = self.compositor.CreateShapeVisual()?;
        self.sized(&visual, width, height)?;
        visual.Shapes()?.Append(&shape)?;
        Ok(visual)
    }

    /// The outline of a rounded rectangle, one pixel wide, just inside its edge.
    pub fn rounded_outline(&self, width: f32, height: f32, radius: f32, stroke: Color) -> Result<ShapeVisual> {
        let geometry = self.rounded_geometry(width - 1.0, height - 1.0, (radius - 0.5).max(0.0))?;
        geometry.SetOffset(v2(0.5, 0.5))?;
        let shape = self.compositor.CreateSpriteShapeWithGeometry(&geometry)?;
        shape.SetStrokeBrush(&self.compositor.CreateColorBrushWithColor(stroke)?)?;
        shape.SetStrokeThickness(1.0)?;
        let visual = self.compositor.CreateShapeVisual()?;
        self.sized(&visual, width, height)?;
        visual.Shapes()?.Append(&shape)?;
        Ok(visual)
    }

    /// The background of a panel that opens above the bar, put into `root` (which is
    /// emptied first): glass, its tint and the light edge of the bar.
    pub fn panel(&self, root: &ContainerVisual, width: f32, height: f32, radius: f32) -> Result<()> {
        let children = root.Children()?;
        children.RemoveAll()?;
        children.InsertAtTop(&self.glass(width, height, height, radius)?)?;
        children.InsertAtTop(&self.rounded_rect(width, height, radius, PANEL_TINT)?)?;
        children.InsertAtTop(&self.liquid_edge(width, height, height, radius)?)?;
        Ok(())
    }

    /// A white that fades from top to bottom: one stop per (place from 0 to 1, opacity),
    /// laid over `height` pixels.
    fn fading(&self, height: f32, stops: &[(f32, u8)]) -> Result<CompositionBrush> {
        let brush = self.compositor.CreateLinearGradientBrush()?;
        brush.SetMappingMode(CompositionMappingMode::Absolute)?;
        brush.SetStartPoint(v2(0.0, 0.0))?;
        brush.SetEndPoint(v2(0.0, height.max(1.0)))?;
        let list = brush.ColorStops()?;
        for (place, alpha) in stops {
            list.Append(&self.compositor.CreateColorGradientStopWithOffsetAndColor(*place, color(*alpha, 0xFF, 0xFF, 0xFF))?)?;
        }
        brush.cast()
    }

    /// A one-pixel line just inside the edge of a rounded rectangle, white fading from top
    /// to bottom as `stops` say (place from 0 to 1, opacity).
    pub fn edge_line(&self, width: f32, height: f32, radius: f32, stops: &[(f32, u8)]) -> Result<ShapeVisual> {
        let geometry = self.rounded_geometry(width - 1.0, height - 1.0, (radius - 0.5).max(0.0))?;
        geometry.SetOffset(v2(0.5, 0.5))?;
        let shape = self.compositor.CreateSpriteShapeWithGeometry(&geometry)?;
        shape.SetStrokeBrush(&self.fading(height, stops)?)?;
        shape.SetStrokeThickness(1.0)?;
        let visual = self.compositor.CreateShapeVisual()?;
        self.sized(&visual, width, height)?;
        visual.Shapes()?.Append(&shape)?;
        Ok(visual)
    }

    /// The edge that makes glass look like a piece of it: a bright rim where light falls on
    /// it from above, fading down the sides, a fainter line just inside it, and a soft sheen
    /// on the upper part. `height` is what can be seen of the shape, `shape_height` the
    /// shape itself (taller when it runs past the bottom of the window).
    pub fn liquid_edge(&self, width: f32, height: f32, shape_height: f32, radius: f32) -> Result<ShapeVisual> {
        let visual = self.compositor.CreateShapeVisual()?;
        self.sized(&visual, width, shape_height)?;
        let shapes = visual.Shapes()?;
        // Whether the lower edge can be seen; if so it catches a little light too.
        let closed = shape_height <= height + 0.5;
        let bottom = if closed { 0x2E } else { 0x12 };

        let sheen = self.compositor.CreateSpriteShapeWithGeometry(&self.rounded_geometry(width, shape_height, radius)?)?;
        sheen.SetFillBrush(&self.fading(height, &[(0.0, 0x17), (0.55, 0x00)])?)?;
        shapes.Append(&sheen)?;

        let line = |inset: f32, stops: &[(f32, u8)]| -> Result<()> {
            let geometry = self.rounded_geometry(width - 2.0 * inset, shape_height - 2.0 * inset, (radius - inset).max(0.0))?;
            geometry.SetOffset(v2(inset, inset))?;
            let shape = self.compositor.CreateSpriteShapeWithGeometry(&geometry)?;
            shape.SetStrokeBrush(&self.fading(height, stops)?)?;
            shape.SetStrokeThickness(1.0)?;
            shapes.Append(&shape)?;
            Ok(())
        };
        line(0.5, &[(0.0, 0x66), (0.18, 0x38), (0.6, 0x16), (1.0, bottom)])?;
        line(1.5, &[(0.0, 0x1F), (0.3, 0x08), (1.0, 0x00)])?;
        Ok(visual)
    }

    /// The soft shadow a panel casts on what is behind it, as a visual `margin` larger than
    /// the panel on every side. Where the panel itself is, there is no shadow: its glass
    /// shows what is behind it, and would show the shadow too.
    pub fn shadow(&self, width: f32, height: f32, radius: f32, margin: f32, drop: f32, darkness: f32) -> Result<SpriteVisual> {
        let (full_width, full_height) = ((width + 2.0 * margin) as usize, (height + 2.0 * margin) as usize);
        // How far a point is outside a rounded rectangle around the middle (negative: inside).
        let outside = |x: f32, y: f32| {
            let (qx, qy) = (x.abs() - (width / 2.0 - radius), y.abs() - (height / 2.0 - radius));
            (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - radius
        };
        let reach = (margin - drop).max(1.0);
        let mut pixels = vec![0u8; full_width * full_height * 4];
        for row in 0..full_height {
            for column in 0..full_width {
                let (x, y) = (column as f32 + 0.5 - full_width as f32 / 2.0, row as f32 + 0.5 - full_height as f32 / 2.0);
                let from_panel = outside(x, y);
                if from_panel <= -0.5 {
                    continue;
                }
                // The shadow is the panel's shape, a little lower, fading out with distance.
                let fade = (1.0 - (outside(x, y - drop).max(0.0) / reach)).clamp(0.0, 1.0);
                let alpha = darkness * fade * fade * fade * (from_panel + 0.5).clamp(0.0, 1.0);
                pixels[(row * full_width + column) * 4 + 3] = (alpha * 255.0).round() as u8;
            }
        }
        let sprite = self.compositor.CreateSpriteVisual()?;
        sprite.SetSize(v2(full_width as f32, full_height as f32))?;
        sprite.SetBrush(&self.bitmap_brush(&pixels, full_width as u32, full_height as u32)?)?;
        Ok(sprite)
    }

    /// A filled lightning bolt `height` pixels tall (the charging sign), smoothed by drawing
    /// each pixel from sixteen samples.
    pub fn bolt(&self, height: f32, fill: Color) -> Result<SpriteVisual> {
        // The outline in a box 10 wide and 14 high.
        const POINTS: [(f32, f32); 6] = [(6.4, 0.0), (0.6, 8.0), (4.7, 8.0), (3.5, 14.0), (9.4, 5.6), (5.3, 5.6)];
        let unit = height / 14.0;
        let (width, tall) = ((10.0 * unit).ceil() as usize, height.ceil() as usize);
        let inside = |x: f32, y: f32| {
            let mut odd = false;
            for at in 0..POINTS.len() {
                let (a, b) = (POINTS[at], POINTS[(at + POINTS.len() - 1) % POINTS.len()]);
                if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
                    odd = !odd;
                }
            }
            odd
        };
        let mut pixels = vec![0u8; width * tall * 4];
        for row in 0..tall {
            for column in 0..width {
                let mut hits = 0;
                for sample in 0..16 {
                    let (sx, sy) = ((sample % 4) as f32 + 0.5, (sample / 4) as f32 + 0.5);
                    if inside((column as f32 + sx / 4.0) / unit, (row as f32 + sy / 4.0) / unit) {
                        hits += 1;
                    }
                }
                let alpha = f32::from(fill.A) / 255.0 * hits as f32 / 16.0;
                let at = (row * width + column) * 4;
                pixels[at] = (f32::from(fill.B) * alpha).round() as u8;
                pixels[at + 1] = (f32::from(fill.G) * alpha).round() as u8;
                pixels[at + 2] = (f32::from(fill.R) * alpha).round() as u8;
                pixels[at + 3] = (alpha * 255.0).round() as u8;
            }
        }
        let sprite = self.compositor.CreateSpriteVisual()?;
        sprite.SetSize(v2(width as f32, tall as f32))?;
        sprite.SetBrush(&self.bitmap_brush(&pixels, width as u32, tall as u32)?)?;
        Ok(sprite)
    }

    /// A picture (premultiplied BGRA pixels, `size` square) as a visual of that size.
    pub fn picture(&self, pixels: &[u8], size: u32) -> Result<SpriteVisual> {
        let sprite = self.compositor.CreateSpriteVisual()?;
        sprite.SetSize(v2(size as f32, size as f32))?;
        sprite.SetBrush(&self.bitmap_brush(pixels, size, size)?)?;
        Ok(sprite)
    }

    /// A piece of text as a visual of its own size.
    pub fn label(&self, text: &Text) -> Result<SpriteVisual> {
        let sprite = self.compositor.CreateSpriteVisual()?;
        sprite.SetSize(v2(text.width, text.height))?;
        sprite.SetBrush(&text.brush)?;
        Ok(sprite)
    }

    /// A launcher glyph: a three-by-three grid of dots, `size` pixels square.
    pub fn grid_glyph(&self, size: f32, fill: Color) -> Result<ShapeVisual> {
        let visual = self.compositor.CreateShapeVisual()?;
        visual.SetSize(v2(size, size))?;
        let dot = (size / 5.0).round().max(2.0);
        let step = (size - dot) / 2.0;
        let brush = self.compositor.CreateColorBrushWithColor(fill)?;
        for row in 0..3 {
            for column in 0..3 {
                let shape = self
                    .compositor
                    .CreateSpriteShapeWithGeometry(&self.rounded_geometry(dot, dot, dot / 2.0)?)?;
                shape.SetFillBrush(&brush)?;
                shape.SetOffset(v2((column as f32 * step).round(), (row as f32 * step).round()))?;
                visual.Shapes()?.Append(&shape)?;
            }
        }
        Ok(visual)
    }

    /// A magnifying glass, `size` pixels square.
    pub fn search_glyph(&self, size: f32, stroke: Color) -> Result<ShapeVisual> {
        let visual = self.compositor.CreateShapeVisual()?;
        visual.SetSize(v2(size, size))?;
        let thickness = (size / 9.0).max(1.5);
        let brush = self.compositor.CreateColorBrushWithColor(stroke)?;
        let radius = size * 0.34;
        let centre = radius + thickness / 2.0;

        let lens = self.compositor.CreateEllipseGeometry()?;
        lens.SetCenter(v2(centre, centre))?;
        lens.SetRadius(v2(radius, radius))?;
        let lens = self.compositor.CreateSpriteShapeWithGeometry(&lens)?;
        lens.SetStrokeBrush(&brush)?;
        lens.SetStrokeThickness(thickness)?;
        visual.Shapes()?.Append(&lens)?;

        let handle = self.compositor.CreateLineGeometry()?;
        let from = centre + radius * 0.74;
        handle.SetStart(v2(from, from))?;
        handle.SetEnd(v2(size - thickness / 2.0, size - thickness / 2.0))?;
        let handle = self.compositor.CreateSpriteShapeWithGeometry(&handle)?;
        handle.SetStrokeBrush(&brush)?;
        handle.SetStrokeThickness(thickness)?;
        handle.SetStrokeStartCap(CompositionStrokeCap::Round)?;
        handle.SetStrokeEndCap(CompositionStrokeCap::Round)?;
        visual.Shapes()?.Append(&handle)?;
        Ok(visual)
    }

    /// The wired network sign as the Windows 11 taskbar draws it: a screen on its stand with
    /// a small plug at its lower right. Drawn here, as Windows' symbol font has the older
    /// shape. `scale` is pixels per unit; the visual is 16 units square, the ink ~15 by 12.
    pub fn wired_glyph(&self, scale: f32, stroke: Color) -> Result<ShapeVisual> {
        let px = |units: f32| units * scale;
        let visual = self.compositor.CreateShapeVisual()?;
        visual.SetSize(v2(px(16.0), px(16.0)))?;
        let brush = self.compositor.CreateColorBrushWithColor(stroke)?;
        let thickness = px(1.2);
        let shapes = visual.Shapes()?;
        let outline = |geometry: &windows::UI::Composition::CompositionGeometry| -> Result<()> {
            let shape = self.compositor.CreateSpriteShapeWithGeometry(geometry)?;
            shape.SetStrokeBrush(&brush)?;
            shape.SetStrokeThickness(thickness)?;
            shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
            shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
            shapes.Append(&shape)
        };
        // The screen.
        let screen = self.rounded_geometry(px(9.36), px(7.2), px(1.2))?;
        screen.SetOffset(v2(px(0.92), px(2.92)))?;
        outline(&screen.cast::<windows::UI::Composition::CompositionGeometry>()?)?;
        // Its neck and foot.
        for (from, to) in [((5.6, 10.12), (5.6, 12.6)), ((3.04, 13.04), (8.16, 13.04))] {
            let line = self.compositor.CreateLineGeometry()?;
            line.SetStart(v2(px(from.0), px(from.1)))?;
            line.SetEnd(v2(px(to.0), px(to.1)))?;
            outline(&line.cast::<windows::UI::Composition::CompositionGeometry>()?)?;
        }
        // The plug: its body, its prongs and its cable.
        let body = self.rounded_geometry(px(2.88), px(3.12), px(0.6))?;
        body.SetOffset(v2(px(11.76), px(8.08)))?;
        outline(&body.cast::<windows::UI::Composition::CompositionGeometry>()?)?;
        let prongs = self.compositor.CreateRectangleGeometry()?;
        prongs.SetSize(v2(px(1.92), px(1.6)))?;
        prongs.SetOffset(v2(px(12.24), px(6.1)))?;
        let prongs = self.compositor.CreateSpriteShapeWithGeometry(&prongs)?;
        prongs.SetFillBrush(&brush)?;
        shapes.Append(&prongs)?;
        let cable = self.compositor.CreateLineGeometry()?;
        cable.SetStart(v2(px(13.2), px(11.7)))?;
        cable.SetEnd(v2(px(13.2), px(14.1)))?;
        outline(&cable.cast::<windows::UI::Composition::CompositionGeometry>()?)?;
        Ok(visual)
    }

    /// An upward arrow ("^") drawn with two strokes: `width` and `height` are those of the
    /// strokes' middle line; the visual is `thickness` larger each way.
    pub fn chevron_glyph(&self, width: f32, height: f32, thickness: f32, stroke: Color) -> Result<ShapeVisual> {
        let visual = self.compositor.CreateShapeVisual()?;
        visual.SetSize(v2(width + thickness, height + thickness))?;
        let brush = self.compositor.CreateColorBrushWithColor(stroke)?;
        let half = thickness / 2.0;
        let apex = v2(half + width / 2.0, half);
        for end in [v2(half, half + height), v2(half + width, half + height)] {
            let line = self.compositor.CreateLineGeometry()?;
            line.SetStart(end)?;
            line.SetEnd(apex)?;
            let line = self.compositor.CreateSpriteShapeWithGeometry(&line)?;
            line.SetStrokeBrush(&brush)?;
            line.SetStrokeThickness(thickness)?;
            line.SetStrokeStartCap(CompositionStrokeCap::Round)?;
            line.SetStrokeEndCap(CompositionStrokeCap::Round)?;
            visual.Shapes()?.Append(&line)?;
        }
        Ok(visual)
    }

    /// A ring `diameter` across with a stroke `thickness` wide: a faint full track, and over
    /// it an arc from the top, clockwise, `share` (0 to 1) of the way round.
    pub fn ring(&self, diameter: f32, thickness: f32, share: f32, track: Color, arc: Color) -> Result<ShapeVisual> {
        let visual = self.compositor.CreateShapeVisual()?;
        visual.SetSize(v2(diameter, diameter))?;
        let centre = v2(diameter / 2.0, diameter / 2.0);
        let radius = (diameter - thickness) / 2.0;
        let circle = |colour: Color, share: f32| -> Result<windows::UI::Composition::CompositionSpriteShape> {
            let geometry = self.compositor.CreateEllipseGeometry()?;
            geometry.SetCenter(centre)?;
            geometry.SetRadius(v2(radius, radius))?;
            geometry.SetTrimEnd(share)?;
            let shape = self.compositor.CreateSpriteShapeWithGeometry(&geometry)?;
            shape.SetStrokeBrush(&self.compositor.CreateColorBrushWithColor(colour)?)?;
            shape.SetStrokeThickness(thickness)?;
            shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
            shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
            // The compositor's ellipse outline already starts at the top and runs clockwise.
            Ok(shape)
        };
        visual.Shapes()?.Append(&circle(track, 1.0)?)?;
        if share > 0.0 {
            visual.Shapes()?.Append(&circle(arc, share.min(1.0))?)?;
        }
        Ok(visual)
    }

    /// A thin upright line that fades out towards both ends, `width` by `height`.
    pub fn separator(&self, width: f32, height: f32, colour: Color) -> Result<SpriteVisual> {
        let sprite = self.compositor.CreateSpriteVisual()?;
        sprite.SetSize(v2(width, height))?;
        let brush = self.compositor.CreateLinearGradientBrush()?;
        brush.SetStartPoint(v2(0.0, 0.0))?;
        brush.SetEndPoint(v2(0.0, 1.0))?;
        let clear = Color { A: 0, ..colour };
        for (offset, stop) in [(0.0, clear), (0.25, colour), (0.75, colour), (1.0, clear)] {
            brush.ColorStops()?.Append(&self.compositor.CreateColorGradientStopWithOffsetAndColor(offset, stop)?)?;
        }
        sprite.SetBrush(&brush)?;
        Ok(sprite)
    }

    /// The blurred picture of whatever is behind the window, clipped to a rounded rectangle.
    pub fn glass(&self, width: f32, height: f32, clip_height: f32, radius: f32) -> Result<SpriteVisual> {
        let sprite = self.compositor.CreateSpriteVisual()?;
        self.sized(&sprite, width, height)?;
        sprite.SetBrush(&self.compositor.CreateHostBackdropBrush()?)?;
        let clip = self
            .compositor
            .CreateGeometricClipWithGeometry(&self.rounded_geometry(width, clip_height, radius)?)?;
        sprite.SetClip(&clip)?;
        Ok(sprite)
    }

    /// A fine grain over the glass, as on Windows' own taskbar: a layer of grey speckle,
    /// light and dark, at `strength` (alpha, 0-255), clipped to the bar's shape. The speckle
    /// is made `room` wide, so a tile that widens uncovers more of it rather than stretching
    /// it; it is the same every time (a fixed seed), so the bar does not shimmer when redrawn.
    pub fn grain(&self, width: f32, room: f32, height: f32, clip_height: f32, radius: f32, strength: u8) -> Result<SpriteVisual> {
        let (w, h) = (room.max(width).ceil().max(1.0) as u32, height.ceil().max(1.0) as u32);
        let key = (w, h, strength);
        let known = self.grain.borrow().as_ref().filter(|(known, _)| *known == key).map(|(_, brush)| brush.clone());
        let brush = match known {
            Some(brush) => brush,
            None => {
                let mut pixels = vec![0u8; (w * h * 4) as usize];
                let mut seed: u32 = 0x2545_F491;
                for pixel in pixels.chunks_exact_mut(4) {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    // Premultiplied: a grey of `level` at `strength` is that much of each.
                    let level = (seed >> 24) as u32;
                    let value = (level * strength as u32 / 255) as u8;
                    pixel.copy_from_slice(&[value, value, value, strength]);
                }
                let brush = self.bitmap_brush(&pixels, w, h)?;
                brush.SetStretch(windows::UI::Composition::CompositionStretch::None)?;
                brush.SetHorizontalAlignmentRatio(0.0)?;
                brush.SetVerticalAlignmentRatio(0.0)?;
                *self.grain.borrow_mut() = Some((key, brush.clone()));
                brush
            }
        };
        let sprite = self.compositor.CreateSpriteVisual()?;
        self.sized(&sprite, width, height)?;
        sprite.SetBrush(&brush)?;
        let clip = self
            .compositor
            .CreateGeometricClipWithGeometry(&self.rounded_geometry(width, clip_height, radius)?)?;
        sprite.SetClip(&clip)?;
        Ok(sprite)
    }

    /// A second window drawn by the same compositor (the name label above the dock).
    /// Returns what keeps it alive and the visual its contents hang below.
    pub fn attach(&self, window: HWND) -> Result<(DesktopWindowTarget, ContainerVisual)> {
        let desktop: ICompositorDesktopInterop = self.compositor.cast()?;
        let target = unsafe { desktop.CreateDesktopWindowTarget(window, false)? };
        let root = self.compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        Ok((target, root))
    }

    /// A brush painted by `draw`, which gets a Direct2D target and the point to draw from.
    fn painted(&self, width: u32, height: u32, draw: impl FnOnce(&ID2D1RenderTarget, POINT) -> Result<()>) -> Result<CompositionSurfaceBrush> {
        let surface = self.graphics.CreateDrawingSurface(
            Size { Width: width as f32, Height: height as f32 },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        unsafe {
            // The surface may be a region of a larger shared one: draw at the offset given.
            let mut offset = POINT::default();
            let context: ID2D1DeviceContext = interop.BeginDraw(None, &mut offset)?;
            let target: &ID2D1RenderTarget = &context;
            target.SetDpi(96.0, 96.0);
            target.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            let drawn = draw(target, offset);
            interop.EndDraw()?;
            drawn?;
        }
        self.compositor.CreateSurfaceBrushWithSurface(&surface)
    }

    /// A brush that paints `pixels`: top-down BGRA with premultiplied alpha, `width` x `height`.
    pub fn bitmap_brush(&self, pixels: &[u8], width: u32, height: u32) -> Result<CompositionSurfaceBrush> {
        self.painted(width, height, |target, offset| unsafe {
            let properties = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let bitmap = target.CreateBitmap(
                D2D_SIZE_U { width, height },
                Some(pixels.as_ptr() as *const c_void),
                width * 4,
                &properties,
            )?;
            let place = D2D_RECT_F {
                left: offset.x as f32,
                top: offset.y as f32,
                right: (offset.x + width as i32) as f32,
                bottom: (offset.y + height as i32) as f32,
            };
            target.DrawBitmap(&bitmap, Some(&place), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            Ok(())
        })
    }

    /// One line of text as a brush, with its size in pixels.
    pub fn text(&self, text: &str, family: &str, size: f32, weight: i32, colour: Color) -> Result<Text> {
        self.text_within(text, family, size, weight, colour, None)
    }

    /// Text on one line. If it is wider than `room` it is cut short and ends in "…".
    pub fn text_within(&self, text: &str, family: &str, size: f32, weight: i32, colour: Color, room: Option<f32>) -> Result<Text> {
        // The dock's own typeface comes from the program itself, everything else from Windows.
        let (family, collection) = match (family == UI_FONT, &self.font) {
            (true, Some(font)) => (family, Some(font)),
            (true, None) => ("Segoe UI", None),
            (false, _) => (family, None),
        };
        let family = crate::wide(family);
        let characters: Vec<u16> = text.encode_utf16().collect();
        let (layout, width, height) = unsafe {
            let format = self.text.CreateTextFormat(
                PCWSTR(family.as_ptr()),
                collection,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            let layout = self.text.CreateTextLayout(&characters, &format, 4096.0, 4096.0)?;
            if let Some(room) = room {
                layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                layout.SetMaxWidth(room.max(1.0))?;
                let dots = self.text.CreateEllipsisTrimmingSign(&format)?;
                let cut = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                layout.SetTrimming(&cut, &dots)?;
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            (layout, metrics.widthIncludingTrailingWhitespace.ceil().max(1.0), metrics.height.ceil().max(1.0))
        };
        let brush = self.painted(width as u32, height as u32, |target, offset| unsafe {
            let fill = target.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: colour.R as f32 / 255.0,
                    g: colour.G as f32 / 255.0,
                    b: colour.B as f32 / 255.0,
                    a: colour.A as f32 / 255.0,
                },
                None,
            )?;
            // Sub-pixel colouring needs an opaque background; this one is transparent.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            // Colour glyphs (the GitHub tile's flame) in their own colours.
            target.DrawTextLayout(v2(offset.x as f32, offset.y as f32), &layout, &fill, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
            Ok(())
        })?;
        Ok(Text { brush, width, height })
    }
}

pub struct Text {
    pub brush: CompositionSurfaceBrush,
    pub width: f32,
    pub height: f32,
}
