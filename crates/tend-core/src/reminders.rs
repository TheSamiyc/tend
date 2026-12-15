//! Which reminders are due. The app asks every so often and shows a system
//! notification for each one, then marks it so it never fires twice.
//!
//! - Timed tasks remind at their due time; date-only tasks at `day_start`.
//! - Timed events remind `event_lead_minutes` before they start; all-day
//!   events at `day_start` on their first day.

use chrono::{Duration, NaiveDateTime, NaiveTime};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::time::{format, is_date_only, now_stamp, parse};
use crate::{Result, Store};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ReminderSettings {
    pub enabled: bool,
    pub event_lead_minutes: i64,
    /// When date-only tasks and all-day events remind, as `HH:MM`.
    pub day_start: String,
}

impl Default for ReminderSettings {
    fn default() -> Self {
        Self { enabled: true, event_lead_minutes: 10, day_start: "09:00".into() }
    }
}

impl ReminderSettings {
    /// When date-only items remind: the start of the day, 09:00 if unset.
    pub fn day_start(&self) -> NaiveTime {
        NaiveTime::parse_from_str(&self.day_start, "%H:%M").unwrap_or(NaiveTime::from_hms_opt(9, 0, 0).unwrap())
    }
}

/// Split the time since the last reminder check. If more than `max` has
/// passed (the computer slept), returns the older part, whose reminders
/// should be summed up in one notice rather than replayed one by one, and
/// the start of the part to check normally.
pub fn split_gap(
    since: NaiveDateTime,
    now: NaiveDateTime,
    max: Duration,
) -> (Option<(NaiveDateTime, NaiveDateTime)>, NaiveDateTime) {
    if now - since > max {
        let cut = now - max;
        (Some((since, cut)), cut)
    } else {
        (None, since)
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Reminder {
    /// Unique per item and date, so a repeating item reminds again next time.
    pub key: String,
    pub title: String,
    pub body: String,
    pub at: String,
}

fn when(dt: NaiveDateTime) -> String {
    dt.format("%-I:%M %p").to_string()
}

impl Store {
    /// Reminders whose time is in `(since, now]` and that haven't been shown.
    pub fn due_reminders(
        &self,
        settings: &ReminderSettings,
        since: NaiveDateTime,
        now: NaiveDateTime,
    ) -> Result<Vec<Reminder>> {
        let all = self.reminders_between(settings, since, now)?;
        let mut seen = self.conn.prepare_cached("SELECT 1 FROM notified WHERE key = ?1")?;
        let mut fresh = Vec::new();
        for r in all {
            if !seen.exists([&r.key])? {
                fresh.push(r);
            }
        }
        Ok(fresh)
    }

    /// Every reminder whose time is in `(since, now]`, shown or not. Phones
    /// use this to schedule the coming days' reminders ahead of time.
    pub fn reminders_between(
        &self,
        settings: &ReminderSettings,
        since: NaiveDateTime,
        now: NaiveDateTime,
    ) -> Result<Vec<Reminder>> {
        if !settings.enabled {
            return Ok(Vec::new());
        }
        let day_start = settings.day_start();
        let mut out = Vec::new();

        // Tasks: a date-only due fires at day_start, so look a day back for those.
        let from = format(since - Duration::days(1), true);
        let to = format(now + Duration::days(1), true);
        for t in self.tasks_due_between(&from, &to)? {
            let due = t.due.as_deref().unwrap();
            let at = if is_date_only(due) { parse(due)?.date().and_time(day_start) } else { parse(due)? };
            if at > since && at <= now {
                let body = if is_date_only(due) { "Due today".to_string() } else { format!("Due at {}", when(at)) };
                out.push(Reminder { key: format!("task:{}:{due}", t.id), title: t.title, body, at: format(at, false) });
            }
        }

        // Events: look ahead by the lead time, and a day for all-day ones.
        let lead = Duration::minutes(settings.event_lead_minutes.max(0));
        let from = format(since - Duration::days(1), true);
        let to = format(now + lead + Duration::days(1), true);
        for o in self.events_between(&from, &to)? {
            let start = parse(&o.start)?;
            let at = if o.event.all_day { start.date().and_time(day_start) } else { start - lead };
            if at > since && at <= now {
                let mut body = if o.event.all_day { "Today".to_string() } else { format!("Starts at {}", when(start)) };
                if !o.event.location.is_empty() {
                    body.push_str(&format!(" · {}", o.event.location));
                }
                out.push(Reminder {
                    key: format!("event:{}:{}", o.event.id, o.start),
                    title: o.event.title,
                    body,
                    at: format(at, false),
                });
            }
        }

        out.sort_by(|a, b| a.at.cmp(&b.at));
        Ok(out)
    }

    pub fn mark_notified(&self, key: &str) -> Result<()> {
        self.conn.execute("INSERT OR IGNORE INTO notified (key, at) VALUES (?1, ?2)", params![key, now_stamp()])?;
        // Keep the table small: forget entries older than 60 days.
        let cutoff = (chrono::Utc::now() - Duration::days(60)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        self.conn.execute("DELETE FROM notified WHERE at < ?1", [cutoff])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EventInput, TaskInput};

    fn t(s: &str) -> NaiveDateTime {
        parse(s).unwrap()
    }

    #[test]
    fn long_gaps_are_split() {
        let max = Duration::minutes(10);
        assert_eq!(split_gap(t("2026-12-14T09:00"), t("2026-12-14T09:01"), max), (None, t("2026-12-14T09:00")));
        assert_eq!(
            split_gap(t("2026-12-14T01:00"), t("2026-12-14T09:00"), max),
            (Some((t("2026-12-14T01:00"), t("2026-12-14T08:50"))), t("2026-12-14T08:50"))
        );
    }

    #[test]
    fn tasks_and_events_fire_once() {
        let s = Store::open_in_memory().unwrap();
        let cfg = ReminderSettings::default();
        s.create_task(TaskInput {
            title: "Call bank".into(),
            due: Some("2026-12-14T14:00".into()),
            ..Default::default()
        })
        .unwrap();
        s.create_task(TaskInput { title: "Bins".into(), due: Some("2026-12-14".into()), ..Default::default() })
            .unwrap();
        s.create_event(EventInput {
            title: "Dentist".into(),
            location: "Main St".into(),
            start: "2026-12-14T15:00".into(),
            ..Default::default()
        })
        .unwrap();
        s.create_event(EventInput {
            title: "Trip".into(),
            start: "2026-12-15".into(),
            all_day: true,
            ..Default::default()
        })
        .unwrap();

        let got = s.due_reminders(&cfg, t("2026-12-14T08:00"), t("2026-12-14T14:45")).unwrap();
        let titles: Vec<_> = got.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(titles, vec!["Bins", "Call bank"]);

        let got = s.due_reminders(&cfg, t("2026-12-14T14:45"), t("2026-12-14T14:50")).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title, "Dentist");
        assert_eq!(got[0].body, "Starts at 3:00 PM · Main St");
        s.mark_notified(&got[0].key).unwrap();
        assert!(s
            .due_reminders(&cfg, t("2026-12-14T14:00"), t("2026-12-14T15:00"))
            .unwrap()
            .iter()
            .all(|r| r.title != "Dentist"));

        let got = s.due_reminders(&cfg, t("2026-12-15T08:59"), t("2026-12-15T09:00")).unwrap();
        assert_eq!(got.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), vec!["Trip"]);
    }

    #[test]
    fn repeating_items_remind_each_time_and_can_be_disabled() {
        let s = Store::open_in_memory().unwrap();
        let mut cfg = ReminderSettings::default();
        s.create_event(EventInput {
            title: "Standup".into(),
            start: "2026-12-14T09:00".into(),
            rrule: Some("FREQ=DAILY".into()),
            ..Default::default()
        })
        .unwrap();
        let a = s.due_reminders(&cfg, t("2026-12-14T08:49"), t("2026-12-14T08:50")).unwrap();
        let b = s.due_reminders(&cfg, t("2026-12-15T08:49"), t("2026-12-15T08:50")).unwrap();
        assert_eq!((a.len(), b.len()), (1, 1));
        assert_ne!(a[0].key, b[0].key);
        // Looking ahead a week finds every day's standup.
        assert_eq!(s.reminders_between(&cfg, t("2026-12-14T00:00"), t("2026-12-21T00:00")).unwrap().len(), 7);
        cfg.enabled = false;
        assert!(s.due_reminders(&cfg, t("2026-12-15T08:49"), t("2026-12-15T08:50")).unwrap().is_empty());
    }
}
