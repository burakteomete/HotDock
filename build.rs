//! Gives hotdock.exe its icon (Burak's `assets/hotdock.ico`) without any resource tool:
//! the icon is written into a Windows resource file (.res) here, and the linker takes
//! that file as one of its inputs. The format is Microsoft's documented one: a header
//! per resource, one RT_ICON resource per picture, and an RT_GROUP_ICON that lists them.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=assets/hotdock.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.contains("windows-msvc") {
        return;
    }
    let icon = std::fs::read("assets/hotdock.ico").expect("assets/hotdock.ico");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("hotdock.res");
    std::fs::write(&out, resources(&icon)).expect("hotdock.res");
    println!("cargo:rustc-link-arg-bin=hotdock={}", out.display());
}

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

fn resources(icon: &[u8]) -> Vec<u8> {
    let word = |at: usize| u16::from_le_bytes([icon[at], icon[at + 1]]);
    let dword = |at: usize| u32::from_le_bytes([icon[at], icon[at + 1], icon[at + 2], icon[at + 3]]);
    let count = word(4) as usize;
    let mut res = Vec::new();
    // A .res file starts with an empty resource.
    entry(&mut res, 0, 0, 0, &[]);
    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(count as u16).to_le_bytes());
    for i in 0..count {
        let at = 6 + 16 * i;
        let size = dword(at + 8) as usize;
        let offset = dword(at + 12) as usize;
        let id = (i + 1) as u16;
        entry(&mut res, RT_ICON, id, 0x1010, &icon[offset..offset + size]);
        // Width, height, colours, reserved, planes, bits per pixel, size: as in the .ico;
        // then the picture's resource id instead of its offset.
        group.extend_from_slice(&icon[at..at + 12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    entry(&mut res, RT_GROUP_ICON, 1, 0x1030, &group);
    res
}

/// One resource: its header (type and name by number), then its data, padded to 4 bytes.
fn entry(res: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) {
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes());
    res.extend_from_slice(&0xFFFFu16.to_le_bytes());
    res.extend_from_slice(&kind.to_le_bytes());
    res.extend_from_slice(&0xFFFFu16.to_le_bytes());
    res.extend_from_slice(&name.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes()); // data version
    res.extend_from_slice(&flags.to_le_bytes());
    let language: u16 = if kind == 0 { 0 } else { 0x0409 };
    res.extend_from_slice(&language.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes()); // version
    res.extend_from_slice(&0u32.to_le_bytes()); // characteristics
    res.extend_from_slice(data);
    while res.len() % 4 != 0 {
        res.push(0);
    }
}
