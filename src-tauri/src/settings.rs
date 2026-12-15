//! App-wide settings, stored as `settings.json` in the app's data folder.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tend_core::ReminderSettings;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub reminders: ReminderSettings,
    /// Closing the window keeps tend running in the tray so reminders still fire.
    pub close_to_tray: bool,
    /// Start tend (hidden, in the tray) when you sign in.
    pub autostart: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { reminders: ReminderSettings::default(), close_to_tray: true, autostart: false }
    }
}

fn path(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

/// Read the settings. A missing file gives the defaults; a damaged one is
/// kept as `settings.damaged.json` (so it isn't lost) and the defaults are used.
pub fn load(dir: &Path) -> Settings {
    let p = path(dir);
    let Ok(text) = fs::read_to_string(&p) else { return Settings::default() };
    match serde_json::from_str(&text) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("settings: {} is damaged ({e}); using defaults", p.display());
            let _ = fs::rename(&p, dir.join("settings.damaged.json"));
            Settings::default()
        }
    }
}

/// Save the settings. Written to a temporary file first and then swapped in,
/// so a crash mid-write can't leave a half-written file.
pub fn save(dir: &Path, s: &Settings) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = dir.join("settings.json.tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(serde_json::to_string_pretty(s)?.as_bytes())?;
    f.sync_all()?;
    drop(f);
    fs::rename(tmp, path(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(dir.path()).close_to_tray);
        let s = Settings { autostart: true, ..Default::default() };
        save(dir.path(), &s).unwrap();
        assert!(load(dir.path()).autostart);
        fs::write(path(dir.path()), "{ not json").unwrap();
        assert!(!load(dir.path()).autostart);
        assert!(dir.path().join("settings.damaged.json").exists());
    }
}
