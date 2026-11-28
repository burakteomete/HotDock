//! What is playing (music, videos): the media session Windows itself shows in its media
//! controls, for the bar's media tile. A thread of its own follows it, because asking for
//! the track's details and its cover takes a moment; the dock is told when there is news.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Foundation::TypedEventHandler;
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapBounds, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform,
    ColorManagementMode, ExifOrientationMode,
};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::IRandomAccessStreamReference;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::log;

/// How many pixels square a cover is kept at.
pub const COVER: u32 = 96;

/// The track being played (or paused).
#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    /// The playing app's id (as Windows groups its windows).
    pub app: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_previous: bool,
    pub can_next: bool,
    /// The cover, `COVER` pixels square (BGRA, premultiplied), when there is one.
    pub cover: Option<Vec<u8>>,
    /// How far into the track, and how long it is, in seconds, as of `at`.
    pub position: f64,
    pub length: f64,
    pub at: Instant,
}

pub enum Command {
    PlayPause,
    Next,
    Previous,
}

enum Work {
    Look,
    Do(Command),
}

static DOCK: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
static POSTED: AtomicBool = AtomicBool::new(false);
static NOW: Mutex<Option<Now>> = Mutex::new(None);
static WORK: Mutex<Option<Sender<Work>>> = Mutex::new(None);

/// Starts following what is playing. `message` is posted to `dock` when it changes.
pub fn start(dock: HWND, message: u32) {
    DOCK.store(dock.0 as isize, Ordering::SeqCst);
    MESSAGE.store(message, Ordering::SeqCst);
    let (sender, receiver) = channel();
    if let Ok(mut work) = WORK.lock() {
        *work = Some(sender.clone());
    }
    let started = std::thread::Builder::new().name("media".into()).spawn(move || follow(sender, receiver));
    if let Err(error) = started {
        log::warn(&format!("Media cannot be followed: {error}"));
    }
}

/// What is playing now, as last looked at.
pub fn now() -> Option<Now> {
    NOW.lock().ok().and_then(|now| now.clone())
}

/// The dock has seen the latest news.
pub fn acknowledge() {
    POSTED.store(false, Ordering::SeqCst);
}

/// Asks the playing app to play or pause, or to skip.
pub fn command(command: Command) {
    if let Some(work) = WORK.lock().ok().and_then(|work| work.clone()) {
        let _ = work.send(Work::Do(command));
    }
}

fn tell_dock() {
    let dock = DOCK.load(Ordering::SeqCst);
    if dock != 0 && !POSTED.swap(true, Ordering::SeqCst) {
        unsafe {
            let _ = PostMessageW(Some(HWND(dock as _)), MESSAGE.load(Ordering::SeqCst), WPARAM(0), LPARAM(0));
        }
    }
}

/// The session's events, kept so they can be taken back when the session changes.
struct Watched {
    session: Session,
    tokens: [i64; 3],
}

fn watch(session: &Session, work: &Sender<Work>) -> Watched {
    // Each event has its own argument type; the handlers ignore them.
    let tokens = [
        session
            .MediaPropertiesChanged(&TypedEventHandler::new({
                let work = work.clone();
                move |_, _| {
                    let _ = work.send(Work::Look);
                    Ok(())
                }
            }))
            .unwrap_or(0),
        session
            .PlaybackInfoChanged(&TypedEventHandler::new({
                let work = work.clone();
                move |_, _| {
                    let _ = work.send(Work::Look);
                    Ok(())
                }
            }))
            .unwrap_or(0),
        session
            .TimelinePropertiesChanged(&TypedEventHandler::new({
                let work = work.clone();
                move |_, _| {
                    let _ = work.send(Work::Look);
                    Ok(())
                }
            }))
            .unwrap_or(0),
    ];
    Watched { session: session.clone(), tokens }
}

fn unwatch(watched: Watched) {
    let [media, playback, timeline] = watched.tokens;
    let _ = watched.session.RemoveMediaPropertiesChanged(media);
    let _ = watched.session.RemovePlaybackInfoChanged(playback);
    let _ = watched.session.RemoveTimelinePropertiesChanged(timeline);
}

/// The media thread.
fn follow(work: Sender<Work>, receiver: Receiver<Work>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let manager = match Manager::RequestAsync().and_then(|request| request.join()) {
        Ok(manager) => manager,
        Err(error) => {
            log::warn(&format!("Windows' media sessions cannot be reached: {error}"));
            return;
        }
    };
    let _ = manager.CurrentSessionChanged(&TypedEventHandler::new({
        let work = work.clone();
        move |_, _| {
            let _ = work.send(Work::Look);
            Ok(())
        }
    }));
    let _ = manager.SessionsChanged(&TypedEventHandler::new({
        let work = work.clone();
        move |_, _| {
            let _ = work.send(Work::Look);
            Ok(())
        }
    }));
    let mut watched: Option<Watched> = None;
    let mut cover: Option<(String, Option<Vec<u8>>)> = None;
    let mut next = Some(Work::Look);
    // Looks still due (a moment after a button: apps, browsers above all, tell of the new
    // track late), and when the last look was. While something plays it is looked at every
    // few seconds as well, since not every app tells of every change.
    let mut due: Vec<Instant> = Vec::new();
    let mut looked = Instant::now();
    loop {
        let job = match next.take() {
            Some(job) => job,
            None => {
                let every = watched.as_ref().map(|_| looked + Duration::from_secs(2));
                match due.iter().copied().chain(every).min() {
                    None => match receiver.recv() {
                        Ok(job) => job,
                        Err(_) => break,
                    },
                    Some(when) => match receiver.recv_timeout(when.saturating_duration_since(Instant::now())) {
                        Ok(job) => job,
                        Err(RecvTimeoutError::Timeout) => Work::Look,
                        Err(RecvTimeoutError::Disconnected) => break,
                    },
                }
            }
        };
        match job {
            Work::Look => {
                let now = Instant::now();
                due.retain(|when| *when > now);
                looked = now;
                // Events come in bunches: one look for all of them.
                std::thread::sleep(Duration::from_millis(40));
                while let Ok(more) = receiver.try_recv() {
                    if let Work::Do(command) = more {
                        next = Some(Work::Do(command));
                        break;
                    }
                }
                let session = manager.GetCurrentSession().ok();
                let same = match (&session, &watched) {
                    (Some(session), Some(watched)) => *session == watched.session,
                    (None, None) => true,
                    _ => false,
                };
                if !same {
                    if let Some(old) = watched.take() {
                        unwatch(old);
                    }
                    watched = session.as_ref().map(|session| watch(session, &work));
                }
                let found = session.as_ref().and_then(|session| read(session, &mut cover));
                let changed = NOW.lock().map(|mut now| {
                    // A moment later is not news by itself.
                    let news = match (&*now, &found) {
                        (Some(old), Some(new)) => {
                            old.title != new.title
                                || old.artist != new.artist
                                || old.app != new.app
                                || old.playing != new.playing
                                || old.can_next != new.can_next
                                || old.can_previous != new.can_previous
                                || old.cover != new.cover
                                || (old.length - new.length).abs() > 0.5
                                || (expected(old) - new.position).abs() > 1.5
                        }
                        (None, None) => false,
                        _ => true,
                    };
                    *now = found;
                    news
                });
                if changed.unwrap_or(false) {
                    tell_dock();
                }
            }
            Work::Do(command) => {
                if let Some(watched) = &watched {
                    let asked = match command {
                        Command::PlayPause => watched.session.TryTogglePlayPauseAsync(),
                        Command::Next => watched.session.TrySkipNextAsync(),
                        Command::Previous => watched.session.TrySkipPreviousAsync(),
                    };
                    let _ = asked.and_then(|asked| asked.join());
                }
                let now = Instant::now();
                due.extend([now + Duration::from_millis(350), now + Duration::from_millis(1200)]);
                next = Some(Work::Look);
            }
        }
    }
}

/// Where the track would be now, had it gone on as `now` says.
pub fn expected(now: &Now) -> f64 {
    let gone = if now.playing { now.at.elapsed().as_secs_f64() } else { 0.0 };
    (now.position + gone).min(now.length.max(now.position))
}

/// Reads a session's track. `cover` keeps the last cover with the track it belongs to.
fn read(session: &Session, cover: &mut Option<(String, Option<Vec<u8>>)>) -> Option<Now> {
    let app = session.SourceAppUserModelId().ok()?.to_string();
    let properties = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let title = properties.Title().map(|text| text.to_string()).unwrap_or_default();
    // Some apps leave the artist empty and name the album's artist only.
    let text = |value: windows::core::Result<windows::core::HSTRING>| value.map(|text| text.to_string()).unwrap_or_default();
    let mut artist = text(properties.Artist());
    if artist.trim().is_empty() {
        artist = text(properties.AlbumArtist());
    }
    let info = session.GetPlaybackInfo().ok()?;
    let playing = info.PlaybackStatus().map(|status| status == Status::Playing).unwrap_or(false);
    let controls = info.Controls().ok();
    let can = |test: fn(&windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackControls) -> windows::core::Result<bool>| {
        controls.as_ref().and_then(|controls| test(controls).ok()).unwrap_or(false)
    };
    let (can_previous, can_next) = (can(|c| c.IsPreviousEnabled()), can(|c| c.IsNextEnabled()));

    // The timeline says where the track was when it was last told; since then it has
    // gone on if it plays.
    let (mut position, mut length) = (0.0, 0.0);
    if let Ok(timeline) = session.GetTimelineProperties() {
        let seconds = |span: windows::core::Result<windows::Foundation::TimeSpan>| span.map(|span| span.Duration as f64 / 1e7).unwrap_or(0.0);
        let start = seconds(timeline.StartTime());
        length = (seconds(timeline.EndTime()) - start).max(0.0);
        position = (seconds(timeline.Position()) - start).max(0.0);
        if playing {
            if let Ok(updated) = timeline.LastUpdatedTime() {
                let now = unsafe { GetSystemTimeAsFileTime() };
                let now = ((now.dwHighDateTime as i64) << 32) | now.dwLowDateTime as i64;
                let since = (now - updated.UniversalTime) as f64 / 1e7;
                if (0.0..86_400.0).contains(&since) {
                    position += since;
                }
            }
        }
        if length > 0.0 {
            position = position.min(length);
        }
    }

    let key = format!("{app}\n{title}\n{artist}");
    let picture = match cover {
        Some((known, picture)) if *known == key => picture.clone(),
        _ => {
            let picture = properties.Thumbnail().ok().and_then(|reference| decode(&reference));
            *cover = Some((key, picture.clone()));
            picture
        }
    };
    Some(Now { app, title, artist, playing, can_previous, can_next, cover: picture, position, length, at: Instant::now() })
}

/// The cover as `COVER` pixels square: the shorter side fills it, the middle of the longer
/// side is kept.
fn decode(reference: &IRandomAccessStreamReference) -> Option<Vec<u8>> {
    let stream = reference.OpenReadAsync().ok()?.join().ok()?;
    let decoder = BitmapDecoder::CreateAsync(&stream).ok()?.join().ok()?;
    let (width, height) = (decoder.PixelWidth().ok()?, decoder.PixelHeight().ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    let scale = COVER as f64 / width.min(height) as f64;
    let scaled = |side: u32| ((side as f64 * scale).round() as u32).max(COVER);
    let (scaled_width, scaled_height) = (scaled(width), scaled(height));
    let transform = BitmapTransform::new().ok()?;
    transform.SetScaledWidth(scaled_width).ok()?;
    transform.SetScaledHeight(scaled_height).ok()?;
    transform.SetInterpolationMode(BitmapInterpolationMode::Fant).ok()?;
    transform
        .SetBounds(BitmapBounds { X: (scaled_width - COVER) / 2, Y: (scaled_height - COVER) / 2, Width: COVER, Height: COVER })
        .ok()?;
    let pixels = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &transform,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )
        .ok()?
        .join()
        .ok()?
        .DetachPixelData()
        .ok()?
        .to_vec();
    (pixels.len() == (COVER * COVER * 4) as usize).then_some(pixels)
}

/// What is playing, looked at once from this thread (for the test program).
pub fn look_once() -> Option<Now> {
    let manager = Manager::RequestAsync().ok()?.join().ok()?;
    let session = manager.GetCurrentSession().ok()?;
    read(&session, &mut None)
}
