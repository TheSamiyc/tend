//! Checks every profile for due reminders and shows them as system
//! notifications. Runs while the app is open, including in the tray.

use std::time::Duration;

use chrono::{Local, NaiveDateTime};
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::AppState;

const INTERVAL: Duration = Duration::from_secs(20);
/// On start, catch up on reminders from the last few minutes only, so a
/// late start doesn't flood you.
const CATCH_UP_MINUTES: i64 = 10;

fn check(app: &AppHandle, since: NaiveDateTime, now: NaiveDateTime) {
    let state = app.state::<AppState>();
    let settings = state.settings.lock().unwrap().reminders.clone();
    let profiles: Vec<_> = state.profiles.lock().unwrap().list().to_vec();
    for p in profiles.into_iter().filter(|p| p.notify) {
        let store = match state.profiles.lock().unwrap().open_store(&p.id) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("reminders: cannot open profile {}: {e}", p.name);
                continue;
            }
        };
        let due = match store.due_reminders(&settings, since, now) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("reminders: {e}");
                continue;
            }
        };
        let tag = if profiles_count(app) > 1 { format!(" ({})", p.name) } else { String::new() };
        for r in due {
            let shown = app
                .notification()
                .builder()
                .title(format!("{}{tag}", r.title))
                .body(&r.body)
                .show();
            match shown {
                Ok(()) => {
                    let _ = store.mark_notified(&r.key);
                }
                Err(e) => eprintln!("reminders: could not show notification: {e}"),
            }
        }
    }
}

fn profiles_count(app: &AppHandle) -> usize {
    app.state::<AppState>().profiles.lock().unwrap().list().len()
}

pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        let mut since = Local::now().naive_local() - chrono::Duration::minutes(CATCH_UP_MINUTES);
        loop {
            let now = Local::now().naive_local();
            check(&app, since, now);
            since = now;
            std::thread::sleep(INTERVAL);
        }
    });
}
