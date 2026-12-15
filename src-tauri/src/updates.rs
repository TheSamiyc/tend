//! Checking for and installing new versions (desktop only).
//!
//! Releases are published by `.github/workflows/release.yml`, with a
//! `latest.json` that says the newest version and where its signed installer
//! is. The app only installs updates signed with the key whose public half is
//! in `tauri.conf.json`.

use serde::Serialize;

#[derive(Serialize)]
pub struct UpdateInfo {
    pub version: String,
    pub current: String,
    pub notes: Option<String>,
}

#[cfg(desktop)]
mod imp {
    use super::UpdateInfo;
    use tauri::AppHandle;
    use tauri_plugin_updater::UpdaterExt;

    pub async fn check(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
        let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
        Ok(update.map(|u| UpdateInfo { version: u.version.clone(), current: u.current_version.clone(), notes: u.body.clone() }))
    }

    pub async fn install(app: AppHandle) -> Result<(), String> {
        let Some(update) = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())? else {
            return Err("tend is already up to date".into());
        };
        update.download_and_install(|_, _| {}, || {}).await.map_err(|e| e.to_string())?;
        // On Windows the installer closes tend itself; elsewhere, restart.
        app.restart();
    }
}

#[cfg(mobile)]
mod imp {
    use super::UpdateInfo;
    use tauri::AppHandle;

    pub async fn check(_app: AppHandle) -> Result<Option<UpdateInfo>, String> {
        Ok(None)
    }

    pub async fn install(_app: AppHandle) -> Result<(), String> {
        Err("on Android, install the new APK to update".into())
    }
}

/// The newest version, if it's newer than this one.
#[tauri::command]
pub async fn update_check(app: tauri::AppHandle) -> Result<Option<UpdateInfo>, String> {
    imp::check(app).await
}

/// Download, install and restart into the newest version.
#[tauri::command]
pub async fn update_install(app: tauri::AppHandle) -> Result<(), String> {
    imp::install(app).await
}
