//! The machine's own readings, for the bar's system tile: how busy the processor is, how
//! much memory is in use, and how warm the graphics card is (the temperature Windows' Task
//! Manager shows, which the graphics driver reports). A thread of its own takes them every
//! two seconds; the dock is told when what the tile shows changes.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::Duration;

use windows::Wdk::Graphics::Direct3D::{
    D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo, D3DKMT_ADAPTER_PERFDATA, D3DKMT_CLOSEADAPTER,
    D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYADAPTERINFO, KMTQAITYPE_ADAPTERPERFDATA,
};
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::log;

const EVERY: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// How busy the processor was over the last moment, and how much memory is in use,
    /// both 0 to 100.
    pub cpu: f32,
    pub ram: f32,
    /// Memory in use and in all, in gigabytes.
    pub ram_used: f64,
    pub ram_total: f64,
    /// The graphics card's temperature in °C, if its driver tells it.
    pub gpu: Option<f32>,
    pub gpu_name: String,
}

impl Reading {
    /// What the tile shows, in whole numbers: a change in these is news.
    fn shown(&self) -> (i32, i32, Option<i32>) {
        (self.cpu.round() as i32, self.ram.round() as i32, self.gpu.map(|gpu| gpu.round() as i32))
    }
}

static DOCK: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
static POSTED: AtomicBool = AtomicBool::new(false);
static READING: Mutex<Option<Reading>> = Mutex::new(None);
static WORK: Mutex<Option<Sender<()>>> = Mutex::new(None);

/// Starts taking readings. `message` is posted to `dock` when what the tile shows changes.
pub fn start(dock: HWND, message: u32) {
    DOCK.store(dock.0 as isize, Ordering::SeqCst);
    MESSAGE.store(message, Ordering::SeqCst);
    let (sender, receiver) = channel();
    if let Ok(mut work) = WORK.lock() {
        *work = Some(sender);
    }
    let started = std::thread::Builder::new().name("system".into()).spawn(move || follow(receiver));
    if let Err(error) = started {
        log::warn(&format!("System readings cannot be taken: {error}"));
    }
}

pub fn stop() {
    if let Some(work) = WORK.lock().ok().and_then(|mut work| work.take()) {
        let _ = work.send(());
    }
}

/// The latest readings, once there are any.
pub fn reading() -> Option<Reading> {
    READING.lock().ok().and_then(|reading| reading.clone())
}

/// The dock has seen the latest news.
pub fn acknowledge() {
    POSTED.store(false, Ordering::SeqCst);
}

/// One reading taken right now, for the test program (the processor over half a second).
pub fn take_once() -> Reading {
    let mut cpu = Processor::default();
    cpu.busy();
    std::thread::sleep(Duration::from_millis(500));
    let busy = cpu.busy().unwrap_or(0.0);
    let mut card = Card::find();
    let (ram, ram_used, ram_total) = memory();
    let reading = Reading {
        cpu: busy,
        ram,
        ram_used,
        ram_total,
        gpu: card.as_mut().and_then(Card::temperature),
        gpu_name: card.as_ref().map(|card| card.name.clone()).unwrap_or_default(),
    };
    if let Some(card) = card {
        card.close();
    }
    reading
}

fn follow(work: Receiver<()>) {
    let mut processor = Processor::default();
    processor.busy();
    let mut card = Card::find();
    match &card {
        Some(card) => log::info(&format!("System tile: graphics card {}.", card.name)),
        None => log::info("System tile: no graphics card whose temperature can be read."),
    }
    loop {
        match work.recv_timeout(EVERY) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let (ram, ram_used, ram_total) = memory();
        let reading = Reading {
            cpu: processor.busy().unwrap_or(0.0),
            ram,
            ram_used,
            ram_total,
            gpu: card.as_mut().and_then(Card::temperature),
            gpu_name: card.as_ref().map(|card| card.name.clone()).unwrap_or_default(),
        };
        let news = READING.lock().map(|mut kept| {
            let news = kept.as_ref().map(Reading::shown) != Some(reading.shown());
            *kept = Some(reading);
            news
        });
        let dock = DOCK.load(Ordering::SeqCst);
        if news.unwrap_or(false) && dock != 0 && !POSTED.swap(true, Ordering::SeqCst) {
            unsafe {
                let _ = PostMessageW(Some(HWND(dock as _)), MESSAGE.load(Ordering::SeqCst), WPARAM(0), LPARAM(0));
            }
        }
    }
    if let Some(card) = card {
        card.close();
    }
}

/// The processor's time so far: idle, and all of it.
#[derive(Default)]
struct Processor {
    last: Option<(u64, u64)>,
}

impl Processor {
    /// How busy it was since the last call (0 to 100); `None` the first time.
    fn busy(&mut self) -> Option<f32> {
        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
        let ticks = |time: FILETIME| ((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64;
        // Kernel time includes the idle time.
        let now = (ticks(idle), ticks(kernel) + ticks(user));
        let before = self.last.replace(now)?;
        let (idle, all) = (now.0.saturating_sub(before.0), now.1.saturating_sub(before.1));
        (all > 0).then(|| (100.0 * (1.0 - idle as f64 / all as f64)).clamp(0.0, 100.0) as f32)
    }
}

/// Memory in use: as a share (0 to 100), and in use and in all in gigabytes.
fn memory() -> (f32, f64, f64) {
    let mut status = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() || status.ullTotalPhys == 0 {
        return (0.0, 0.0, 0.0);
    }
    let gigabyte = 1024.0 * 1024.0 * 1024.0;
    let used = status.ullTotalPhys.saturating_sub(status.ullAvailPhys) as f64;
    ((100.0 * used / status.ullTotalPhys as f64) as f32, used / gigabyte, status.ullTotalPhys as f64 / gigabyte)
}

/// The graphics card with the most memory of its own (the one games use), opened for its
/// performance data.
struct Card {
    adapter: u32,
    name: String,
}

impl Card {
    fn find() -> Option<Card> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
            let mut best: Option<(usize, windows::Win32::Foundation::LUID, String)> = None;
            for index in 0.. {
                let Ok(adapter) = factory.EnumAdapters1(index) else { break };
                let Ok(desc) = adapter.GetDesc1() else { continue };
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                if best.as_ref().is_none_or(|(memory, _, _)| desc.DedicatedVideoMemory > *memory) {
                    let end = desc.Description.iter().position(|&unit| unit == 0).unwrap_or(desc.Description.len());
                    best = Some((desc.DedicatedVideoMemory, desc.AdapterLuid, String::from_utf16_lossy(&desc.Description[..end])));
                }
            }
            let (_, luid, name) = best?;
            let mut open = D3DKMT_OPENADAPTERFROMLUID { AdapterLuid: luid, hAdapter: 0 };
            if !D3DKMTOpenAdapterFromLuid(&mut open).is_ok() || open.hAdapter == 0 {
                return None;
            }
            Some(Card { adapter: open.hAdapter, name: name.trim().to_owned() })
        }
    }

    /// Its temperature in °C, if the driver reports one (in tenths of a degree).
    fn temperature(&mut self) -> Option<f32> {
        let mut data = D3DKMT_ADAPTER_PERFDATA { PhysicalAdapterIndex: 0, ..Default::default() };
        let mut query = D3DKMT_QUERYADAPTERINFO {
            hAdapter: self.adapter,
            Type: KMTQAITYPE_ADAPTERPERFDATA,
            pPrivateDriverData: &mut data as *mut _ as *mut core::ffi::c_void,
            PrivateDriverDataSize: std::mem::size_of::<D3DKMT_ADAPTER_PERFDATA>() as u32,
        };
        let asked = unsafe { D3DKMTQueryAdapterInfo(&mut query) };
        (asked.is_ok() && data.Temperature > 0).then(|| data.Temperature as f32 / 10.0)
    }

    fn close(self) {
        let close = D3DKMT_CLOSEADAPTER { hAdapter: self.adapter };
        unsafe {
            let _ = D3DKMTCloseAdapter(&close);
        }
    }
}
