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

/// The user's own locale, by the name Windows gives the "user default" one.
const USER: PCWSTR = PCWSTR::null();

fn text(units: &[u16], written: i32) -> String {
    let length = (written.max(1) as usize - 1).min(units.len());
    String::from_utf16_lossy(&units[..length])
}

fn date(format: PCWSTR) -> String {
    let mut out = [0u16; 128];
    let written = unsafe { GetDateFormatEx(USER, ENUM_DATE_FORMATS_FLAGS(0), None, format, Some(&mut out), PCWSTR::null()) };
    text(&out, written)
}

/// Capitals as the language has them: in Turkish, i becomes İ.
fn capitals(words: &str) -> String {
    let source: Vec<u16> = words.encode_utf16().collect();
    let mut out = vec![0u16; source.len() * 2 + 8];
    let written = unsafe {
        LCMapStringEx(USER, LCMAP_UPPERCASE | LCMAP_LINGUISTIC_CASING, &source, Some(&mut out), None, None, LPARAM(0))
    };
    if written <= 0 {
        return words.to_uppercase();
    }
    String::from_utf16_lossy(&out[..written as usize])
}

/// What the tile says right now.
pub fn now() -> Face {
    let mut time = [0u16; 64];
    let written = unsafe { GetTimeFormatEx(USER, TIME_NOSECONDS, None, PCWSTR::null(), Some(&mut time)) };
    Face { day: capitals(&date(w!("dddd"))), date: date(w!("d MMM")), time: text(&time, written) }
}

/// Milliseconds until the next minute begins, plus a little, so that the tile turns over
/// just after the clock does.
pub fn until_next_minute() -> u32 {
    let now = unsafe { GetLocalTime() };
    let into = now.wSecond as u32 * 1000 + now.wMilliseconds as u32;
    60_000u32.saturating_sub(into) + 40
}
