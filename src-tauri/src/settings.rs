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

pub fn load(dir: &Path) -> Settings {
    fs::read_to_string(path(dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(dir: &Path, s: &Settings) -> std::io::Result<()> {
    fs::write(path(dir), serde_json::to_string_pretty(s)?)
}
