//! The battery, as Windows reports it: how full, whether it charges or the computer is
//! plugged in, and whether Windows' energy saver is on. Read when Windows says the power
//! changed (the dock window's WM_POWERBROADCAST) and once a minute besides.

use std::sync::Mutex;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Power {
    /// 0 to 100; `None` without a battery (or when Windows does not know).
    pub percent: Option<u8>,
    /// The battery is being charged.
    pub charging: bool,
    /// On mains power (charging, or full).
    pub plugged: bool,
    /// Windows' energy saver (battery saver) is on.
    pub saver: bool,
    /// Minutes left on the battery, when Windows has a guess (not while plugged in).
    pub minutes_left: Option<u32>,
}

/// `HOTDOCK_BATTERY=sample:<list>`: made-up readings for the test program, one after the
/// other each time Windows "says" the power changed. Each is `<percent>[:charging][:plugged]
/// [:saver]` or `none`, separated by `;` (for example `78:charging;15;8;60:saver;none`).
static SAMPLES: Mutex<Option<(Vec<Power>, usize)>> = Mutex::new(None);

/// Reads `HOTDOCK_BATTERY` (and takes it out of the environment, so that a HotDock started
/// from this one does not see it). Returns whether there are samples.
pub fn take_samples() -> bool {
    let Some(value) = std::env::var_os("HOTDOCK_BATTERY") else { return false };
    std::env::remove_var("HOTDOCK_BATTERY");
    let Some(list) = value.to_str().and_then(|value| value.strip_prefix("sample:")) else { return false };
    let samples: Vec<Power> = list
        .split(';')
        .map(|one| {
            let mut parts = one.split(':');
            let percent = parts.next().and_then(|first| first.trim().parse::<u8>().ok()).map(|percent| percent.min(100));
            let mut power = Power { percent, ..Power::default() };
            for flag in parts {
                match flag.trim() {
                    "charging" => {
                        power.charging = true;
                        power.plugged = true;
                    }
                    "plugged" => power.plugged = true,
                    "saver" => power.saver = true,
                    _ => {}
                }
            }
            if power.percent.is_some() && !power.plugged {
                power.minutes_left = Some(u32::from(power.percent.unwrap_or(0)) * 4);
            }
            power
        })
        .collect();
    let any = !samples.is_empty();
    if let Ok(mut held) = SAMPLES.lock() {
        *held = any.then_some((samples, 0));
    }
    any
}

/// The next made-up reading, if there are samples (see `take_samples`).
pub fn next_sample() {
    if let Ok(mut held) = SAMPLES.lock() {
        if let Some((samples, at)) = held.as_mut() {
            *at = (*at + 1).min(samples.len() - 1);
        }
    }
}

/// Whether the readings are made up.
pub fn sampled() -> bool {
    SAMPLES.lock().map(|held| held.is_some()).unwrap_or(false)
}

/// The battery now.
pub fn read() -> Power {
    if let Ok(held) = SAMPLES.lock() {
        if let Some((samples, at)) = held.as_ref() {
            return samples[*at];
        }
    }
    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return Power::default();
    }
    // 128: no system battery; 255: unknown.
    let battery = status.BatteryFlag & 128 == 0 && status.BatteryFlag != 255 && status.BatteryLifePercent <= 100;
    let plugged = status.ACLineStatus == 1;
    Power {
        percent: battery.then_some(status.BatteryLifePercent),
        charging: battery && status.BatteryFlag & 8 != 0,
        plugged,
        saver: status.SystemStatusFlag == 1,
        minutes_left: (battery && !plugged && status.BatteryLifeTime != u32::MAX).then_some(status.BatteryLifeTime / 60),
    }
}
