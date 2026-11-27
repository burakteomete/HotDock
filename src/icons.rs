//! App icons, as pixels ready for [`crate::gfx::Gfx::bitmap_brush`].

use std::ffi::c_void;

use windows::core::PCWSTR;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF, SIIGBF_ICONONLY,
    SIIGBF_THUMBNAILONLY,
};

use crate::wide;

/// The icon Windows shows for `path` (an exe, a shortcut, any file), `size` pixels square:
/// top-down BGRA with premultiplied alpha.
pub fn load(path: &str, size: u32) -> Option<Vec<u8>> {
    shell_image(path, size, SIIGBF_ICONONLY)
}

/// A picture file itself (not the icon of its file type), fitted into `size` pixels square.
pub fn load_picture(path: &str, size: u32) -> Option<Vec<u8>> {
    shell_image(path, size, SIIGBF_THUMBNAILONLY)
}

fn shell_image(path: &str, size: u32, kind: SIIGBF) -> Option<Vec<u8>> {
    let name = wide(path);
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None).ok()?;
        let bitmap = factory
            .GetImage(SIZE { cx: size as i32, cy: size as i32 }, kind)
            .ok()?;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                // Negative: first row on top.
                biHeight: -(size as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (size * size * 4) as usize];
        let screen = GetDC(None);
        let rows = GetDIBits(
            screen,
            bitmap,
            0,
            size,
            Some(pixels.as_mut_ptr() as *mut c_void),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, screen);
        let _ = DeleteObject(bitmap.into());
        if rows == 0 {
            return None;
        }
        premultiply(&mut pixels);
        Some(pixels)
    }
}

/// Icons arrive in three flavours: premultiplied, straight alpha, or no alpha at all.
fn premultiply(pixels: &mut [u8]) {
    let no_alpha = pixels.chunks_exact(4).all(|p| p[3] == 0);
    let straight = pixels.chunks_exact(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]);
    for pixel in pixels.chunks_exact_mut(4) {
        if no_alpha {
            pixel[3] = 255;
        } else if straight {
            let alpha = pixel[3] as u32;
            for channel in &mut pixel[..3] {
                *channel = ((*channel as u32 * alpha + 127) / 255) as u8;
            }
        }
    }
}
