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

/// What a phone hands to Android's alarm scheduler (`ReminderAlarms.kt`):
/// the coming weeks' reminders in local wall-clock time, so they stay right
/// when the time zone changes. Android shows them one alarm at a time,
/// without tend running.
#[cfg_attr(desktop, allow(dead_code))]
pub(crate) mod plan {
    use chrono::{Duration, NaiveDateTime, NaiveTime};
    use serde::Serialize;
    use tend_core::Reminder;

    /// How far ahead to plan, and how many reminders at most.
    pub const DAYS_AHEAD: i64 = 60;
    pub const MAX_ITEMS: usize = 1000;
    const KEEP_OPEN_KEY: &str = "tend:open-to-continue";

    #[derive(Debug, Clone, PartialEq, Serialize)]
    pub struct Item {
        pub id: i32,
        /// Local time, `YYYY-MM-DDTHH:MM`.
        pub at: String,
        pub title: String,
        pub body: String,
    }

    /// A stable notification id for a reminder key.
    pub fn id_for(key: &str) -> i32 {
        let mut h: u32 = 2166136261;
        for b in key.bytes() {
            h = (h ^ b as u32).wrapping_mul(16777619);
        }
        (h & 0x7fff_ffff) as i32
    }

    /// `found` holds each profile's name with its reminders in
    /// `(now, now + DAYS_AHEAD]`. Returns them in time order, at most
    /// `MAX_ITEMS`, plus a last notice that asks to open tend before the plan
    /// runs out. No reminders on anywhere: an empty plan.
    pub fn build(
        found: Vec<(String, Reminder)>,
        many: bool,
        now: NaiveDateTime,
        day_start: NaiveTime,
        any_on: bool,
    ) -> Vec<Item> {
        if !any_on {
            return Vec::new();
        }
        let mut found = found;
        found.sort_by(|a, b| a.1.at.cmp(&b.1.at).then_with(|| a.1.key.cmp(&b.1.key)));
        let capped = found.len() > MAX_ITEMS;
        found.truncate(MAX_ITEMS);
        let mut items: Vec<Item> = found
            .into_iter()
            .map(|(profile, r)| Item {
                id: id_for(&r.key),
                title: if many { format!("{} ({profile})", r.title) } else { r.title },
                body: r.body,
                at: r.at,
            })
            .collect();
        // The plan ends at the horizon, or at its last reminder when cut short.
        let last_day = (now + Duration::days(DAYS_AHEAD - 1)).date().and_time(day_start);
        let mut notice_at = tend_core::time_format(last_day, false);
        if capped {
            if let Some(last) = items.last() {
                notice_at = notice_at.min(last.at.clone());
            }
        }
        let until = tend_core::time_format(now + Duration::days(DAYS_AHEAD), false);
        let until = if capped { items.last().map(|i| i.at.clone()).unwrap_or(until) } else { until };
        let date = until.get(..10).unwrap_or(&until).to_string();
        items.push(Item {
            id: id_for(KEEP_OPEN_KEY),
            at: notice_at,
            title: "Open tend to keep reminders coming".into(),
            body: format!("Reminders after {date} are set up the next time you open tend."),
        });
        items
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use chrono::NaiveDate;

        fn r(key: &str, at: &str) -> Reminder {
            Reminder { key: key.into(), title: key.into(), body: "b".into(), at: at.into() }
        }

        fn now() -> NaiveDateTime {
            NaiveDate::from_ymd_opt(2026, 12, 15).unwrap().and_hms_opt(15, 37, 0).unwrap()
        }

        fn nine() -> NaiveTime {
            NaiveTime::from_hms_opt(9, 0, 0).unwrap()
        }

        #[test]
        fn plan_is_in_time_order_and_ends_with_a_notice() {
            let found = vec![
                ("Work".to_string(), r("b", "2026-12-17T10:00")),
                ("Home".to_string(), r("a", "2026-12-16T08:00")),
            ];
            let items = build(found, true, now(), nine(), true);
            assert_eq!(items.len(), 3);
            assert_eq!(items[0].at, "2026-12-16T08:00");
            assert_eq!(items[0].title, "a (Home)");
            assert_eq!(items[1].title, "b (Work)");
            assert_eq!(items[0].id, id_for("a"));
            // 59 days on, at the start of the day.
            assert_eq!(items[2].at, "2027-02-12T09:00");
            assert!(items[2].body.contains("2027-02-13"), "{}", items[2].body);
        }

        #[test]
        fn one_profile_titles_have_no_tag() {
            let items = build(vec![("Home".into(), r("a", "2026-12-16T08:00"))], false, now(), nine(), true);
            assert_eq!(items[0].title, "a");
        }

        #[test]
        fn reminders_off_everywhere_plans_nothing() {
            assert!(build(Vec::new(), false, now(), nine(), false).is_empty());
            // On, but nothing coming: just the notice, so a long absence is noticed.
            assert_eq!(build(Vec::new(), false, now(), nine(), true).len(), 1);
        }

        #[test]
        fn a_cut_short_plan_asks_to_open_tend_at_its_last_reminder() {
            let found: Vec<_> = (0..MAX_ITEMS + 5)
                .map(|i| {
                    let at = now() + Duration::minutes(10 * (i as i64 + 1));
                    ("P".to_string(), r(&format!("k{i}"), &tend_core::time_format(at, false)))
                })
                .collect();
            let items = build(found, false, now(), nine(), true);
            assert_eq!(items.len(), MAX_ITEMS + 1);
            let last = &items[MAX_ITEMS - 1];
            let notice = &items[MAX_ITEMS];
            assert_eq!(notice.at, last.at);
            assert!(notice.body.contains(&last.at[..10]));
        }

        #[test]
        fn ids_are_stable_and_positive() {
            assert_eq!(id_for("task:1:2026-12-16"), id_for("task:1:2026-12-16"));
            assert_ne!(id_for("task:1:2026-12-16"), id_for("task:1:2026-12-17"));
            assert!(id_for("x") >= 0);
        }
    }
}

#[cfg(mobile)]
mod mobile {
    use std::sync::mpsc::{Receiver, RecvTimeoutError};
    use std::time::Duration;

    use chrono::Local;
    use tauri::{AppHandle, Manager};

    use super::plan;
    use crate::AppState;

    const REFRESH: Duration = Duration::from_secs(15 * 60);

    fn build(app: &AppHandle) -> Vec<plan::Item> {
        let state = app.state::<AppState>();
        let settings = state.settings.lock().unwrap().reminders.clone();
        let now = Local::now().naive_local();
        let until = now + chrono::Duration::days(plan::DAYS_AHEAD);
        let profiles: Vec<_> = state.profiles.lock().unwrap().list().to_vec();
        let many = profiles.len() > 1;
        let on: Vec<_> = profiles.iter().filter(|p| p.notify).collect();
        let mut found = Vec::new();
        for p in &on {
            let Ok(store) = state.profiles.lock().unwrap().open_store(&p.id) else { continue };
            match store.reminders_between(&settings, now, until) {
                Ok(list) => found.extend(list.into_iter().map(|r| (p.name.clone(), r))),
                Err(e) => eprintln!("reminders: {e}"),
            }
        }
        plan::build(found, many, now, settings.day_start(), settings.enabled && !on.is_empty())
    }

    pub fn start(app: AppHandle, changes: Receiver<()>) {
        std::thread::spawn(move || {
            // Earlier versions scheduled through the notification plugin.
            #[cfg(target_os = "android")]
            {
                use tauri_plugin_notification::NotificationExt;
                let _ = app.notification().cancel_all();
            }
            loop {
                let items = build(&app);
                #[cfg(target_os = "android")]
                if let Err(e) = crate::android_alarms::set_plan(&app, &items) {
                    eprintln!("reminders: could not schedule: {e}");
                }
                #[cfg(not(target_os = "android"))]
                drop(items);
                match changes.recv_timeout(REFRESH) {
                    Ok(()) => {
                        std::thread::sleep(Duration::from_secs(2));
                        while changes.try_recv().is_ok() {}
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
    }
}
