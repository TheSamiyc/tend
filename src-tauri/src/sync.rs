//! Background sync: every synced profile is synced shortly after a local
//! change, every minute, and on start. When another device's edits arrive
//! for the open profile, the window is told to refresh.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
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

/// Sync every synced profile now. Returns problems, one per profile.
pub fn sync_all(app: &AppHandle) -> Vec<SyncError> {
    let state = app.state::<AppState>();
    let mut errors = Vec::new();
    let mut active_changed = false;
    {
        let mut mgr = state.profiles.lock().unwrap();
        let active = mgr.active().map(|p| p.id.clone()).unwrap_or_default();
        let ids: Vec<(String, String)> = mgr.list().iter().map(|p| (p.id.clone(), p.name.clone())).collect();
        for (id, name) in ids {
            match mgr.sync_profile(&id) {
                Ok(Some(r)) if r.pulled > 0 && id == active => active_changed = true,
                Ok(_) => {}
                Err(e) => errors.push(SyncError { profile: name, message: e.to_string() }),
            }
        }
    }
    if active_changed {
        let _ = app.emit("data-changed", ());
    }
    let _ = app.emit("sync-status", errors.clone());
    errors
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
