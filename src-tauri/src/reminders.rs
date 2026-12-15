//! Reminders as system notifications.
//!
//! - Desktop: a loop checks every profile for due reminders while the app is
//!   open (including in the tray) and shows them.
//! - Phone: the app can be closed at any time, so instead the coming week's
//!   reminders are handed to the system's alarm scheduler, and rescheduled
//!   whenever something changes.

use std::sync::mpsc::Receiver;
use std::time::Duration;

use chrono::NaiveDateTime;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::AppState;

const INTERVAL: Duration = Duration::from_secs(20);
/// On start, catch up on reminders from the last few minutes only, so a
/// late start doesn't flood you.
const CATCH_UP_MINUTES: i64 = 10;

#[cfg_attr(mobile, allow(dead_code))]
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
            let shown = app.notification().builder().title(format!("{}{tag}", r.title)).body(&r.body).show();
            match shown {
                Ok(()) => {
                    let _ = store.mark_notified(&r.key);
                }
                Err(e) => eprintln!("reminders: could not show notification: {e}"),
            }
        }
    }
}

/// One notification for every reminder in `(since, until]`, which are then
/// marked as shown.
#[cfg(desktop)]
fn summarize_missed(app: &AppHandle, since: NaiveDateTime, until: NaiveDateTime) {
    let state = app.state::<AppState>();
    let settings = state.settings.lock().unwrap().reminders.clone();
    let profiles: Vec<_> = state.profiles.lock().unwrap().list().to_vec();
    let mut titles = Vec::new();
    for p in profiles.into_iter().filter(|p| p.notify) {
        let Ok(store) = state.profiles.lock().unwrap().open_store(&p.id) else { continue };
        let Ok(due) = store.due_reminders(&settings, since, until) else { continue };
        for r in due {
            let _ = store.mark_notified(&r.key);
            titles.push(r.title);
        }
    }
    if titles.is_empty() {
        return;
    }
    let mut body = titles.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if titles.len() > 3 {
        body.push_str(&format!(" and {} more", titles.len() - 3));
    }
    let title = if titles.len() == 1 {
        "1 reminder while you were away".to_string()
    } else {
        format!("{} reminders while you were away", titles.len())
    };
    if let Err(e) = app.notification().builder().title(title).body(body).show() {
        eprintln!("reminders: could not show notification: {e}");
    }
}

fn profiles_count(app: &AppHandle) -> usize {
    app.state::<AppState>().profiles.lock().unwrap().list().len()
}

pub fn start(app: AppHandle, changes: Receiver<()>) {
    #[cfg(mobile)]
    {
        mobile::start(app, changes);
    }
    #[cfg(desktop)]
    {
        drop(changes);
        start_desktop(app);
    }
}

#[cfg(desktop)]
fn start_desktop(app: AppHandle) {
    std::thread::spawn(move || {
        let catch_up = chrono::Duration::minutes(CATCH_UP_MINUTES);
        let mut since = chrono::Local::now().naive_local() - catch_up;
        loop {
            let now = chrono::Local::now().naive_local();
            // After sleep, sum up what was missed in one notice instead of a flood.
            let (missed, from) = tend_core::split_gap(since, now, catch_up);
            if let Some((a, b)) = missed {
                summarize_missed(&app, a, b);
            }
            check(&app, from, now);
            since = now;
            std::thread::sleep(INTERVAL);
        }
    });
}

#[cfg(mobile)]
mod mobile {
    use std::sync::mpsc::{Receiver, RecvTimeoutError};
    use std::time::Duration;

    use chrono::{Local, TimeZone};
    use tauri::{AppHandle, Manager};
    use tauri_plugin_notification::{NotificationExt, Schedule};

    use crate::AppState;

    /// How far ahead to schedule, and how many alarms at most (Android limits them).
    const DAYS_AHEAD: i64 = 7;
    const MAX_ALARMS: usize = 60;
    const REFRESH: Duration = Duration::from_secs(15 * 60);

    /// A stable notification id for a reminder key.
    fn id_for(key: &str) -> i32 {
        let mut h: u32 = 2166136261;
        for b in key.bytes() {
            h = (h ^ b as u32).wrapping_mul(16777619);
        }
        (h & 0x7fff_ffff) as i32
    }

    fn schedule_ahead(app: &AppHandle) {
        let state = app.state::<AppState>();
        let settings = state.settings.lock().unwrap().reminders.clone();
        let notifier = app.notification();
        let _ = notifier.cancel_all();
        let now = Local::now().naive_local();
        let until = now + chrono::Duration::days(DAYS_AHEAD);
        let profiles: Vec<_> = state.profiles.lock().unwrap().list().to_vec();
        let many = profiles.len() > 1;
        let mut all = Vec::new();
        for p in profiles.iter().filter(|p| p.notify) {
            let Ok(store) = state.profiles.lock().unwrap().open_store(&p.id) else { continue };
            match store.reminders_between(&settings, now, until) {
                Ok(list) => all.extend(list.into_iter().map(|r| (p.name.clone(), r))),
                Err(e) => eprintln!("reminders: {e}"),
            }
        }
        all.sort_by(|a, b| a.1.at.cmp(&b.1.at));
        for (profile, r) in all.into_iter().take(MAX_ALARMS) {
            let Ok(at) = tend_core::time_parse(&r.at) else { continue };
            let Some(local) = Local.from_local_datetime(&at).earliest() else { continue };
            let Ok(date) = time::OffsetDateTime::from_unix_timestamp(local.timestamp()) else { continue };
            let title = if many { format!("{} ({profile})", r.title) } else { r.title.clone() };
            let res = notifier
                .builder()
                .id(id_for(&r.key))
                .title(title)
                .body(&r.body)
                .schedule(Schedule::At { date, repeating: false, allow_while_idle: true })
                .show();
            if let Err(e) = res {
                eprintln!("reminders: could not schedule: {e}");
            }
        }
    }

    pub fn start(app: AppHandle, changes: Receiver<()>) {
        std::thread::spawn(move || loop {
            schedule_ahead(&app);
            match changes.recv_timeout(REFRESH) {
                Ok(()) => {
                    std::thread::sleep(Duration::from_secs(2));
                    while changes.try_recv().is_ok() {}
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        });
    }
}
