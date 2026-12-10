//! The few words the dock itself shows, in Turkish or English: after the Windows display
//! language, or as chosen on the Preferences page.

use std::sync::atomic::{AtomicU8, Ordering};

use windows::core::{w, PCWSTR};
use windows::Win32::Globalization::GetUserDefaultUILanguage;

/// The Preferences page's language: 0 as Windows, 1 Turkish, 2 English.
static CHOICE: AtomicU8 = AtomicU8::new(0);

pub fn set_language(choice: u8) {
    CHOICE.store(choice.min(2), Ordering::SeqCst);
}

fn turkish() -> bool {
    match CHOICE.load(Ordering::SeqCst) {
        1 => true,
        2 => false,
        // The low ten bits are the language; 0x1F is Turkish.
        _ => unsafe { GetUserDefaultUILanguage() & 0x3FF == 0x1F },
    }
}

/// The locale dates and times are written in: the user's own, unless a language was chosen.
pub fn locale() -> PCWSTR {
    match CHOICE.load(Ordering::SeqCst) {
        1 => w!("tr-TR"),
        2 => w!("en-US"),
        _ => PCWSTR::null(),
    }
}

pub fn start() -> &'static str {
    if turkish() { "Başlat" } else { "Start" }
}

pub fn search() -> &'static str {
    if turkish() { "Ara" } else { "Search" }
}

pub fn pin() -> &'static str {
    if turkish() { "Dock'a sabitle" } else { "Pin to dock" }
}

pub fn unpin() -> &'static str {
    if turkish() { "Sabitlemeyi kaldır" } else { "Unpin from dock" }
}

pub fn close_window() -> &'static str {
    if turkish() { "Pencereyi kapat" } else { "Close window" }
}

pub fn close_all_windows() -> &'static str {
    if turkish() { "Tüm pencereleri kapat" } else { "Close all windows" }
}

pub fn task_manager() -> &'static str {
    if turkish() { "Görev Yöneticisi" } else { "Task Manager" }
}

pub fn quit() -> &'static str {
    if turkish() { "HotDock'u kapat" } else { "Quit HotDock" }
}

pub fn recent() -> &'static str {
    if turkish() { "En Son" } else { "Recent" }
}

pub fn frequent() -> &'static str {
    if turkish() { "Sık Kullanılan" } else { "Frequent" }
}

pub fn tasks() -> &'static str {
    if turkish() { "Görevler" } else { "Tasks" }
}

pub fn pinned() -> &'static str {
    if turkish() { "Sabit" } else { "Pinned" }
}

pub fn show_hidden_icons() -> &'static str {
    if turkish() { "Gizli simgeleri göster" } else { "Show hidden icons" }
}

pub fn no_icons() -> &'static str {
    if turkish() { "Simge yok" } else { "No icons" }
}

pub fn not_connected() -> &'static str {
    if turkish() { "Bağlı değil" } else { "Not connected" }
}

pub fn no_internet() -> &'static str {
    if turkish() { "internet yok" } else { "no internet" }
}

pub fn no_speakers() -> &'static str {
    if turkish() { "Ses aygıtı yok" } else { "No audio device" }
}

pub fn muted() -> &'static str {
    if turkish() { "Ses kapalı" } else { "Muted" }
}

pub fn volume(percent: u32) -> String {
    if turkish() { format!("Ses %{percent}") } else { format!("Volume {percent}%") }
}

pub fn nothing_playing() -> &'static str {
    if turkish() { "Hiçbir şey çalmıyor" } else { "Nothing playing" }
}

pub fn claude_usage() -> &'static str {
    if turkish() { "Claude kullanımı" } else { "Claude usage" }
}

pub fn session() -> &'static str {
    if turkish() { "Oturum" } else { "Session" }
}

pub fn weekly() -> &'static str {
    if turkish() { "Haftalık" } else { "Weekly" }
}

pub fn percent(value: u32) -> String {
    if turkish() { format!("%{value}") } else { format!("{value}%") }
}

pub fn open_claude_code() -> &'static str {
    if turkish() { "Claude Code'u aç" } else { "Open Claude Code" }
}

pub fn connecting() -> &'static str {
    if turkish() { "Bağlanıyor…" } else { "Connecting…" }
}

/// How long until something, shortly: "25dk", "2s 18dk", "3g 4s".
pub fn time_left(seconds: i64) -> String {
    let minutes = (seconds.max(0) + 59) / 60;
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    let (d, h, m) = if turkish() { ("g", "s", "dk") } else { ("d", "h", "m") };
    if days > 0 {
        format!("{days}{d} {hours}{h}")
    } else if hours > 0 {
        format!("{hours}{h} {minutes}{m}")
    } else {
        format!("{minutes}{m}")
    }
}

/// When the two limits start afresh (either may be unknown).
pub fn claude_resets(session: Option<String>, weekly: Option<String>) -> String {
    let unknown = || "—".to_owned();
    if turkish() {
        format!("Sıfırlanma: oturum {}  ·  haftalık {}", session.unwrap_or_else(unknown), weekly.unwrap_or_else(unknown))
    } else {
        format!("Resets: session in {}  ·  weekly in {}", session.unwrap_or_else(unknown), weekly.unwrap_or_else(unknown))
    }
}

pub fn claude_expired() -> &'static str {
    if turkish() {
        "Claude Code oturumunun süresi doldu; tıklayınca Claude Code açılır ve oturumu yeniler"
    } else {
        "Claude Code's sign-in has run out; a click opens Claude Code, which renews it"
    }
}

pub fn claude_signed_out() -> &'static str {
    if turkish() {
        "Bu bilgisayarda Claude Code'da oturum açık değil; tıklayınca Claude Code açılır"
    } else {
        "Claude Code is not signed in on this computer; a click opens Claude Code"
    }
}

pub fn claude_offline() -> &'static str {
    if turkish() { "Kullanım alınamadı: bağlantı yok" } else { "Usage unavailable: no connection" }
}

pub fn claude_busy() -> &'static str {
    if turkish() { "Kullanım alınamadı: çok sık soruldu, biraz sonra yeniden denenecek" } else { "Usage unavailable: asked too often, trying again later" }
}

pub fn claude_refused(status: u32) -> String {
    if turkish() { format!("Kullanım alınamadı: sunucu {status} dedi") } else { format!("Usage unavailable: the server said {status}") }
}

pub fn claude_unreadable() -> &'static str {
    if turkish() { "Kullanım alınamadı: cevap okunamadı" } else { "Usage unavailable: the answer could not be read" }
}

/// The system tile's label: the graphics card and its temperature, the processor, and the
/// memory in use out of all of it.
pub fn system(gpu: Option<f32>, card: &str, cpu: f32, used: f64, total: f64) -> String {
    let card = if card.is_empty() { "GPU" } else { card };
    let temperature = gpu.map_or("—".to_owned(), |gpu| format!("{} °C", gpu.round() as i32));
    let cpu = cpu.round() as u32;
    if turkish() {
        let gigabytes = |value: f64| format!("{value:.1}").replace('.', ",");
        format!("{card}: {temperature}  ·  İşlemci %{cpu}  ·  Bellek {} / {} GB", gigabytes(used), gigabytes(total))
    } else {
        format!("{card}: {temperature}  ·  Processor {cpu}%  ·  Memory {used:.1} / {total:.1} GB")
    }
}

pub fn media_sources() -> &'static str {
    if turkish() { "Medya kaynakları" } else { "Media sources" }
}

/// What the media tile says with nothing playing.
pub fn not_playing() -> &'static str {
    if turkish() { "Çalmıyor" } else { "Not playing" }
}

/// The bar's menu entry that opens the Gallery, where the widgets on the dock can be
/// moved and taken off.
pub fn edit_dock() -> &'static str {
    if turkish() { "Dock'u düzenle" } else { "Edit dock" }
}

pub fn settings() -> &'static str {
    if turkish() { "Ayarlar" } else { "Settings" }
}

/// The settings window's name (in Alt+Tab and on the dock).
pub fn settings_title() -> &'static str {
    if turkish() { "HotDock ayarları" } else { "HotDock settings" }
}

pub fn github_key_needed() -> &'static str {
    if turkish() { "GitHub anahtarı gir" } else { "Add a GitHub key" }
}

pub fn github_key_refused() -> &'static str {
    if turkish() { "Anahtar reddedildi" } else { "Key refused" }
}

/// The GitHub tile's words, after their numbers: "6 bugün  37 hafta  23 seri".
pub fn github_today() -> &'static str {
    if turkish() { "bugün" } else { "today" }
}

pub fn github_week() -> &'static str {
    if turkish() { "hafta" } else { "week" }
}

pub fn github_streak() -> &'static str {
    if turkish() { "seri" } else { "streak" }
}

/// The GitHub tile's label: whose calendar it is, and today's contributions.
pub fn github_label(login: &str, today: u32) -> String {
    if turkish() { format!("@{login} · bugün {today} katkı") } else { format!("@{login} · {today} contributions today") }
}

/// What `hotdock.exe --uninstall` asks (from Windows' list of installed apps): whether to
/// uninstall, whether the settings go too, and that it is done.
pub fn uninstall_questions() -> (&'static str, &'static str, &'static str) {
    if turkish() {
        (
            "HotDock kaldırılsın mı?\n\nWindows görev çubuğun geri gelir; HotDock artık Windows ile başlamaz ve kısayolları silinir.",
            "Ayarların da silinsin mi?\n\n\"Hayır\" dersen yeniden kurduğunda kaldığın yerden devam edersin.",
            "HotDock kaldırıldı.",
        )
    } else {
        (
            "Uninstall HotDock?\n\nThe Windows taskbar comes back; HotDock no longer starts with Windows and its shortcuts go.",
            "Delete your settings too?\n\nSay \"No\" to pick up where you left off if you install it again.",
            "HotDock has been uninstalled.",
        )
    }
}

/// A HotDock started while the installed one runs: may it take the installed one's place?
pub fn update_question(this: &str, installed: &str) -> String {
    if turkish() {
        format!("Bu HotDock ({this}) kurulu olanın ({installed}) yerine geçsin mi?\n\nKurulu HotDock kapanır, bu kopya onun yerine kurulur ve açılır.")
    } else {
        format!("Should this HotDock ({this}) take the place of the installed one ({installed})?\n\nThe installed HotDock closes, and this copy is installed in its place and started.")
    }
}

pub fn new_group() -> &'static str {
    if turkish() { "Yeni grup" } else { "New group" }
}

/// The menu entry that puts an app into the group called `name`.
pub fn add_to_group(name: &str) -> String {
    if turkish() { format!("\u{201C}{name}\u{201D} grubuna ekle") } else { format!("Add to \u{201C}{name}\u{201D}") }
}

pub fn remove_from_group() -> &'static str {
    if turkish() { "Gruptan çıkar" } else { "Remove from group" }
}

pub fn rename_group() -> &'static str {
    if turkish() { "Yeniden adlandır" } else { "Rename" }
}

pub fn ungroup() -> &'static str {
    if turkish() { "Grubu dağıt" } else { "Ungroup" }
}

/// A new group's name until the user gives it one: "Grup 1", "Grup 2"…
pub fn group_name(number: u32) -> String {
    if turkish() { format!("Grup {number}") } else { format!("Group {number}") }
}

/// How many apps a group holds, as its panel says beside its name.
pub fn app_count(count: usize) -> String {
    match (turkish(), count) {
        (true, count) => format!("{count} uygulama"),
        (false, 1) => "1 app".to_string(),
        (false, count) => format!("{count} apps"),
    }
}

pub fn show_desktop() -> &'static str {
    if turkish() { "Masaüstünü göster" } else { "Show desktop" }
}

/// The battery tile's label: how full, whether it charges or how long it lasts, and the
/// energy saver.
pub fn battery(power: &crate::battery::Power) -> String {
    let Some(percent) = power.percent else {
        return if turkish() { "Bu bilgisayarda pil yok".into() } else { "This computer has no battery".into() };
    };
    let mut text = if turkish() { format!("Pil %{percent}") } else { format!("Battery {percent}%") };
    let state = if power.charging {
        Some(if turkish() { "şarj oluyor".to_owned() } else { "charging".to_owned() })
    } else if power.plugged {
        Some(if turkish() { "prize takılı".to_owned() } else { "plugged in".to_owned() })
    } else {
        power.minutes_left.filter(|minutes| *minutes > 0).map(|minutes| {
            let (hours, minutes) = (minutes / 60, minutes % 60);
            match (turkish(), hours) {
                (true, 0) => format!("yaklaşık {minutes} dk kaldı"),
                (true, _) => format!("yaklaşık {hours} sa {minutes} dk kaldı"),
                (false, 0) => format!("about {minutes} min left"),
                (false, _) => format!("about {hours} h {minutes} min left"),
            }
        })
    };
    if let Some(state) = state {
        text.push_str("  ·  ");
        text.push_str(&state);
    }
    if power.saver {
        text.push_str(if turkish() { "  ·  enerji tasarrufu açık" } else { "  ·  energy saver on" });
    }
    text
}
