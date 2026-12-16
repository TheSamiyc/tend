//! Sync folders on Android, through `SafPlugin.kt`.
//!
//! Android gives apps no file paths for shared folders, so a synced profile
//! keeps a working copy of its sync folder under `<data>/sync-mirror/`.
//! Before each sync the folder is copied in; after it, this device's file is
//! copied back. Everything else is the same sync code as on the desktop.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
use tauri::{AppHandle, Manager, Wry};
use tend_core::{Error, Profile, SyncJob, SyncRemote, SyncReport};

use crate::{AppState, Res};

pub struct Saf(PluginHandle<Wry>);

pub fn init() -> TauriPlugin<Wry> {
    Builder::new("saf")
        .setup(|app, api| {
            let handle = api.register_android_plugin("app.tend.planner", "SafPlugin")?;
            app.manage(Saf(handle));
            Ok(())
        })
        .build()
}

/// A folder the person picked.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Picked {
    pub uri: String,
    pub name: String,
}

fn saf(app: &AppHandle) -> tauri::State<'_, Saf> {
    app.state::<Saf>()
}

impl Saf {
    /// Shows the system folder picker. Must not run on the main thread.
    pub fn pick(&self) -> Result<Picked, String> {
        self.0.run_mobile_plugin("pickFolder", ()).map_err(|e| e.to_string())
    }

    fn pull(&self, r: &SyncRemote, dir: &Path, own: &str) -> Result<(), String> {
        self.0
            .run_mobile_plugin::<()>(
                "pull",
                serde_json::json!({ "tree": r.tree, "sub": r.sub, "dir": dir, "own": own }),
            )
            .map_err(|e| e.to_string())
    }

    fn push(&self, r: &SyncRemote, dir: &Path, files: &[String], create: bool) -> Result<(), String> {
        self.0
            .run_mobile_plugin::<()>(
                "push",
                serde_json::json!({ "tree": r.tree, "sub": r.sub, "dir": dir, "files": files, "create": create }),
            )
            .map_err(|e| e.to_string())
    }
}

fn mirror_root(state: &AppState) -> PathBuf {
    state.data_dir.join("sync-mirror")
}

/// Copy this device's files `files` (relative to the folder) out to the picked folder.
pub fn push_files(app: &AppHandle, job: &SyncJob, remote: &SyncRemote, files: &[String]) -> Result<(), String> {
    saf(app).push(remote, job.folder(), files, false).map_err(|e| format!("couldn't write to the sync folder: {e}"))
}

/// Run a sync job whose folder is reached through the folder picker.
pub fn run(app: &AppHandle, job: &SyncJob, remote: &SyncRemote) -> Result<SyncReport, String> {
    let saf = saf(app);
    saf.pull(remote, job.folder(), &job.own_file()).map_err(|e| format!("couldn't read the sync folder: {e}"))?;
    let report = job.run().map_err(|e| e.to_string())?;
    if report.published {
        if let Err(e) = saf.push(remote, job.folder(), &[job.own_file()], false) {
            // Without the local copy, the next sync writes and sends it again.
            let _ = fs::remove_file(job.folder().join(job.own_file()));
            return Err(format!("couldn't write to the sync folder: {e}"));
        }
    }
    Ok(report)
}

/// Turn on sync for a profile, making its sync folder inside the picked `tree`.
pub fn enable(app: &AppHandle, id: &str, tree: &str, password: &str) -> Res<Profile> {
    let state = app.state::<AppState>();
    let base = mirror_root(&state).join(id);
    fs::create_dir_all(&base)?;
    let p = state.profiles.lock().unwrap().enable_sync(id, &base, password)?;
    let folder = PathBuf::from(p.sync_folder.clone().unwrap_or_default());
    let sub = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let remote = SyncRemote { tree: tree.to_string(), sub };
    if let Err(e) = saf(app).push(&remote, &folder, &["sync.json".to_string()], true) {
        let _ = state.profiles.lock().unwrap().disable_sync(id, false);
        let _ = fs::remove_dir_all(&base);
        return Err(Error::Invalid(format!("couldn't set up the sync folder: {e}")));
    }
    // Bound first: the lock guard must drop before `state` does.
    #[allow(clippy::let_and_return)]
    let p = state.profiles.lock().unwrap().set_sync_remote(id, Some(remote));
    p
}

/// Add a profile from a sync folder another device made (`tree` is that folder).
pub fn join(app: &AppHandle, tree: &str, password: &str) -> Res<Profile> {
    let state = app.state::<AppState>();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let dir = mirror_root(&state).join(format!("joined-{stamp}"));
    fs::create_dir_all(&dir)?;
    let remote = SyncRemote { tree: tree.to_string(), sub: String::new() };
    let own = format!("devices/{}.tend", state.profiles.lock().unwrap().device_id());
    let joined = saf(app)
        .pull(&remote, &dir, &own)
        .map_err(|e| Error::Invalid(format!("couldn't read that folder: {e}")))
        .and_then(|()| state.profiles.lock().unwrap().join_sync(&dir, password));
    // Bound first: the lock guard must drop before `state` does.
    #[allow(clippy::let_and_return)]
    let out = match joined {
        Ok(p) => state.profiles.lock().unwrap().set_sync_remote(&p.id, Some(remote)),
        Err(e) => {
            let _ = fs::remove_dir_all(&dir);
            Err(e)
        }
    };
    out
}

/// Stop syncing. With `remove_copy`, this device's file leaves the sync folder first.
pub fn disable(app: &AppHandle, id: &str, remove_copy: bool) -> Res<Profile> {
    let state = app.state::<AppState>();
    let (p, own) = {
        let mgr = state.profiles.lock().unwrap();
        (mgr.get(id)?.clone(), format!("devices/{}.tend", mgr.device_id()))
    };
    let folder = p.sync_folder.clone().map(PathBuf::from);
    if let (true, Some(remote), Some(folder)) = (remove_copy, &p.sync_remote, &folder) {
        // Its side files (such as shared AI keys) leave with it.
        let device = own.trim_start_matches("devices/").to_string();
        let mut files = vec![own];
        files.extend(tend_core::sync::SIDE_KINDS.iter().map(|k| format!("{k}/{device}")));
        for f in &files {
            let _ = fs::remove_file(folder.join(f));
        }
        saf(app)
            .push(remote, folder, &files, false)
            .map_err(|e| Error::Invalid(format!("couldn't remove this device's copy from the sync folder: {e}")))?;
    }
    let p = state.profiles.lock().unwrap().disable_sync(id, remove_copy)?;
    // The working copy is no longer needed.
    if let Some(dir) = folder.and_then(|f| crate::sync::working_copy_dir(&mirror_root(&state), &f)) {
        let _ = fs::remove_dir_all(dir);
    }
    Ok(p)
}

pub fn pick(app: &AppHandle) -> Result<Picked, String> {
    saf(app).pick()
}

#[derive(Deserialize)]
struct Saved {
    saved: bool,
}

/// Let the person choose where to save a new file (suggesting `name`) and
/// write `text` to it. False when they cancelled. Must not run on the main thread.
pub fn save_file(app: &AppHandle, name: &str, mime: &str, text: &str) -> Result<bool, String> {
    saf(app)
        .0
        .run_mobile_plugin::<Saved>("saveFile", serde_json::json!({ "name": name, "mime": mime, "text": text }))
        .map(|s| s.saved)
        .map_err(|e| e.to_string())
}
