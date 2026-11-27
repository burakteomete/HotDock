//! Drawing. The dock is a tree of composition visuals (Windows.UI.Composition) hosted in a
//! window that has no surface of its own, so everything not drawn is truly transparent and
//! all movement is animated by the system compositor, off the dock's own thread.
//! Bitmaps (icons) get into the tree through Direct2D.

use std::ffi::c_void;

use windows::core::{Interface, Result};
use windows::Foundation::Size;
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::System::DispatcherQueueController;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionGraphicsDevice, CompositionRoundedRectangleGeometry, CompositionStrokeCap,
    CompositionSurfaceBrush, Compositor, ContainerVisual, ShapeVisual, SpriteVisual,
};
use windows::Win32::Foundation::{HMODULE, HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, ID2D1RenderTarget,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_FACTORY_TYPE_SINGLE_THREADED,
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

pub struct Gfx {
    // Kept alive for the life of the window, in this order.
    _queue: DispatcherQueueController,
    _target: DesktopWindowTarget,
    _d2d: ID2D1Device,
    graphics: CompositionGraphicsDevice,
    pub compositor: Compositor,
    /// Everything on screen hangs below this.
    pub root: ContainerVisual,
}

impl Gfx {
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

        Ok(Gfx { _queue: queue, _target: target, _d2d: d2d, graphics, compositor, root })
    }

    pub fn rounded_geometry(&self, width: f32, height: f32, radius: f32) -> Result<CompositionRoundedRectangleGeometry> {
        let geometry = self.compositor.CreateRoundedRectangleGeometry()?;
        geometry.SetSize(v2(width, height))?;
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
        visual.SetSize(v2(width, height))?;
        visual.Shapes()?.Append(&shape)?;
        Ok(visual)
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

    /// The blurred picture of whatever is behind the window, clipped to a rounded rectangle.
    pub fn glass(&self, width: f32, height: f32, clip_height: f32, radius: f32) -> Result<SpriteVisual> {
        let sprite = self.compositor.CreateSpriteVisual()?;
        sprite.SetSize(v2(width, height))?;
        sprite.SetBrush(&self.compositor.CreateHostBackdropBrush()?)?;
        let clip = self
            .compositor
            .CreateGeometricClipWithGeometry(&self.rounded_geometry(width, clip_height, radius)?)?;
        sprite.SetClip(&clip)?;
        Ok(sprite)
    }

    /// A brush that paints `pixels`: top-down BGRA with premultiplied alpha, `width` x `height`.
    pub fn bitmap_brush(&self, pixels: &[u8], width: u32, height: u32) -> Result<CompositionSurfaceBrush> {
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
            let properties = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let drawn = target
                .CreateBitmap(
                    D2D_SIZE_U { width, height },
                    Some(pixels.as_ptr() as *const c_void),
                    width * 4,
                    &properties,
                )
                .map(|bitmap| {
                    let place = D2D_RECT_F {
                        left: offset.x as f32,
                        top: offset.y as f32,
                        right: (offset.x + width as i32) as f32,
                        bottom: (offset.y + height as i32) as f32,
                    };
                    target.DrawBitmap(&bitmap, Some(&place), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                });
            interop.EndDraw()?;
            drawn?;
        }
        self.compositor.CreateSurfaceBrushWithSurface(&surface)
    }
}
