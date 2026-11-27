//! Application ids. Windows groups taskbar buttons by "AppUserModelID": a window can carry
//! one, a shortcut can, and a packaged (Store) app's process always has one. Two windows
//! with the same id are the same app even when different programs own them, which is how
//! Store apps hosted by a shared frame process are told apart.

use std::collections::HashMap;
use std::sync::Mutex;

use windows::core::{Interface, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE, HWND, PROPERTYKEY};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToString};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, IShellLinkW, SHCreateItemFromParsingName,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};

use crate::wide;

/// System.AppUserModel.ID
const APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
    pid: 5,
};

fn read(store: &IPropertyStore) -> Option<String> {
    unsafe {
        let mut value = store.GetValue(&APP_ID).ok()?;
        let mut text = [0u16; 512];
        let found = PropVariantToString(&value, &mut text).is_ok();
        let _ = PropVariantClear(&mut value);
        let length = text.iter().position(|c| *c == 0).unwrap_or(0);
        (found && length > 0).then(|| String::from_utf16_lossy(&text[..length]))
    }
}

/// The id a window was given, if any.
pub fn of_window(window: HWND) -> Option<String> {
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(window).ok()? };
    read(&store)
}

/// The id stored in a shortcut, if any.
pub fn of_shortcut(link: &IShellLinkW) -> Option<String> {
    read(&link.cast::<IPropertyStore>().ok()?)
}

/// The id of a packaged app's process. `None` for ordinary programs.
pub fn of_process(process: HANDLE) -> Option<String> {
    let mut text = [0u16; 512];
    let mut length = text.len() as u32;
    let result = unsafe { GetApplicationUserModelId(process, &mut length, Some(PWSTR(text.as_mut_ptr()))) };
    if result != ERROR_SUCCESS {
        return None;
    }
    let length = text.iter().position(|c| *c == 0).unwrap_or(0);
    (length > 0).then(|| String::from_utf16_lossy(&text[..length]))
}

/// The id of an installed app of a package family (`Name_publisher`): the first one Windows
/// lists whose id starts with `family!`.
pub fn in_family(family: &str) -> Option<String> {
    static LISTED: Mutex<Option<Vec<String>>> = Mutex::new(None);
    let mut listed = LISTED.lock().ok()?;
    let ids = listed.get_or_insert_with(installed);
    let prefix = format!("{}!", family.to_lowercase());
    ids.iter().find(|id| id.to_lowercase().starts_with(&prefix)).cloned()
}

/// The ids of every app Windows lists (the contents of its "Applications" folder).
fn installed() -> Vec<String> {
    let mut ids = Vec::new();
    let folder = wide("shell:AppsFolder");
    unsafe {
        let Ok(apps) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(folder.as_ptr()), None) else {
            return ids;
        };
        let Ok(items) = apps.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else {
            return ids;
        };
        loop {
            let mut item = [None];
            let mut fetched = 0u32;
            if items.Next(&mut item, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = item[0].take() else { break };
            if let Ok(text) = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) {
                if let Ok(id) = text.to_string() {
                    ids.push(id);
                }
                CoTaskMemFree(Some(text.0 as *const std::ffi::c_void));
            }
        }
    }
    ids
}

/// Where Windows keeps an app with this id: the name the shell opens, shows and takes the icon from.
pub fn shell_path(id: &str) -> String {
    format!("shell:AppsFolder\\{id}")
}

/// What Windows calls the app with this id ("Spotify", "Settings"). `None` when the id is
/// not one Windows lists, which also means [`shell_path`] leads nowhere.
pub fn display_name(id: &str) -> Option<String> {
    static NAMES: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
    if let Ok(mut names) = NAMES.lock() {
        if let Some(known) = names.get_or_insert_with(HashMap::new).get(id) {
            return known.clone();
        }
    }
    let path = wide(&shell_path(id));
    let name = unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(path.as_ptr()), None)
            .ok()
            .and_then(|item| item.GetDisplayName(SIGDN_NORMALDISPLAY).ok())
            .and_then(|text| {
                let name = text.to_string().ok();
                CoTaskMemFree(Some(text.0 as *const std::ffi::c_void));
                name
            })
    };
    if let Ok(mut names) = NAMES.lock() {
        names.get_or_insert_with(HashMap::new).insert(id.to_owned(), name.clone());
    }
    name
}
