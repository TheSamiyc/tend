//! Checking for and installing new versions (desktop only).
//!
//! Releases are published by `.github/workflows/release.yml`, with a
//! `latest.json` that says the newest version and where its signed installer
//! is. The app only installs updates signed with the key whose public half is
//! in `tauri.conf.json`.

use serde::Serialize;

/// Shown when the release info isn't there: GitHub answers 404 until the
/// first release is published.
const NO_RELEASE: &str = "No release has been published yet, so there's nothing to update to.";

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

    /// The updater's error, in words a person can act on.
    fn explain(e: tauri_plugin_updater::Error) -> String {
        match e {
            // Every endpoint answered, but not with a release (a 404).
            tauri_plugin_updater::Error::ReleaseNotFound => super::NO_RELEASE.into(),
            e => e.to_string(),
        }
    }

    pub async fn check(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
        let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(explain)?;
        Ok(update.map(|u| UpdateInfo {
            version: u.version.clone(),
            current: u.current_version.clone(),
            notes: u.body.clone(),
        }))
    }

    pub async fn install(app: AppHandle) -> Result<(), String> {
        let Some(update) = app.updater().map_err(|e| e.to_string())?.check().await.map_err(explain)? else {
            return Err("tend is already up to date".into());
        };
        update.download_and_install(|_, _| {}, || {}).await.map_err(|e| e.to_string())?;
        // On Windows the installer closes tend itself; elsewhere, restart.
        app.restart();
    }
}

#[cfg(mobile)]
mod imp {
    //! Android can't replace an app silently outside an app store, so tend
    //! checks the same release info as desktop and, when there's a newer
    //! version, opens its signed APK for Android to download and install.
    use super::UpdateInfo;
    use std::time::Duration;
    use tauri::AppHandle;
    use tauri_plugin_opener::OpenerExt;

    const LATEST: &str = "https://github.com/TheSamiyc/tend/releases/latest/download/latest.json";
    const APK: &str = "https://github.com/TheSamiyc/tend/releases/download/v{version}/tend-android.apk";

    #[derive(serde::Deserialize)]
    struct Latest {
        version: String,
        notes: Option<String>,
    }

    async fn newest(app: &AppHandle) -> Result<Option<UpdateInfo>, String> {
        let latest: Latest = tauri::async_runtime::spawn_blocking(|| -> Result<Latest, String> {
            let agent: ureq::Agent =
                ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).build().into();
            let body = agent
                .get(LATEST)
                .call()
                .map_err(|e| match e {
                    ureq::Error::StatusCode(404) => super::NO_RELEASE.to_string(),
                    e => e.to_string(),
                })?
                .body_mut()
                .read_to_string()
                .map_err(|e| e.to_string())?;
            serde_json::from_str(&body).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())??;
        let current = app.package_info().version.clone();
        let theirs = semver::Version::parse(latest.version.trim_start_matches('v')).map_err(|e| e.to_string())?;
        Ok((theirs > current).then(|| UpdateInfo {
            version: theirs.to_string(),
            current: current.to_string(),
            notes: latest.notes.filter(|n| !n.trim().is_empty()),
        }))
    }

    pub async fn check(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
        newest(&app).await
    }

    pub async fn install(app: AppHandle) -> Result<(), String> {
        let Some(update) = newest(&app).await? else {
            return Err("tend is already up to date".into());
        };
        let url = APK.replace("{version}", &update.version);
        app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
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
