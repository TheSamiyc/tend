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
/// Reminders up to this late still show one by one; older ones (tend was
/// closed, or the computer slept) are summed up in one notice.
const CATCH_UP_MINUTES: i64 = 10;
/// How far back that summary looks after tend was closed.
const MISSED_DAYS: i64 = 7;
/// Where the desktop loop notes how far it has checked, so the next start
/// knows what was missed while tend was closed.
const CHECKED_FILE: &str = "reminders-checked.txt";

#[cfg_attr(mobile, allow(dead_code))]
fn check(app: &AppHandle, since: NaiveDateTime, now: NaiveDateTime) {
    let state = app.state::<AppState>();
    let app_settings = state.settings.lock().unwrap().reminders.clone();
    let profiles: Vec<_> = state.profiles.lock().unwrap().list().to_vec();
    let mut any = false;
    for p in profiles.into_iter().filter(|p| p.notify) {
        let settings = p.reminder_settings(&app_settings);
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
                    any = true;
                }
                Err(e) => eprintln!("reminders: could not show notification: {e}"),
            }
        }
    }
    if any {
        // The window's list of recent reminders.
        use tauri::Emitter;
        let _ = app.emit("reminders-changed", ());
    }
}

/// One notification for every reminder in `(since, until]`, which are then
/// marked as shown.
#[cfg(desktop)]
fn summarize_missed(app: &AppHandle, since: NaiveDateTime, until: NaiveDateTime) {
    let state = app.state::<AppState>();
    let app_settings = state.settings.lock().unwrap().reminders.clone();
    let profiles: Vec<_> = state.profiles.lock().unwrap().list().to_vec();
    let mut titles = Vec::new();
    for p in profiles.into_iter().filter(|p| p.notify) {
        let settings = p.reminder_settings(&app_settings);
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
    let body = format!("{body}. They're under Reminders in tend.");
    if let Err(e) = app.notification().builder().title(title).body(body).show() {
        eprintln!("reminders: could not show notification: {e}");
    }
    use tauri::Emitter;
    let _ = app.emit("reminders-changed", ());
}

/// Where to start checking when tend starts: where the last run stopped,
/// at most `MISSED_DAYS` back, or a few minutes back on a first run (or if
/// the clock was turned back).
#[cfg_attr(mobile, allow(dead_code))]
fn first_since(last: Option<NaiveDateTime>, now: NaiveDateTime) -> NaiveDateTime {
    let recent = now - chrono::Duration::minutes(CATCH_UP_MINUTES);
    match last {
        Some(l) if l <= now => l.max(now - chrono::Duration::days(MISSED_DAYS)),
        _ => recent,
    }
}

#[cfg_attr(mobile, allow(dead_code))]
fn read_checked(dir: &std::path::Path) -> Option<NaiveDateTime> {
    let text = std::fs::read_to_string(dir.join(CHECKED_FILE)).ok()?;
    NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%dT%H:%M:%S").ok()
}

#[cfg_attr(mobile, allow(dead_code))]
fn write_checked(dir: &std::path::Path, at: NaiveDateTime) {
    let tmp = dir.join(format!("{CHECKED_FILE}.tmp"));
    let ok = std::fs::write(&tmp, at.format("%Y-%m-%dT%H:%M:%S").to_string())
        .and_then(|_| std::fs::rename(&tmp, dir.join(CHECKED_FILE)));
    if let Err(e) = ok {
        eprintln!("reminders: could not note the last check: {e}");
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
        let dir = app.state::<AppState>().data_dir.clone();
        let mut since = first_since(read_checked(&dir), chrono::Local::now().naive_local());
        let mut noted: Option<NaiveDateTime> = None;
        loop {
            let now = chrono::Local::now().naive_local();
            // After sleep or a time closed, sum up what was missed in one
            // notice instead of a flood.
            let (missed, from) = tend_core::split_gap(since, now, catch_up);
            if let Some((a, b)) = missed {
                summarize_missed(&app, a, b);
            }
            check(&app, from, now);
            since = now;
            // Note progress about once a minute, not on every check.
            if noted.is_none_or(|n| now - n >= chrono::Duration::minutes(1)) {
                write_checked(&dir, now);
                noted = Some(now);
            }
            std::thread::sleep(INTERVAL);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
    }

    #[test]
    fn a_start_picks_up_where_the_last_run_stopped() {
        let now = t("2026-12-15T09:00");
        assert_eq!(first_since(None, now), t("2026-12-15T08:50"), "first run: the last few minutes");
        assert_eq!(first_since(Some(t("2026-12-14T22:00")), now), t("2026-12-14T22:00"), "closed overnight");
        assert_eq!(first_since(Some(t("2026-11-01T00:00")), now), t("2026-12-08T09:00"), "at most a week back");
        assert_eq!(first_since(Some(t("2026-12-16T00:00")), now), t("2026-12-15T08:50"), "clock turned back");
    }

    #[test]
    fn the_last_check_is_kept_between_runs() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_checked(dir.path()), None);
        let at = NaiveDateTime::parse_from_str("2026-12-15T09:00:42", "%Y-%m-%dT%H:%M:%S").unwrap();
        write_checked(dir.path(), at);
        assert_eq!(read_checked(dir.path()), Some(at));
        std::fs::write(dir.path().join(CHECKED_FILE), "garbage").unwrap();
        assert_eq!(read_checked(dir.path()), None);
    }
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
            Reminder {
                key: key.into(),
                title: key.into(),
                body: "b".into(),
                at: at.into(),
                kind: "task".into(),
                item_id: "1".into(),
                item_when: at.into(),
            }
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
            match store.reminders_between(&p.reminder_settings(&settings), now, until) {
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
