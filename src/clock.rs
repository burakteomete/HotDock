//! The date and time at the end of the bar: the day's name in red, the date under it, and
//! the time beside them, written the way the user's Windows writes them.

use windows::core::{w, PCWSTR};
use windows::Win32::Globalization::{
    GetDateFormatEx, GetTimeFormatEx, LCMapStringEx, ENUM_DATE_FORMATS_FLAGS, LCMAP_LINGUISTIC_CASING,
    LCMAP_UPPERCASE, TIME_NOSECONDS,
};
use windows::Win32::Foundation::LPARAM;
use windows::Win32::System::SystemInformation::GetLocalTime;

/// What the tile says.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Face {
    /// The day's name in capitals ("CUMARTESİ").
    pub day: String,
    /// The day and the month ("28 Kas").
    pub date: String,
    /// The time without seconds ("13:29").
    pub time: String,
}

/// The Preferences page's clock: 0 as Windows, 1 24-hour, 2 12-hour.
static HOURS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_hours(choice: u8) {
    HOURS.store(choice.min(2), std::sync::atomic::Ordering::SeqCst);
}

fn text(units: &[u16], written: i32) -> String {
    let length = (written.max(1) as usize - 1).min(units.len());
    String::from_utf16_lossy(&units[..length])
}

fn date(format: PCWSTR) -> String {
    let mut out = [0u16; 128];
    let written = unsafe { GetDateFormatEx(crate::words::locale(), ENUM_DATE_FORMATS_FLAGS(0), None, format, Some(&mut out), PCWSTR::null()) };
    text(&out, written)
}

/// Capitals as the language has them: in Turkish, i becomes İ.
fn capitals(words: &str) -> String {
    let source: Vec<u16> = words.encode_utf16().collect();
    let mut out = vec![0u16; source.len() * 2 + 8];
    let written = unsafe {
        LCMapStringEx(crate::words::locale(), LCMAP_UPPERCASE | LCMAP_LINGUISTIC_CASING, &source, Some(&mut out), None, None, LPARAM(0))
    };
    if written <= 0 {
        return words.to_uppercase();
    }
    String::from_utf16_lossy(&out[..written as usize])
}

/// What the tile says right now.
pub fn now() -> Face {
    let mut time = [0u16; 64];
    let (flags, format) = match HOURS.load(std::sync::atomic::Ordering::SeqCst) {
        1 => (Default::default(), w!("HH:mm")),
        2 => (Default::default(), w!("h:mm tt")),
        _ => (TIME_NOSECONDS, PCWSTR::null()),
    };
    let written = unsafe { GetTimeFormatEx(crate::words::locale(), flags, None, format, Some(&mut time)) };
    Face { day: capitals(&date(w!("dddd"))), date: date(w!("d MMM")), time: text(&time, written) }
}

/// Milliseconds until the next minute begins, plus a little, so that the tile turns over
/// just after the clock does.
pub fn until_next_minute() -> u32 {
    let now = unsafe { GetLocalTime() };
    let into = now.wSecond as u32 * 1000 + now.wMilliseconds as u32;
    60_000u32.saturating_sub(into) + 40
}
