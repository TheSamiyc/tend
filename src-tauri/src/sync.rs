//! Background sync: every synced profile is synced shortly after a local
//! change, every minute, and on start. When another device's edits arrive
//! for the open profile, the window is told to refresh.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::AppState;

const PERIOD: Duration = Duration::from_secs(60);
/// Wait for a burst of edits to finish before syncing.
const SETTLE: Duration = Duration::from_secs(3);

#[derive(Clone, Serialize)]
pub struct SyncError {
    pub profile: String,
    pub message: String,
}

/// Only one sync at a time (background and "Sync now" could overlap and
/// both write this device's file).
pub(crate) static RUNNING: Mutex<()> = Mutex::new(());

/// Sync every synced profile now. Returns problems, one or more per profile.
///
/// The profile registry is locked only to collect what to do and to record
/// the result, not while reading and writing the (possibly slow, cloud)
/// sync folders, so the app stays responsive during a sync.
pub fn sync_all(app: &AppHandle) -> Vec<SyncError> {
    let _one_at_a_time = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let state = app.state::<AppState>();
    let mut errors = Vec::new();
    let (active, jobs) = {
        let mgr = state.profiles.lock().unwrap();
        let active = mgr.active().map(|p| p.id.clone()).unwrap_or_default();
        let mut jobs = Vec::new();
        for p in mgr.list() {
            match mgr.sync_job(&p.id) {
                Ok(Some(mut job)) => {
                    job.device_name = device_name();
                    jobs.push((p.name.clone(), job))
                }
                Ok(None) => {}
                Err(e) => errors.push(SyncError { profile: p.name.clone(), message: e.to_string() }),
            }
        }
        (active, jobs)
    };
    let mut active_changed = false;
    for (name, job) in jobs {
        match run_job(app, &job) {
            Ok(report) => {
                if report.pulled > 0 && job.profile_id == active {
                    active_changed = true;
                }
                if !report.skipped.is_empty() {
                    errors.push(SyncError {
                        profile: name.clone(),
                        message: format!(
                            "another device's copy couldn't be read, so its changes are missing here: {}",
                            report.skipped.join("; ")
                        ),
                    });
                }
                // Connections the person chose to sync, with their keys.
                match crate::ai::sync_keys(&state, &app.state::<crate::ai::AiState>(), &job) {
                    Ok((written, problems)) => {
                        #[cfg(target_os = "android")]
                        if let (true, Some(remote)) = (written, &job.remote) {
                            if let Err(e) = crate::android_sync::push_files(app, &job, remote, &[job.side_file("keys")])
                            {
                                errors.push(SyncError { profile: name.clone(), message: e });
                            }
                        }
                        let _ = written;
                        if !problems.is_empty() {
                            errors.push(SyncError {
                                profile: name.clone(),
                                message: format!("a synced AI key couldn't be read: {}", problems.join("; ")),
                            });
                        }
                    }
                    Err(e) => errors.push(SyncError { profile: name.clone(), message: format!("AI keys: {e}") }),
                }
                // The look and this profile's layouts.
                match crate::appearance::follow(&state.data_dir, &job) {
                    Ok(done) => {
                        #[cfg(target_os = "android")]
                        if let (false, Some(remote)) = (done.written.is_empty(), &job.remote) {
                            let files: Vec<String> = done.written.iter().map(|k| job.side_file(k)).collect();
                            if let Err(e) = crate::android_sync::push_files(app, &job, remote, &files) {
                                errors.push(SyncError { profile: name.clone(), message: e });
                            }
                        }
                        if done.layouts_changed && job.profile_id == active {
                            let _ = app.emit("layout-changed", ());
                        }
                        if done.look_changed {
                            let _ = app.emit("look-changed", ());
                        }
                        if !done.problems.is_empty() {
                            errors.push(SyncError {
                                profile: name.clone(),
                                message: format!(
                                    "another device's layout or look couldn't be read: {}",
                                    done.problems.join("; ")
                                ),
                            });
                        }
                    }
                    Err(e) => {
                        errors.push(SyncError { profile: name.clone(), message: format!("Layout and look: {e}") })
                    }
                }
                if let Err(e) = state.profiles.lock().unwrap().mark_synced(&job.profile_id) {
                    errors.push(SyncError { profile: name, message: e.to_string() });
                }
            }
            Err(e) => errors.push(SyncError { profile: name, message: e }),
        }
    }
    if active_changed {
        let _ = app.emit("data-changed", ());
    }
    let _ = app.emit("sync-status", errors.clone());
    errors
}

/// Run one profile's sync; on Android, through the picked folder.
fn run_job(app: &AppHandle, job: &tend_core::SyncJob) -> Result<tend_core::SyncReport, String> {
    #[cfg(target_os = "android")]
    if let Some(remote) = &job.remote {
        return crate::android_sync::run(app, job, remote);
    }
    let _ = app;
    job.run().map_err(|e| e.to_string())
}

/// What other devices call this one in their device list.
pub fn device_name() -> String {
    if cfg!(target_os = "android") {
        return "Android phone".into();
    }
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn start(app: AppHandle, changes: Receiver<()>) {
    std::thread::spawn(move || loop {
        sync_all(&app);
        match changes.recv_timeout(PERIOD) {
            Ok(()) => {
                std::thread::sleep(SETTLE);
                while changes.try_recv().is_ok() {}
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    });
}

/// The folder to delete when a profile stops syncing: `<root>/<id>` for a
/// profile set up here (its sync folder is inside it), the sync folder itself
/// for a joined one. Never `root` or anything outside it.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn working_copy_dir(root: &std::path::Path, folder: &std::path::Path) -> Option<std::path::PathBuf> {
    let rel = folder.strip_prefix(root).ok()?;
    let first = rel.components().next()?;
    Some(root.join(first))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn only_a_profiles_own_working_copy_is_removed() {
        let root = Path::new("/data/sync-mirror");
        assert_eq!(
            working_copy_dir(root, Path::new("/data/sync-mirror/p1/tend-home-1234")),
            Some(PathBuf::from("/data/sync-mirror/p1"))
        );
        assert_eq!(
            working_copy_dir(root, Path::new("/data/sync-mirror/joined-99")),
            Some(PathBuf::from("/data/sync-mirror/joined-99"))
        );
        assert_eq!(working_copy_dir(root, Path::new("/data/sync-mirror")), None);
        assert_eq!(working_copy_dir(root, Path::new("/elsewhere/tend-home")), None);
    }
}
