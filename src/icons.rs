//! App icons, as pixels ready for [`crate::gfx::Gfx::bitmap_brush`].

use std::ffi::c_void;

use windows::core::PCWSTR;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SHDefExtractIconW, SIIGBF,
    SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL, HICON};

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

/// An icon handle as premultiplied BGRA pixels, top row first, `size` square.
pub fn of_handle(icon: HICON, size: u32) -> Option<Vec<u8>> {
    if icon.is_invalid() || size == 0 {
        return None;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let memory = CreateCompatibleDC(None);
        let mut pixels = None;
        if !bits.is_null() && !memory.is_invalid() {
            let count = (size * size * 4) as usize;
            std::ptr::write_bytes(bits as *mut u8, 0, count);
            let old = SelectObject(memory, bitmap.into());
            let drawn = DrawIconEx(memory, 0, 0, icon, size as i32, size as i32, 0, None, DI_NORMAL).is_ok();
            SelectObject(memory, old);
            if drawn {
                let mut copy = std::slice::from_raw_parts(bits as *const u8, count).to_vec();
                // Icons from before Windows XP carry no see-through values: everything
                // drawn counts as solid then.
                if copy.chunks_exact(4).all(|pixel| pixel[3] == 0) {
                    for pixel in copy.chunks_exact_mut(4) {
                        if pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0 {
                            pixel[3] = 255;
                        }
                    }
                }
                pixels = Some(copy);
            }
        }
        let _ = DeleteDC(memory);
        let _ = DeleteObject(bitmap.into());
        pixels
    }
}

/// One of the icons inside a file, by its number.
pub fn at(path: &str, number: i32, size: u32) -> Option<Vec<u8>> {
    let file = crate::wide(path);
    let mut small = HICON::default();
    // The size asked for is two numbers in one: the large icon's and the small one's.
    let sizes = (size << 16) | size;
    unsafe {
        let _ = SHDefExtractIconW(PCWSTR(file.as_ptr()), number, 0, None, Some(&mut small), sizes);
        let pixels = of_handle(small, size);
        if !small.is_invalid() {
            let _ = DestroyIcon(small);
        }
        pixels
    }
}
