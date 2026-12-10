//! The network and the sound, for the bar's tile that shows them: what Windows says about
//! the connection to the internet and about the speakers' volume, and word to the dock
//! whenever either changes.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, AtomicU32, Ordering};

use windows::core::{implement, Result, PCWSTR};
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler};
use windows::Win32::Foundation::{HWND, LPARAM, PROPERTYKEY, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
    MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::log;

#[derive(Clone, Debug, PartialEq)]
pub enum Network {
    /// No connection at all.
    None,
    Wired { internet: bool, name: String },
    /// Signal strength in bars, 0 to 5.
    Wireless { bars: u8, internet: bool, name: String },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sound {
    /// 0 to 1.
    pub level: f32,
    pub muted: bool,
}

static DOCK: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
static POSTED: AtomicBool = AtomicBool::new(false);
/// The default speakers changed: the dock watches the new ones when it hears of it.
static SPEAKERS_CHANGED: AtomicBool = AtomicBool::new(false);
static NETWORK_TOKEN: AtomicI64 = AtomicI64::new(0);

struct Audio {
    devices: IMMDeviceEnumerator,
    speakers: Option<IAudioEndpointVolume>,
    volume_watcher: IAudioEndpointVolumeCallback,
    device_watcher: IMMNotificationClient,
}

thread_local! {
    static AUDIO: RefCell<Option<Audio>> = const { RefCell::new(None) };
}

/// Tells the dock (once, until it has looked) that something changed. Called on Windows'
/// own threads as well.
fn changed() {
    let dock = DOCK.load(Ordering::SeqCst);
    if dock != 0 && !POSTED.swap(true, Ordering::SeqCst) {
        unsafe {
            let _ = PostMessageW(Some(HWND(dock as _)), MESSAGE.load(Ordering::SeqCst), WPARAM(0), LPARAM(0));
        }
    }
}

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeWatcher {
    _unused: u8,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeWatcher_Impl {
    fn OnNotify(&self, _data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        changed();
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceWatcher {
    _unused: u8,
}

impl IMMNotificationClient_Impl for DeviceWatcher_Impl {
    fn OnDeviceStateChanged(&self, _device: &PCWSTR, _state: DEVICE_STATE) -> Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _device: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _device: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _device: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eMultimedia {
            SPEAKERS_CHANGED.store(true, Ordering::SeqCst);
            changed();
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _device: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// Starts listening. `message` is posted to `dock` when the network or the sound changes.
/// COM must be set up on this thread (the dock's drawing does that).
pub fn start(dock: HWND, message: u32) {
    DOCK.store(dock.0 as isize, Ordering::SeqCst);
    MESSAGE.store(message, Ordering::SeqCst);
    let handler = NetworkStatusChangedEventHandler::new(|_| {
        changed();
        Ok(())
    });
    match NetworkInformation::NetworkStatusChanged(&handler) {
        Ok(token) => NETWORK_TOKEN.store(token, Ordering::SeqCst),
        Err(error) => log::warn(&format!("Network changes cannot be followed: {error}")),
    }
    let devices: Result<IMMDeviceEnumerator> = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) };
    match devices {
        Ok(devices) => {
            let device_watcher: IMMNotificationClient = DeviceWatcher { _unused: 0 }.into();
            unsafe {
                let _ = devices.RegisterEndpointNotificationCallback(&device_watcher);
            }
            let volume_watcher: IAudioEndpointVolumeCallback = VolumeWatcher { _unused: 0 }.into();
            AUDIO.with(|audio| *audio.borrow_mut() = Some(Audio { devices, speakers: None, volume_watcher, device_watcher }));
            watch_speakers();
        }
        Err(error) => log::warn(&format!("The sound cannot be followed: {error}")),
    }
}

/// Stops listening (at exit).
pub fn stop() {
    DOCK.store(0, Ordering::SeqCst);
    let token = NETWORK_TOKEN.swap(0, Ordering::SeqCst);
    if token != 0 {
        let _ = NetworkInformation::RemoveNetworkStatusChanged(token);
    }
    AUDIO.with(|audio| {
        if let Some(audio) = audio.borrow_mut().take() {
            unsafe {
                if let Some(speakers) = &audio.speakers {
                    let _ = speakers.UnregisterControlChangeNotify(&audio.volume_watcher);
                }
                let _ = audio.devices.UnregisterEndpointNotificationCallback(&audio.device_watcher);
            }
        }
    });
}

/// Follows the volume of the speakers Windows plays through now.
fn watch_speakers() {
    AUDIO.with(|audio| {
        let mut audio = audio.borrow_mut();
        let Some(audio) = audio.as_mut() else { return };
        unsafe {
            if let Some(old) = audio.speakers.take() {
                let _ = old.UnregisterControlChangeNotify(&audio.volume_watcher);
            }
            let speakers = audio
                .devices
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .and_then(|device| device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None));
            if let Ok(speakers) = speakers {
                let _ = speakers.RegisterControlChangeNotify(&audio.volume_watcher);
                audio.speakers = Some(speakers);
            }
        }
    });
}

/// The dock has heard of the latest change.
pub fn acknowledge() {
    POSTED.store(false, Ordering::SeqCst);
    if SPEAKERS_CHANGED.swap(false, Ordering::SeqCst) {
        watch_speakers();
    }
}

/// `HOTDOCK_NETWORK=offline`: the test program's way to see the tile without internet (a
/// cable in, nothing beyond it), whatever the connection really is.
static OFFLINE_SAMPLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Reads `HOTDOCK_NETWORK` (and takes it out of the environment).
pub fn take_sample() {
    if std::env::var_os("HOTDOCK_NETWORK").is_some_and(|value| value == "offline") {
        OFFLINE_SAMPLE.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    std::env::remove_var("HOTDOCK_NETWORK");
}

/// The connection Windows uses to reach the internet, as it is now.
pub fn network() -> Network {
    if OFFLINE_SAMPLE.load(std::sync::atomic::Ordering::SeqCst) {
        return Network::Wired { internet: false, name: "Ethernet".into() };
    }
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else { return Network::None };
    let internet = profile
        .GetNetworkConnectivityLevel()
        .map(|level| level == NetworkConnectivityLevel::InternetAccess)
        .unwrap_or(false);
    let name = profile.ProfileName().map(|name| name.to_string()).unwrap_or_default();
    if profile.IsWlanConnectionProfile().unwrap_or(false) {
        let bars = profile.GetSignalBars().and_then(|bars| bars.Value()).unwrap_or(0);
        Network::Wireless { bars, internet, name }
    } else {
        Network::Wired { internet, name }
    }
}

/// The speakers' volume, as it is now.
pub fn sound() -> Option<Sound> {
    AUDIO.with(|audio| {
        let audio = audio.borrow();
        let speakers = audio.as_ref()?.speakers.as_ref()?;
        unsafe {
            Some(Sound {
                level: speakers.GetMasterVolumeLevelScalar().ok()?,
                muted: speakers.GetMute().map(|muted| muted.as_bool()).unwrap_or(false),
            })
        }
    })
}

/// Sets the speakers' volume (0 to 1).
pub fn set_volume(level: f32) {
    AUDIO.with(|audio| {
        let audio = audio.borrow();
        if let Some(speakers) = audio.as_ref().and_then(|audio| audio.speakers.as_ref()) {
            unsafe {
                let _ = speakers.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
            }
        }
    });
}

/// Turns the volume up or down by `step` (0.02 is 2 percent), on whole percents.
pub fn change_volume(step: f32) {
    if let Some(sound) = sound() {
        let percent = ((sound.level + step) * 100.0).round();
        set_volume(percent / 100.0);
    }
}

/// The default speakers' volume control, found afresh (for the test program, which does
/// not listen for changes).
fn speakers_now() -> Option<IAudioEndpointVolume> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        devices.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

/// The speakers' exact volume (0 to 1), read directly.
pub fn speakers_level() -> Option<f32> {
    unsafe { speakers_now()?.GetMasterVolumeLevelScalar().ok() }
}

/// Puts the speakers' volume back to an exact level.
pub fn set_speakers_level(level: f32) {
    if let Some(speakers) = speakers_now() {
        unsafe {
            let _ = speakers.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
        }
    }
}
