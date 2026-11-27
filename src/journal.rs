//! The restore journal: written to disk *before* the Windows taskbar is changed, removed
//! once it has been put back. If it is still there when HotDock (or its watchdog) looks,
//! the taskbar was left taken over and must be restored from it.

use std::io::Write;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Journal {
    /// The taskbar's own state (auto-hide / always-on-top bits) before HotDock changed it.
    pub original_state: u32,
    /// The process that took the taskbar over.
    pub pid: u32,
    pub written_unix: u64,
}

pub fn exists() -> bool {
    crate::paths::journal_file().exists()
}

/// The journal, if one is on disk. A journal that cannot be read still counts: it comes
/// back with the usual taskbar state, so the taskbar is shown again either way.
pub fn read() -> Option<Journal> {
    let path = crate::paths::journal_file();
    let text = std::fs::read_to_string(&path).ok()?;
    Some(serde_json::from_str(&text).unwrap_or(Journal {
        original_state: crate::taskbar::STATE_ALWAYS_ON_TOP,
        pid: 0,
        written_unix: 0,
    }))
}

pub fn write(journal: &Journal) -> std::io::Result<()> {
    let path = crate::paths::journal_file();
    let temp = path.with_extension("tmp");
    {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(serde_json::to_string(journal).unwrap_or_default().as_bytes())?;
        file.sync_all()?;
    }
    std::fs::rename(&temp, &path)
}

pub fn clear() {
    let _ = std::fs::remove_file(crate::paths::journal_file());
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
