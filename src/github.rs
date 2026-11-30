//! The GitHub activity tile: the contribution calendar of the account a key belongs to, as
//! GitHub shows it on the profile page: today, this week (from Monday), the streak, and the
//! last weeks as a small grid.
//!
//! The key is the user's own. They make it on GitHub (a fine-grained key that can read
//! public repositories is enough) and paste it into the settings window; the dock keeps it
//! encrypted with Windows' data protection for this user (DPAPI) in a file of its own, never
//! in the settings and never in the log, and holds it in memory only for the moment of a
//! request. Only api.github.com is asked. The tile is off unless the user adds it.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, LocalFree, HLOCAL, HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts, INTERNET_DEFAULT_HTTPS_PORT,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::log;

/// How often the calendar is asked for while all is well (it changes slowly).
const EVERY: Duration = Duration::from_secs(600);
/// After a failure: 2, 4, 8, 16, then every 30 minutes.
const FIRST_RETRY: Duration = Duration::from_secs(120);
const LAST_RETRY: Duration = Duration::from_secs(1800);
/// A click asks again, but not more often than this.
const CLICK_GAP: Duration = Duration::from_secs(5);
/// The most of an answer that is read.
const MOST: usize = 512 * 1024;
/// How many weeks the tile can show (the widened grid).
pub const WEEKS: usize = 19;

/// Mixed into the encryption, so that the file is of no use to another program that asks
/// Windows to decrypt "something of this user's".
const ENTROPY: &[u8] = b"HotDock GitHub key";

#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub login: String,
    pub today: u32,
    pub week: u32,
    pub streak: u32,
    /// The last `WEEKS` weeks, Monday first, the current week last; `None` for days still
    /// to come.
    pub weeks: Vec<[Option<u32>; 7]>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// No key has been given.
    NoKey,
    Waiting,
    Shown(Activity),
    /// GitHub refused the key; it is not tried again until a new one is given.
    Rejected,
    /// No answer, or one that could not be read; asked again later.
    Failed(String),
}

enum Work {
    Now,
    Stop,
}

static DOCK: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
static POSTED: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<State> = Mutex::new(State::Waiting);
static WORK: Mutex<Option<Sender<Work>>> = Mutex::new(None);
static LAST_CLICK: Mutex<Option<Instant>> = Mutex::new(None);

/// Starts following the calendar; the dock hears of every change with `message`.
pub fn start(dock: HWND, message: u32) {
    DOCK.store(dock.0 as isize, Ordering::SeqCst);
    MESSAGE.store(message, Ordering::SeqCst);
    let mut work = WORK.lock().unwrap_or_else(|e| e.into_inner());
    if work.is_some() {
        return;
    }
    let (sender, receiver) = channel();
    *work = Some(sender);
    std::thread::spawn(move || follow(receiver));
}

/// For the test program: a made-up calendar, without a key or the network.
pub fn show_sample(dock: HWND, message: u32) {
    DOCK.store(dock.0 as isize, Ordering::SeqCst);
    MESSAGE.store(message, Ordering::SeqCst);
    // A busy calendar (the Gallery's pictures are taken of it): this week Monday to
    // Thursday 9, 11, 11 and 6 (today), every one of the last 23 days with something, and
    // before that a day off here and there.
    let shown = (WEEKS - 1) * 7 + 4;
    let this_week = [9, 11, 11, 6];
    let mut weeks = Vec::new();
    for week in 0..WEEKS {
        let mut days = [None; 7];
        for (day, slot) in days.iter_mut().enumerate() {
            let index = week * 7 + day;
            if index >= shown {
                continue;
            }
            let from_end = shown - 1 - index;
            let count = if from_end < 4 {
                this_week[3 - from_end]
            } else if from_end < 23 {
                1 + (index * 7 + 3) % 9
            } else if from_end == 23 || (index * 5 + 2) % 6 == 0 {
                0
            } else {
                (index * 7 + 3) % 10
            };
            *slot = Some(count as u32);
        }
        weeks.push(days);
    }
    set(State::Shown(Activity { login: "sample".into(), today: 6, week: 37, streak: 23, weeks }));
}

pub fn stop() {
    if let Some(work) = WORK.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = work.send(Work::Stop);
    }
}

pub fn state() -> State {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The dock has read the state; the next change may be told again.
pub fn acknowledge() {
    POSTED.store(false, Ordering::SeqCst);
}

/// A click on the tile: ask again now (not more often than every few seconds).
pub fn again() {
    let mut last = LAST_CLICK.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|last| last.elapsed() < CLICK_GAP) {
        return;
    }
    *last = Some(Instant::now());
    poke();
}

fn poke() {
    if let Some(work) = WORK.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = work.send(Work::Now);
    }
}

fn set(state: State) {
    let mut kept = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if *kept == state {
        return;
    }
    *kept = state;
    drop(kept);
    let dock = DOCK.load(Ordering::SeqCst);
    if dock != 0 && !POSTED.swap(true, Ordering::SeqCst) {
        unsafe {
            let _ = PostMessageW(Some(HWND(dock as _)), MESSAGE.load(Ordering::SeqCst), WPARAM(0), LPARAM(0));
        }
    }
}

fn follow(work: Receiver<Work>) {
    let mut retry = FIRST_RETRY;
    loop {
        let wait = match load_key() {
            None => {
                set(State::NoKey);
                None
            }
            Some(mut key) => {
                if !matches!(state(), State::Shown(_)) {
                    set(State::Waiting);
                }
                let asked = ask(&key);
                forget(&mut key);
                match asked {
                    Ok((200, body)) => match read(&body) {
                        Some(activity) => {
                            retry = FIRST_RETRY;
                            set(State::Shown(activity));
                            Some(EVERY)
                        }
                        None => {
                            log::warn("GitHub activity: the answer could not be read.");
                            set(State::Failed("unreadable".into()));
                            Some(next(&mut retry))
                        }
                    },
                    Ok((401, _)) => {
                        log::warn("GitHub activity: GitHub refused the key.");
                        set(State::Rejected);
                        None
                    }
                    Ok((status, _)) => {
                        log::warn(&format!("GitHub activity: GitHub answered {status}."));
                        set(State::Failed(format!("HTTP {status}")));
                        Some(next(&mut retry))
                    }
                    Err(code) => {
                        log::warn(&format!("GitHub activity: no answer (error {code})."));
                        set(State::Failed(format!("error {code}")));
                        Some(next(&mut retry))
                    }
                }
            }
        };
        let got = match wait {
            Some(wait) => work.recv_timeout(wait),
            None => work.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match got {
            Ok(Work::Now) | Err(RecvTimeoutError::Timeout) => {}
            Ok(Work::Stop) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn next(retry: &mut Duration) -> Duration {
    let now = *retry;
    *retry = (*retry * 2).min(LAST_RETRY);
    now
}

// ------------------------------------------------------------------------------- the key

fn key_file() -> std::path::PathBuf {
    crate::paths::data_dir().join("github.key")
}

/// Whether a key is kept.
pub fn has_key() -> bool {
    key_file().exists()
}

/// Keeps a key the user pasted (encrypted for this user), then asks GitHub with it. The
/// key is wiped from `key` either way. What is pasted must look like a key: printable
/// characters only, no spaces.
pub fn save_key(key: &mut String) -> Result<(), &'static str> {
    let trimmed = key.trim().to_owned();
    forget(key);
    let mut trimmed = trimmed;
    let looks_right = (20..=255).contains(&trimmed.len()) && trimmed.bytes().all(|byte| byte.is_ascii_graphic());
    if !looks_right {
        forget(&mut trimmed);
        return Err("not a key");
    }
    let sealed = protect(trimmed.as_bytes());
    forget(&mut trimmed);
    let sealed = sealed.ok_or("could not be encrypted")?;
    std::fs::write(key_file(), sealed).map_err(|_| "could not be written")?;
    log::info("GitHub key saved (encrypted).");
    set(State::Waiting);
    poke();
    Ok(())
}

/// Forgets the key: the file goes, and the tile asks for a new one.
pub fn forget_key() {
    let _ = std::fs::remove_file(key_file());
    log::info("GitHub key removed.");
    set(State::NoKey);
    poke();
}

fn load_key() -> Option<String> {
    let sealed = std::fs::read(key_file()).ok()?;
    let mut open = unprotect(&sealed)?;
    let key = String::from_utf8(open.clone()).ok();
    for byte in open.iter_mut() {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    key
}

/// Encrypts with Windows' data protection, for this user on this machine.
fn protect(data: &[u8]) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let entropy = CRYPT_INTEGER_BLOB { cbData: ENTROPY.len() as u32, pbData: ENTROPY.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(&input, PCWSTR::null(), Some(&entropy as *const _), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output).ok()?;
        let sealed = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData as _)));
        Some(sealed)
    }
}

fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let entropy = CRYPT_INTEGER_BLOB { cbData: ENTROPY.len() as u32, pbData: ENTROPY.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&input, None, Some(&entropy as *const _), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output).ok()?;
        let slice = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let open = slice.to_vec();
        for byte in slice.iter_mut() {
            std::ptr::write_volatile(byte, 0);
        }
        let _ = LocalFree(Some(HLOCAL(output.pbData as _)));
        Some(open)
    }
}

/// For the test program: whether a made-up value goes through the encryption and back.
pub fn sealing_works() -> bool {
    let made_up = b"not-a-real-key-just-for-the-test-0123456789";
    protect(made_up).and_then(|sealed| (sealed != made_up).then(|| unprotect(&sealed)).flatten()).is_some_and(|open| open == made_up)
}

/// Overwrites the key in memory once it is no longer needed.
fn forget(key: &mut String) {
    // SAFETY: zero bytes are valid UTF-8.
    unsafe {
        for byte in key.as_bytes_mut() {
            std::ptr::write_volatile(byte, 0);
        }
    }
    key.clear();
}

// --------------------------------------------------------------------------- the request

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

const QUERY: &str = r#"{"query":"query { viewer { login contributionsCollection { contributionCalendar { weeks { contributionDays { date contributionCount } } } } } }"}"#;

/// `POST https://api.github.com/graphql` through Windows' own HTTP stack (certificates are
/// checked as usual; nothing here turns that off). Returns the status and the body, or
/// Windows' error code if there was no answer.
fn ask(key: &str) -> Result<(u32, Vec<u8>), u32> {
    let failed = || unsafe { GetLastError().0 };
    unsafe {
        let session = Handle(WinHttpOpen(w!("HotDock"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(failed());
        }
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 20_000);
        let connection = Handle(WinHttpConnect(session.0, w!("api.github.com"), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if connection.0.is_null() {
            return Err(failed());
        }
        let request = Handle(WinHttpOpenRequest(connection.0, w!("POST"), w!("/graphql"), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if request.0.is_null() {
            return Err(failed());
        }
        let mut headers: Vec<u16> = format!(
            "Authorization: bearer {key}\r\nUser-Agent: HotDock\r\nContent-Type: application/json\r\nAccept: application/json\r\n"
        )
        .encode_utf16()
        .collect();
        let body = QUERY.as_bytes();
        let sent = WinHttpSendRequest(request.0, Some(&headers), Some(body.as_ptr() as *const _), body.len() as u32, body.len() as u32, 0);
        for unit in headers.iter_mut() {
            std::ptr::write_volatile(unit, 0);
        }
        sent.map_err(|_| failed())?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|_| failed())?;
        let mut status = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut core::ffi::c_void),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(|_| failed())?;
        let mut answer = Vec::new();
        loop {
            let mut available = 0u32;
            if WinHttpQueryDataAvailable(request.0, &mut available).is_err() || available == 0 {
                break;
            }
            let start = answer.len();
            answer.resize(start + available as usize, 0);
            let mut read = 0u32;
            if WinHttpReadData(request.0, answer[start..].as_mut_ptr() as *mut _, available, &mut read).is_err() {
                answer.truncate(start);
                break;
            }
            answer.truncate(start + read as usize);
            if read == 0 || answer.len() > MOST {
                break;
            }
        }
        Ok((status, answer))
    }
}

#[derive(Deserialize)]
struct Answer {
    data: Option<Data>,
}

#[derive(Deserialize)]
struct Data {
    viewer: Viewer,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Viewer {
    login: String,
    contributions_collection: Collection,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Collection {
    contribution_calendar: Calendar,
}

#[derive(Deserialize)]
struct Calendar {
    weeks: Vec<Week>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Week {
    contribution_days: Vec<Day>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Day {
    date: String,
    contribution_count: u32,
}

/// The calendar as the tile shows it, counted on this machine's calendar: today, the week
/// from Monday, the streak (from yesterday if there is nothing yet today) and the grid.
fn read(body: &[u8]) -> Option<Activity> {
    let answer: Answer = serde_json::from_slice(body).ok()?;
    let viewer = answer.data?.viewer;
    let days: Vec<Day> = viewer.contributions_collection.contribution_calendar.weeks.into_iter().flat_map(|week| week.contribution_days).collect();
    if days.is_empty() {
        return None;
    }
    let now = unsafe { GetLocalTime() };
    let today_name = format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay);
    let today = days.iter().position(|day| day.date == today_name).unwrap_or(days.len() - 1);
    let weekday = (now.wDayOfWeek as usize + 6) % 7;
    let count = |index: isize| if index < 0 { 0 } else { days.get(index as usize).map_or(0, |day| day.contribution_count) };
    let today = today as isize;
    let week = (today - weekday as isize..=today).map(count).sum();
    let mut from = if count(today) == 0 { today - 1 } else { today };
    let mut streak = 0;
    while from >= 0 && count(from) > 0 {
        streak += 1;
        from -= 1;
    }
    let start = today - weekday as isize - 7 * (WEEKS as isize - 1);
    let weeks = (0..WEEKS)
        .map(|column| {
            let mut slots = [None; 7];
            for (row, slot) in slots.iter_mut().enumerate() {
                let index = start + (column * 7 + row) as isize;
                if index <= today {
                    *slot = Some(count(index));
                }
            }
            slots
        })
        .collect();
    Some(Activity { login: viewer.login, today: count(today), week, streak, weeks })
}
