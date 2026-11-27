//! Jump lists: what the Windows taskbar shows above an app's own entries when you
//! right-click it. Recent or frequent files, the app's own groups ("Recently closed"),
//! and its tasks ("New window").
//!
//! Two sources. The recent and frequent lists come from Windows through its documented
//! interface (`IApplicationDocumentLists`). The groups and tasks an app has set up itself
//! are kept by Windows in a file per app under `Recent\CustomDestinations`; there is no
//! interface to read another app's, so that file is read here. Its layout is not
//! documented by Microsoft; what is relied on is small (a few counts, then shortcuts in
//! the form Windows itself loads), and anything unexpected ends the reading quietly.
//!
//! Which entries the user has pinned to a list is a third thing, kept in another file per
//! app under `Recent\AutomaticDestinations`. That one is a compound file (the container
//! format of old Office documents, which Windows can open), holding one shortcut per
//! entry and a table, "DestList", that says which of them are pinned. The table's layout
//! is not documented either; only each row's number, its pin mark and its length are used.

use std::ffi::c_void;
use std::path::PathBuf;

use windows::core::{Interface, GUID, PCSTR, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::{
    CreateILockBytesOnHGlobal, IStorage, PropVariantClear, PropVariantToBoolean, PropVariantToString,
    StgOpenStorageOnILockBytes,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Com::{
    CoAllowSetForegroundWindow, CoCreateInstance, CoTaskMemFree, IPersistStream, IStream, CLSCTX_INPROC_SERVER,
    CLSCTX_LOCAL_SERVER, STGM_READ, STGM_SHARE_EXCLUSIVE,
};
use windows::Win32::UI::Shell::Common::IObjectArray;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    ApplicationActivationManager, ApplicationDocumentLists, IApplicationActivationManager,
    IApplicationDocumentLists, IContextMenu, ILFree, SHGetNameFromIDList, AO_NONE, IShellItem, IShellLinkW,
    SHCreateMemStream, SHLoadIndirectString, ShellExecuteW, ShellLink, ADLT_FREQUENT, ADLT_RECENT,
    APPDOCLISTTYPE, CMF_DEFAULTONLY, CMINVOKECOMMANDINFO, SIGDN_DESKTOPABSOLUTEPARSING,
    SIGDN_NORMALDISPLAY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, GetMenuDefaultItem, GET_MENU_DEFAULT_ITEM_FLAGS, SW_SHOWNORMAL,
};

use crate::wide;

/// As many recent or frequent entries as the Windows taskbar shows.
const MOST_LISTED: u32 = 13;

/// System.Title
const TITLE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xF29F85E0_4FF9_1068_AB91_08002B27B3D9), pid: 2 };
/// System.AppUserModel.ID
const APP_ID: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 };
/// System.AppUserModel.ActivationContext: what a Store app is handed when one of its entries is taken.
const ACTIVATION_CONTEXT: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 20 };
/// System.AppUserModel.IsDestListSeparator
const IS_SEPARATOR: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 6 };

/// What an entry opens.
pub enum Opens {
    /// A shortcut the app handed to Windows.
    Shortcut(IShellLinkW),
    /// A file or folder (its full name), to be opened with the app.
    File(String),
}

pub struct Item {
    pub title: String,
    /// The icon it was given: a file and the number of the icon in it. An empty name means none.
    pub icon: (String, i32),
    /// The file it opens (a program, a document, a folder), if it is one.
    pub target: String,
    pub opens: Opens,
    /// A dividing line among tasks rather than an entry.
    pub separator: bool,
}

pub enum Heading {
    /// What the user pinned to the list.
    Pinned,
    /// A group of the app's own, under the name it gave.
    Named(String),
    Recent,
    Frequent,
    Tasks,
}

pub struct Group {
    pub heading: Heading,
    pub items: Vec<Item>,
}

/// What reading found, for the test program.
#[derive(Default)]
pub struct Notes {
    pub app_id: String,
    pub own_file: bool,
    /// The first numbers of the app's own file.
    pub file_start: Vec<u32>,
    /// Why reading the file ended early, if it did.
    pub stopped: Option<String>,
    /// The table of pins, if the app has one: its version, its rows, and how many are pinned.
    pub pin_table: Option<(u32, u32, usize)>,
}

/// The id Windows uses for a program that has not given itself one: its path, with the
/// well-known folders written as their ids.
pub fn id_of_program(exe: &str) -> String {
    let variable = |name: &str| std::env::var(name).unwrap_or_default();
    let windows = variable("SystemRoot");
    let places = [
        (format!("{windows}\\System32"), "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}"),
        (variable("ProgramW6432"), "{6D809377-6AF0-444B-8957-A3773F02200E}"),
        (variable("ProgramFiles(x86)"), "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}"),
        (windows.clone(), "{F38BF404-1D43-42F2-9305-67DE0B28FC23}"),
    ];
    let lower = exe.to_lowercase();
    for (folder, id) in &places {
        if folder.len() > 3 && lower.starts_with(&format!("{}\\", folder.to_lowercase())) {
            return format!("{id}{}", &exe[folder.len()..]);
        }
    }
    exe.to_owned()
}

/// The name Windows files an app's lists under: a checksum (CRC-64) of its id in capitals.
pub fn file_stem(app_id: &str) -> String {
    let mut crc = u64::MAX;
    for unit in app_id.to_uppercase().encode_utf16() {
        for byte in unit.to_le_bytes() {
            crc ^= byte as u64;
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0x92C6_4265_D321_39A4 } else { crc >> 1 };
            }
        }
    }
    format!("{crc:x}")
}

fn text_until_nul(text: &[u16]) -> String {
    let length = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..length])
}

/// Names such as "@shell32.dll,-12345" stand for a text in that file.
fn plain(text: String) -> String {
    if !text.starts_with('@') {
        return text;
    }
    let source = wide(&text);
    let mut found = [0u16; 512];
    match unsafe { SHLoadIndirectString(PCWSTR(source.as_ptr()), &mut found, None) } {
        Ok(()) => text_until_nul(&found),
        Err(_) => text,
    }
}

/// `%NAME%` parts replaced by what they stand for.
fn expanded(path: String) -> String {
    if !path.contains('%') {
        return path;
    }
    let mut out = String::new();
    let mut parts = path.split('%');
    out.push_str(parts.next().unwrap_or(""));
    while let Some(name) = parts.next() {
        match (parts.next(), std::env::var(name)) {
            (Some(rest), Ok(value)) => {
                out.push_str(&value);
                out.push_str(rest);
            }
            (Some(rest), Err(_)) => {
                out.push('%');
                out.push_str(name);
                out.push('%');
                out.push_str(rest);
            }
            (None, _) => {
                out.push('%');
                out.push_str(name);
            }
        }
    }
    out
}

unsafe fn property_text(store: &IPropertyStore, key: &PROPERTYKEY) -> String {
    let Ok(mut value) = store.GetValue(key) else { return String::new() };
    let mut text = [0u16; 512];
    let found = PropVariantToString(&value, &mut text).is_ok();
    let _ = PropVariantClear(&mut value);
    if found { text_until_nul(&text) } else { String::new() }
}

/// An entry made from a shortcut.
unsafe fn item_of_shortcut(link: IShellLinkW) -> Item {
    let store = link.cast::<IPropertyStore>().ok();
    let mut separator = false;
    let mut title = String::new();
    if let Some(store) = &store {
        if let Ok(mut value) = store.GetValue(&IS_SEPARATOR) {
            separator = PropVariantToBoolean(&value).is_ok_and(|yes| yes.as_bool());
            let _ = PropVariantClear(&mut value);
        }
        title = property_text(store, &TITLE);
    }
    let mut buffer = [0u16; 1024];
    let _ = link.GetPath(&mut buffer, std::ptr::null_mut(), 0);
    let path = text_until_nul(&buffer);
    if title.is_empty() {
        buffer.fill(0);
        let _ = link.GetDescription(&mut buffer);
        title = text_until_nul(&buffer);
    }
    if title.is_empty() {
        title = path.rsplit('\\').next().unwrap_or("").to_owned();
    }
    buffer.fill(0);
    let mut number = 0i32;
    let _ = link.GetIconLocation(&mut buffer, &mut number);
    let icon = (expanded(text_until_nul(&buffer)), number);
    Item { title: plain(title), icon, target: path, opens: Opens::Shortcut(link), separator }
}

unsafe fn name_of(item: &IShellItem, kind: windows::Win32::UI::Shell::SIGDN) -> String {
    match item.GetDisplayName(kind) {
        Ok(text) => {
            let name = text.to_string().unwrap_or_default();
            CoTaskMemFree(Some(text.0 as *const c_void));
            name
        }
        Err(_) => String::new(),
    }
}

/// The recent or the frequent list Windows keeps for an app.
fn listed(app_id: &str, kind: APPDOCLISTTYPE) -> Vec<Item> {
    let mut items = Vec::new();
    let id = wide(app_id);
    unsafe {
        let Ok(lists) = CoCreateInstance::<_, IApplicationDocumentLists>(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER) else {
            return items;
        };
        if lists.SetAppID(PCWSTR(id.as_ptr())).is_err() {
            return items;
        }
        let Ok(found) = lists.GetList::<IObjectArray>(kind, MOST_LISTED) else { return items };
        for index in 0..found.GetCount().unwrap_or(0) {
            if let Ok(file) = found.GetAt::<IShellItem>(index) {
                let path = name_of(&file, SIGDN_DESKTOPABSOLUTEPARSING);
                let title = name_of(&file, SIGDN_NORMALDISPLAY);
                if !path.is_empty() && !title.is_empty() {
                    items.push(Item { title, icon: (String::new(), 0), target: path.clone(), opens: Opens::File(path), separator: false });
                }
            } else if let Ok(link) = found.GetAt::<IShellLinkW>(index) {
                items.push(item_of_shortcut(link));
            }
        }
    }
    items
}

enum Section {
    Named(String, Vec<Item>),
    /// One of the lists Windows keeps: 1 is frequent, 2 is recent.
    Kept(u32),
    Tasks(Vec<Item>),
}

/// Reads from a stream piece by piece; `None` once it runs out.
struct Reader(IStream);

impl Reader {
    fn bytes<const N: usize>(&self) -> Option<[u8; N]> {
        let mut bytes = [0u8; N];
        let mut got = 0u32;
        let result = unsafe { self.0.Read(bytes.as_mut_ptr() as *mut c_void, N as u32, Some(&mut got)) };
        (result.is_ok() && got as usize == N).then_some(bytes)
    }

    fn number(&self) -> Option<u32> {
        self.bytes::<4>().map(u32::from_le_bytes)
    }

    /// A shortcut as Windows stores one in a stream: the class it is of, then its content.
    fn shortcut(&self) -> Option<IShellLinkW> {
        let class = self.bytes::<16>()?;
        if class != SHORTCUT_CLASS {
            return None;
        }
        unsafe {
            let link = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            link.cast::<IPersistStream>().ok()?.Load(&self.0).ok()?;
            Some(link)
        }
    }

    fn shortcuts(&self, count: u32, notes: &mut Notes) -> Vec<Item> {
        let mut items = Vec::new();
        for _ in 0..count.min(200) {
            match self.shortcut() {
                Some(link) => items.push(unsafe { item_of_shortcut(link) }),
                None => {
                    notes.stopped = Some(format!("entry {} of a group is not a shortcut", items.len() + 1));
                    break;
                }
            }
        }
        items
    }
}

/// The class id of a shortcut, as its sixteen bytes in a file.
const SHORTCUT_CLASS: [u8; 16] = [0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
/// What closes each group in the file.
const GROUP_END: u32 = 0xBABF_FBAB;

/// The groups an app has set up itself, in its order. `None` if it has none.
fn own_groups(app_id: &str, notes: &mut Notes) -> Option<Vec<Section>> {
    let roaming = std::env::var_os("APPDATA")?;
    let file = PathBuf::from(roaming)
        .join("Microsoft\\Windows\\Recent\\CustomDestinations")
        .join(format!("{}.customDestinations-ms", file_stem(app_id)));
    let content = std::fs::read(file).ok()?;
    notes.own_file = true;
    notes.file_start = content.chunks_exact(4).take(4).map(|four| u32::from_le_bytes([four[0], four[1], four[2], four[3]])).collect();
    let reader = Reader(unsafe { SHCreateMemStream(Some(&content)) }?);

    let mut sections = Vec::new();
    let (Some(_version), Some(count), Some(_)) = (reader.number(), reader.number(), reader.number()) else {
        notes.stopped = Some("the file is shorter than its start".into());
        return Some(sections);
    };
    for _ in 0..count.min(64) {
        let Some(kind) = reader.number() else { break };
        let section = match kind {
            0 => {
                let Some(length) = reader.bytes::<2>().map(u16::from_le_bytes) else { break };
                let mut name = Vec::with_capacity(length as usize);
                for _ in 0..length {
                    let Some(unit) = reader.bytes::<2>() else { break };
                    name.push(u16::from_le_bytes(unit));
                }
                let Some(entries) = reader.number() else { break };
                Section::Named(plain(String::from_utf16_lossy(&name)), reader.shortcuts(entries, notes))
            }
            1 => {
                let Some(which) = reader.number() else { break };
                Section::Kept(which)
            }
            2 => {
                let Some(entries) = reader.number() else { break };
                Section::Tasks(reader.shortcuts(entries, notes))
            }
            other => {
                notes.stopped = Some(format!("a group of an unknown kind ({other})"));
                break;
            }
        };
        sections.push(section);
        if notes.stopped.is_some() {
            break;
        }
        if reader.number() != Some(GROUP_END) {
            notes.stopped = Some(format!("group {} does not end as expected", sections.len()));
            break;
        }
    }
    Some(sections)
}

/// A whole stream, as bytes.
unsafe fn all_of(stream: &IStream) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut piece = [0u8; 16384];
    loop {
        let mut got = 0u32;
        let result = stream.Read(piece.as_mut_ptr() as *mut c_void, piece.len() as u32, Some(&mut got));
        if result.is_err() || got == 0 || bytes.len() > 16 << 20 {
            return bytes;
        }
        bytes.extend_from_slice(&piece[..got as usize]);
    }
}

/// A compound file opened from memory, so that nobody else's use of the file is in the way.
unsafe fn compound(content: &[u8]) -> Option<IStorage> {
    let memory = GlobalAlloc(GMEM_MOVEABLE, content.len().max(1)).ok()?;
    let place = GlobalLock(memory);
    if place.is_null() {
        return None;
    }
    std::ptr::copy_nonoverlapping(content.as_ptr(), place as *mut u8, content.len());
    let _ = GlobalUnlock(memory);
    // The memory now belongs to this object and goes with it.
    let bytes = CreateILockBytesOnHGlobal(Some(memory), true).ok()?;
    StgOpenStorageOnILockBytes(&bytes, None::<&IStorage>, STGM_READ | STGM_SHARE_EXCLUSIVE, None, None).ok()
}

/// What an entry of the pin table opens, made into an entry of ours.
unsafe fn item_of_pin(link: IShellLinkW) -> Option<Item> {
    let titled = link.cast::<IPropertyStore>().is_ok_and(|store| !property_text(&store, &TITLE).is_empty());
    if titled || !arguments(&link).is_empty() {
        // One of the app's own entries (a page, a song): it opens the way the app set it up.
        return Some(item_of_shortcut(link));
    }
    // A file or a folder: named the way Windows shows it, and opened with the app.
    let place = link.GetIDList().ok()?;
    let name = |kind| {
        SHGetNameFromIDList(place, kind).ok().map(|text| {
            let name = text.to_string().unwrap_or_default();
            CoTaskMemFree(Some(text.0 as *const c_void));
            name
        })
    };
    let (title, target) = (name(SIGDN_NORMALDISPLAY), name(SIGDN_DESKTOPABSOLUTEPARSING));
    ILFree(Some(place));
    let (title, target) = (title?, target?);
    (!title.is_empty() && !target.is_empty())
        .then(|| Item { title, icon: (String::new(), 0), target: target.clone(), opens: Opens::File(target), separator: false })
}

/// The entries the user pinned to an app's list, in their order.
fn pinned(app_id: &str, notes: &mut Notes) -> Vec<Item> {
    let mut items = Vec::new();
    let Some(roaming) = std::env::var_os("APPDATA") else { return items };
    let file = PathBuf::from(roaming)
        .join("Microsoft\\Windows\\Recent\\AutomaticDestinations")
        .join(format!("{}.automaticDestinations-ms", file_stem(app_id)));
    let Ok(content) = std::fs::read(file) else { return items };
    unsafe {
        let Some(storage) = compound(&content) else { return items };
        let Ok(table) = storage.OpenStream(windows::core::w!("DestList"), None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0) else {
            return items;
        };
        let table = all_of(&table);
        let number = |at: usize| table.get(at..at + 4).map(|four| u32::from_le_bytes([four[0], four[1], four[2], four[3]]));
        let (Some(version), Some(rows)) = (number(0), number(4)) else { return items };
        // Rows of this shape came with Windows 10; older tables are left alone.
        if version < 3 {
            notes.pin_table = Some((version, rows, 0));
            return items;
        }
        // Each row: fixed fields (its number at 88, its pin mark at 108), then the length
        // of a name at 128, the name, and four more bytes.
        let mut pins = Vec::new();
        let mut at = 32usize;
        for _ in 0..rows.min(4000) {
            let (Some(entry), Some(pin), Some(length)) = (number(at + 88), number(at + 108), table.get(at + 128..at + 130)) else { break };
            if pin != u32::MAX {
                pins.push((pin, entry));
            }
            at += 130 + u16::from_le_bytes([length[0], length[1]]) as usize * 2 + 4;
        }
        notes.pin_table = Some((version, rows, pins.len()));
        pins.sort();
        for (_, entry) in pins.into_iter().take(40) {
            // The shortcut of row n is the stream named n, in hexadecimal.
            let name = wide(&format!("{entry:x}"));
            let Ok(stream) = storage.OpenStream(PCWSTR(name.as_ptr()), None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0) else { continue };
            let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { continue };
            if link.cast::<IPersistStream>().and_then(|persist| persist.Load(&stream)).is_err() {
                continue;
            }
            if let Some(item) = item_of_pin(link) {
                items.push(item);
            }
        }
    }
    items
}

/// The jump list of an app, top to bottom. `app_id` is the id it is known by, if it has
/// one; `exe` its program.
pub fn read(app_id: Option<&str>, exe: &str) -> (Vec<Group>, Notes) {
    let mut notes = Notes::default();
    let id = match app_id {
        Some(id) if !id.is_empty() => id.to_owned(),
        _ => id_of_program(exe),
    };
    notes.app_id = id.clone();
    let mut groups = Vec::new();
    if id.is_empty() {
        return (groups, notes);
    }
    match own_groups(&id, &mut notes) {
        Some(sections) => {
            for section in sections {
                groups.push(match section {
                    Section::Named(name, items) => Group { heading: Heading::Named(name), items },
                    Section::Kept(1) => Group { heading: Heading::Frequent, items: listed(&id, ADLT_FREQUENT) },
                    Section::Kept(_) => Group { heading: Heading::Recent, items: listed(&id, ADLT_RECENT) },
                    Section::Tasks(items) => Group { heading: Heading::Tasks, items },
                });
            }
        }
        // An app that set nothing up gets its recent files.
        None => groups.push(Group { heading: Heading::Recent, items: listed(&id, ADLT_RECENT) }),
    }
    // Pinned entries come first, and are not listed a second time further down.
    let pins = pinned(&id, &mut notes);
    if !pins.is_empty() {
        let same = |one: &Item, other: &Item| match (&one.opens, &other.opens) {
            (Opens::File(a), Opens::File(b)) => a.eq_ignore_ascii_case(b),
            (Opens::Shortcut(_), Opens::Shortcut(_)) => one.title == other.title && one.target.eq_ignore_ascii_case(&other.target),
            _ => false,
        };
        for group in &mut groups {
            if !matches!(group.heading, Heading::Tasks) {
                group.items.retain(|item| !pins.iter().any(|pin| same(pin, item)));
            }
        }
        groups.insert(0, Group { heading: Heading::Pinned, items: pins });
    }
    groups.retain(|group| !group.items.is_empty());
    (groups, notes)
}

/// What a shortcut passes to the program it starts.
pub fn arguments(link: &IShellLinkW) -> String {
    let mut text = [0u16; 2048];
    unsafe {
        let _ = link.GetArguments(&mut text);
    }
    text_until_nul(&text)
}

/// The file a shortcut points at, as far as it names one.
fn path(link: &IShellLinkW) -> String {
    let mut text = [0u16; 1024];
    unsafe {
        let _ = link.GetPath(&mut text, std::ptr::null_mut(), 0);
    }
    text_until_nul(&text)
}

/// Starts a Store app by its id and hands it `arguments`, as Windows does for the entries
/// such an app puts on its list.
unsafe fn activate(app_id: &str, arguments: &str) -> bool {
    let Ok(manager) = CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER) else {
        return false;
    };
    // Lets the app come to the front.
    let _ = CoAllowSetForegroundWindow(&manager, None);
    let (id, arguments) = (wide(app_id), wide(arguments));
    manager.ActivateApplication(PCWSTR(id.as_ptr()), PCWSTR(arguments.as_ptr()), AO_NONE).is_ok()
}

/// Opens a shortcut the way a double click on it would. Never asks anything: a shortcut
/// whose target is gone just does not open.
unsafe fn invoke(link: &IShellLinkW) -> bool {
    /// "Show no windows of your own" (CMIC_MASK_FLAG_NO_UI).
    const QUIETLY: u32 = 0x400;
    let Ok(menu) = link.cast::<IContextMenu>() else { return false };
    let Ok(popup) = CreatePopupMenu() else { return false };
    let mut done = false;
    if menu.QueryContextMenu(popup, 0, 1, 0x7FFF, CMF_DEFAULTONLY).is_ok() {
        let chosen = GetMenuDefaultItem(popup, 0, GET_MENU_DEFAULT_ITEM_FLAGS(0));
        if chosen != u32::MAX && chosen >= 1 {
            let command = CMINVOKECOMMANDINFO {
                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                fMask: QUIETLY,
                // A command is named by its number here, written where a text would go.
                lpVerb: PCSTR((chosen - 1) as usize as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            done = menu.InvokeCommand(&command).is_ok();
        }
    }
    let _ = DestroyMenu(popup);
    done
}

/// Opens an entry. `exe` is the app's program and `app_id` the id it is known by: a file
/// opens in that app, not in whatever Windows would pick for the kind of file.
pub fn open(item: &Item, exe: &str, app_id: Option<&str>) {
    unsafe {
        match &item.opens {
            Opens::Shortcut(link) => {
                let target = path(link);
                let there = !target.is_empty() && std::path::Path::new(&target).exists();
                // A Store app's entries name no file: they carry words for the app itself
                // (on Spotify's, which song), and the app is started with those.
                if !there {
                    let (mut words, mut id) = (String::new(), String::new());
                    if let Ok(store) = link.cast::<IPropertyStore>() {
                        words = property_text(&store, &ACTIVATION_CONTEXT);
                        id = property_text(&store, &APP_ID);
                    }
                    if words.is_empty() {
                        words = arguments(link);
                    }
                    if id.is_empty() {
                        id = app_id.unwrap_or("").to_owned();
                    }
                    if id.contains('!') && activate(&id, &words) {
                        return;
                    }
                }
                if invoke(link) || !there {
                    return;
                }
                let (target, arguments) = (wide(&target), wide(&arguments(link)));
                ShellExecuteW(None, PCWSTR::null(), PCWSTR(target.as_ptr()), PCWSTR(arguments.as_ptr()), None, SW_SHOWNORMAL);
            }
            Opens::File(file) => {
                // A Store app's program cannot be started by its file name; let Windows pick.
                if exe.is_empty() || exe.to_lowercase().contains("\\windowsapps\\") {
                    let file = wide(file);
                    ShellExecuteW(None, PCWSTR::null(), PCWSTR(file.as_ptr()), None, None, SW_SHOWNORMAL);
                } else {
                    let (program, quoted) = (wide(exe), wide(&format!("\"{file}\"")));
                    ShellExecuteW(None, PCWSTR::null(), PCWSTR(program.as_ptr()), PCWSTR(quoted.as_ptr()), None, SW_SHOWNORMAL);
                }
            }
        }
    }
}
