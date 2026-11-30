//! The restore journal: written to disk *before* the Windows taskbar is changed, removed
//! once it has been put back. If it is still there when HotDock (or its watchdog) looks,
//! the taskbar was left taken over and must be restored from it.
//!
//! While a journal is on disk, a RunOnce value stands by too (see `startup`): should the
//! session end without the journal being cleared, Windows runs `hotdock --after-sign-in`
//! once at the next sign-in, and that puts the taskbar back if no dock does.

use std::io::Write;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Journal {
    /// The taskbar's own state (auto-hide / always-on-top bits) before HotDock changed it.
    pub original_state: u32,
    /// The process that took the taskbar over.
    pub pid: u32,
    pub written_unix: u64,
    /// Set when Windows ended the session: the taskbar was put back then, and the journal
    /// is kept until the next sign-in in case Explorer did not keep that.
    #[serde(default)]
    pub session_ended: bool,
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
        session_ended: false,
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
    std::fs::rename(&temp, &path)?;
    crate::startup::arm_rescue();
    Ok(())
}

pub fn clear() {
    let _ = std::fs::remove_file(crate::paths::journal_file());
    crate::startup::disarm_rescue();
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
