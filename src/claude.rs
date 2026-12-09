//! How much of Claude's usage limits is used, for the bar's Claude tile: the five-hour
//! session and the week, as Claude Code itself shows them.
//!
//! Read only, by design. The tile reads the sign-in Claude Code keeps on this machine,
//! asks Anthropic for the usage with it, and does nothing else: it never renews the
//! sign-in, never writes anything back, and never reads the renewal token at all. When the
//! sign-in has run out, the tile asks for Claude Code to be opened (Claude Code renews it
//! itself) and picks up the new one on its own once the file changes. The sign-in is held
//! only for the moment of the request and never written to the log.
//!
//! The tile is off unless the user turns it on.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts, INTERNET_DEFAULT_HTTPS_PORT,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_RETRY_AFTER,
    WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::log;

/// How often the usage is asked for while all is well.
const EVERY: Duration = Duration::from_secs(180);
/// How often the sign-in file is looked at for a change (only its date and size).
const FILE_EVERY: Duration = Duration::from_secs(20);
/// A click asks again at once, but not more often than this.
const CLICK_GAP: Duration = Duration::from_secs(5);
/// After Claude Code was opened from the tile, the sign-in file is looked at this often…
const QUICK_EVERY: Duration = Duration::from_secs(1);
/// …for this long (signing in again in the browser can take a while).
const QUICK_FOR: Duration = Duration::from_secs(300);
/// Answers larger than this are not read.
const MOST: usize = 64 * 1024;

/// One of the two limits: how much of it is used (0 to 100) and when it starts afresh
/// (seconds since 1970), if known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    pub used: f32,
    pub resets: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Usage {
    /// The five-hour session.
    pub session: Limit,
    pub weekly: Limit,
}

/// Why the usage could not be had this time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure {
    /// No connection to Anthropic.
    Offline,
    /// Asked too often; asking again later.
    Busy,
    /// Anthropic answered with this HTTP status.
    Refused(u32),
    /// The answer could not be read.
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// Not asked yet.
    Waiting,
    /// Asking again after a click.
    Connecting,
    Shown(Usage),
    /// Claude Code's sign-in has run out: opening Claude Code renews it.
    Expired,
    /// Claude Code is not signed in on this machine (or not installed).
    SignedOut,
    Failed(Failure),
}

enum Work {
    Again,
    /// Claude Code was just opened: watch its sign-in file closely for a while.
    Watch,
    Stop,
}

static DOCK: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
static POSTED: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<State> = Mutex::new(State::Waiting);
static WORK: Mutex<Option<Sender<Work>>> = Mutex::new(None);

/// Starts following the usage. `message` is posted to `dock` when it changes.
pub fn start(dock: HWND, message: u32) {
    stop();
    DOCK.store(dock.0 as isize, Ordering::SeqCst);
    MESSAGE.store(message, Ordering::SeqCst);
    set(State::Waiting);
    let (sender, receiver) = channel();
    if let Ok(mut work) = WORK.lock() {
        *work = Some(sender);
    }
    let started = std::thread::Builder::new().name("claude".into()).spawn(move || follow(receiver));
    if let Err(error) = started {
        log::warn(&format!("Claude usage cannot be followed: {error}"));
    }
}

/// For the test program: shows made-up numbers (18% of the session, 81% of the week) and
/// asks nothing, so that the tile's look can be checked whatever the sign-in.
pub fn show_sample(dock: HWND, message: u32) {
    stop();
    DOCK.store(dock.0 as isize, Ordering::SeqCst);
    MESSAGE.store(message, Ordering::SeqCst);
    let now = now_seconds();
    set(State::Shown(Usage {
        session: Limit { used: 18.0, resets: Some(now + 2 * 3600 + 18 * 60) },
        weekly: Limit { used: 81.0, resets: Some(now + 3 * 86_400 + 4 * 3600) },
    }));
}

/// For the test program: the tile as when the sign-in has run out, and nothing asked.
pub fn show_expired(dock: HWND, message: u32) {
    stop();
    DOCK.store(dock.0 as isize, Ordering::SeqCst);
    MESSAGE.store(message, Ordering::SeqCst);
    set(State::Expired);
}

/// Stops following it (the tile was turned off, or HotDock is closing).
pub fn stop() {
    if let Some(work) = WORK.lock().ok().and_then(|mut work| work.take()) {
        let _ = work.send(Work::Stop);
    }
}

/// The usage as last seen.
pub fn state() -> State {
    STATE.lock().map(|state| *state).unwrap_or(State::Waiting)
}

/// The dock has seen the latest news.
pub fn acknowledge() {
    POSTED.store(false, Ordering::SeqCst);
}

/// Asks again now (a click on the tile).
pub fn again() {
    if let Some(work) = WORK.lock().ok().and_then(|work| work.clone()) {
        let _ = work.send(Work::Again);
    }
}

/// Opens Claude Code in a terminal, in the home folder, as typing `claude` there would;
/// starting it renews its sign-in, and the tile follows as soon as the sign-in file
/// changes. Nothing here reads or touches the sign-in itself. (A click on the tile while
/// the sign-in has run out or is missing.)
pub fn open_claude_code() {
    if std::env::var_os("HOTDOCK_DUMP").is_some() {
        // The test program clicks the tile; it must not start Claude Code for real.
        log::info("Claude Code would open now (not under test).");
    } else {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).filter(|home| home.is_dir());
        let mut command = std::process::Command::new(format!("{system}\\System32\\cmd.exe"));
        command.raw_arg("/k claude").creation_flags(CREATE_NEW_CONSOLE);
        if let Some(home) = home {
            command.current_dir(home);
        }
        match command.spawn() {
            Ok(_) => log::info("Claude Code opened to renew its sign-in."),
            Err(error) => {
                log::warn(&format!("Claude Code could not be opened: {error}"));
                return;
            }
        }
    }
    if let Some(work) = WORK.lock().ok().and_then(|work| work.clone()) {
        let _ = work.send(Work::Watch);
    }
}

fn set(state: State) {
    let changed = STATE.lock().map(|mut kept| std::mem::replace(&mut *kept, state) != state).unwrap_or(false);
    let dock = DOCK.load(Ordering::SeqCst);
    if changed && dock != 0 && !POSTED.swap(true, Ordering::SeqCst) {
        unsafe {
            let _ = PostMessageW(Some(HWND(dock as _)), MESSAGE.load(Ordering::SeqCst), WPARAM(0), LPARAM(0));
        }
    }
}

fn follow(work: Receiver<Work>) {
    let file = sign_in_file();
    let mut stamp = file.as_deref().and_then(stamp_of);
    let mut due = Some(Instant::now());
    let mut last_try: Option<Instant> = None;
    let mut waits = 0u32;
    let mut quick_until: Option<Instant> = None;
    loop {
        let every = if quick_until.is_some_and(|until| Instant::now() < until) { QUICK_EVERY } else { FILE_EVERY };
        let wait = due.map_or(every, |due| due.saturating_duration_since(Instant::now()).min(every));
        match work.recv_timeout(wait) {
            Ok(Work::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Work::Watch) => quick_until = Some(Instant::now() + QUICK_FOR),
            Ok(Work::Again) => {
                if last_try.is_none_or(|last| last.elapsed() >= CLICK_GAP) {
                    set(State::Connecting);
                    due = Some(Instant::now());
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        // Claude Code wrote a new sign-in: ask with it right away.
        let now_stamp = file.as_deref().and_then(stamp_of);
        if now_stamp != stamp {
            stamp = now_stamp;
            due = Some(Instant::now());
            quick_until = None;
        }
        if due.is_some_and(|due| Instant::now() >= due) {
            last_try = Some(Instant::now());
            let (state, retry_after) = look(file.as_deref());
            due = match state {
                State::Shown(_) => {
                    waits = 0;
                    Some(Instant::now() + EVERY)
                }
                // Only a new sign-in (or a click) helps.
                State::Expired | State::SignedOut => None,
                State::Failed(Failure::Busy) => {
                    Some(Instant::now() + retry_after.unwrap_or(Duration::from_secs(600)).clamp(Duration::from_secs(60), Duration::from_secs(3600)))
                }
                // 1, 2, 4, 8, then every 15 minutes.
                _ => {
                    waits = (waits + 1).min(5);
                    Some(Instant::now() + Duration::from_secs((60u64 << (waits - 1)).min(900)))
                }
            };
            set(state);
        }
    }
}

/// Where Claude Code keeps its sign-in.
fn sign_in_file() -> Option<PathBuf> {
    let folder = match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(folder) if !folder.is_empty() => PathBuf::from(folder),
        _ => PathBuf::from(std::env::var_os("USERPROFILE")?).join(".claude"),
    };
    Some(folder.join(".credentials.json"))
}

/// Enough to tell that the file changed: its date and size.
fn stamp_of(file: &std::path::Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(file).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Only these two fields of the file are read; everything else in it (the renewal token
/// among it) is skipped over and never kept.
#[derive(Deserialize)]
struct SignInFile {
    #[serde(rename = "claudeAiOauth")]
    oauth: Option<SignIn>,
}

#[derive(Deserialize)]
struct SignIn {
    #[serde(rename = "accessToken")]
    access: Option<String>,
    /// Milliseconds since 1970.
    #[serde(rename = "expiresAt")]
    expires: Option<f64>,
}

#[derive(Deserialize)]
struct Answer {
    five_hour: Option<Period>,
    seven_day: Option<Period>,
}

#[derive(Deserialize)]
struct Period {
    utilization: Option<f64>,
    resets_at: Option<String>,
}

/// Reads the sign-in and asks for the usage. Also returns how long Anthropic asked to wait,
/// when it did.
fn look(file: Option<&std::path::Path>) -> (State, Option<Duration>) {
    let Some(mut text) = file.and_then(|file| std::fs::read_to_string(file).ok()) else {
        return (State::SignedOut, None);
    };
    let parsed = serde_json::from_str::<SignInFile>(&text);
    forget(&mut text);
    let Some(sign_in) = parsed.ok().and_then(|parsed| parsed.oauth) else {
        return (State::SignedOut, None);
    };
    let Some(mut token) = sign_in.access.filter(|token| !token.is_empty()) else {
        // Claude Code empties it when its own renewal failed.
        return (State::Expired, None);
    };
    let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|now| now.as_millis() as f64).unwrap_or(0.0);
    if sign_in.expires.is_some_and(|expires| expires <= now_ms) {
        forget(&mut token);
        return (State::Expired, None);
    }
    let asked = ask(&token);
    forget(&mut token);
    match asked {
        Err(code) => {
            log::warn(&format!("Claude usage: no answer from Anthropic (error {code})."));
            (State::Failed(Failure::Offline), None)
        }
        Ok((401 | 403, _, _)) => {
            log::info("Claude usage: the sign-in was refused (Claude Code has to be opened).");
            (State::Expired, None)
        }
        Ok((429, _, wait)) => {
            log::info("Claude usage: asked too often; waiting.");
            (State::Failed(Failure::Busy), wait.map(|seconds| Duration::from_secs(seconds as u64)))
        }
        Ok((200, body, _)) => match serde_json::from_slice::<Answer>(&body) {
            Ok(answer) => {
                let limit = |period: Option<Period>| {
                    let period = period.unwrap_or(Period { utilization: None, resets_at: None });
                    Limit {
                        used: period.utilization.unwrap_or(0.0).clamp(0.0, 100.0) as f32,
                        resets: period.resets_at.as_deref().and_then(unix_seconds),
                    }
                };
                (State::Shown(Usage { session: limit(answer.five_hour), weekly: limit(answer.seven_day) }), None)
            }
            Err(_) => {
                log::warn("Claude usage: the answer could not be read.");
                (State::Failed(Failure::Unreadable), None)
            }
        },
        Ok((status, _, _)) => {
            log::warn(&format!("Claude usage: Anthropic answered {status}."));
            (State::Failed(Failure::Refused(status)), None)
        }
    }
}

/// Overwrites the sign-in in memory once it is no longer needed.
fn forget(token: &mut String) {
    // SAFETY: zero bytes are valid UTF-8.
    unsafe {
        for byte in token.as_bytes_mut() {
            std::ptr::write_volatile(byte, 0);
        }
    }
    token.clear();
}

/// Closes a WinHTTP handle when it goes.
struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// `GET https://api.anthropic.com/api/oauth/usage` through Windows' own HTTP stack, so the
/// certificates Windows trusts are checked as usual (nothing here turns that off). Returns
/// the status, the body and the seconds Anthropic asked to wait (if any); if there was no
/// answer at all, Windows' error code.
fn ask(token: &str) -> Result<(u32, Vec<u8>, Option<u32>), u32> {
    let failed = || unsafe { GetLastError().0 };
    unsafe {
        let session = Handle(WinHttpOpen(w!("HotDock"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(failed());
        }
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 15_000);
        let connection = Handle(WinHttpConnect(session.0, w!("api.anthropic.com"), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if connection.0.is_null() {
            return Err(failed());
        }
        let request = Handle(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            w!("/api/oauth/usage"),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return Err(failed());
        }
        let mut headers: Vec<u16> = format!(
            "Authorization: Bearer {token}\r\nanthropic-beta: oauth-2025-04-20\r\nAccept: application/json\r\n"
        )
        .encode_utf16()
        .collect();
        let sent = WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0);
        for unit in headers.iter_mut() {
            std::ptr::write_volatile(unit, 0);
        }
        sent.map_err(|_| failed())?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|_| failed())?;
        let number = |which: u32| -> Option<u32> {
            let mut value = 0u32;
            let mut size = std::mem::size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request.0,
                which | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut value as *mut u32 as *mut core::ffi::c_void),
                &mut size,
                std::ptr::null_mut(),
            )
            .ok()
            .map(|_| value)
        };
        let status = number(WINHTTP_QUERY_STATUS_CODE).ok_or_else(failed)?;
        let wait = number(WINHTTP_QUERY_RETRY_AFTER);
        let mut body = Vec::new();
        loop {
            let mut available = 0u32;
            if WinHttpQueryDataAvailable(request.0, &mut available).is_err() || available == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + available as usize, 0);
            let mut read = 0u32;
            if WinHttpReadData(request.0, body[start..].as_mut_ptr() as *mut _, available, &mut read).is_err() {
                body.truncate(start);
                break;
            }
            body.truncate(start + read as usize);
            if read == 0 || body.len() > MOST {
                break;
            }
        }
        Ok((status, body, wait))
    }
}

/// "2026-11-28T20:00:00.123456+00:00" (or "...Z") as seconds since 1970.
pub fn unix_seconds(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || !matches!(bytes[10], b'T' | b't' | b' ') || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let number = |from: usize, to: usize| -> Option<i64> { text.get(from..to)?.parse().ok() };
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    let mut rest = &text[19..];
    if rest.starts_with('.') {
        rest = rest[1..].trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest {
        "" | "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let digits: String = rest[1..].chars().filter(char::is_ascii_digit).collect();
            if digits.len() != 4 {
                return None;
            }
            let (hours, minutes): (i64, i64) = (digits[..2].parse().ok()?, digits[2..].parse().ok()?);
            sign * (hours * 3600 + minutes * 60)
        }
    };
    Some(days_since_1970(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// Days from 1970-01-01 to a date of the Gregorian calendar.
fn days_since_1970(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = (if year >= 0 { year } else { year - 399 }) / 400;
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_era_days - 719_468
}

/// Seconds since 1970, now.
pub fn now_seconds() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|now| now.as_secs() as i64).unwrap_or(0)
}
