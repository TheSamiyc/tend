//! Which reminders are due. The app asks every so often and shows a system
//! notification for each one, then marks it so it never fires twice.
//!
//! - Timed tasks remind at their due time; date-only tasks at `day_start`.
//! - Timed events remind `event_lead_minutes` before they start; all-day
//!   events at `day_start` on their first day.

use chrono::{Duration, NaiveDateTime, NaiveTime};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::time::{format, is_date_only, now_stamp, parse};
use crate::{Result, Store};

/// Most reminders one task or event can have.
pub const MAX_ITEM_REMINDERS: usize = 5;
/// Furthest ahead of its time a reminder can be: four weeks, in minutes.
pub const MAX_REMINDER_LEAD: u32 = 4 * 7 * 24 * 60;

/// A task's or event's own reminders: minutes before it (before `day_start`
/// on its day, for date-only items). None: the profile's default. Empty: none.
pub(crate) fn clean_offsets(v: Option<Vec<u32>>) -> Result<Option<Vec<u32>>> {
    let Some(mut v) = v else { return Ok(None) };
    if v.iter().any(|m| *m > MAX_REMINDER_LEAD) {
        return Err(crate::Error::Invalid("a reminder can be at most four weeks ahead".into()));
    }
    v.sort_unstable();
    v.dedup();
    if v.len() > MAX_ITEM_REMINDERS {
        return Err(crate::Error::Invalid(format!("at most {MAX_ITEM_REMINDERS} reminders per item")));
    }
    Ok(Some(v))
}

/// Stored as JSON text (`[0,60]`); NULL for the default.
pub(crate) fn encode_offsets(v: &Option<Vec<u32>>) -> Option<String> {
    v.as_ref().map(|v| serde_json::to_string(v).unwrap_or_else(|_| "[]".into()))
}

/// A value another device wrote that can't be read counts as the default.
pub(crate) fn decode_offsets(v: Option<String>) -> Option<Vec<u32>> {
    v.and_then(|s| serde_json::from_str(&s).ok())
}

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
    /// Check the settings: the lead time within four weeks, the start of
    /// the day as `HH:MM`.
    pub fn clean(mut self) -> Result<Self> {
        if !(0..=MAX_REMINDER_LEAD as i64).contains(&self.event_lead_minutes) {
            return Err(crate::Error::Invalid("the reminder lead time must be between 0 and four weeks".into()));
        }
        let t = NaiveTime::parse_from_str(self.day_start.trim(), "%H:%M")
            .map_err(|_| crate::Error::Invalid(format!("not a time of day: {}", self.day_start)))?;
        self.day_start = t.format("%H:%M").to_string();
        Ok(self)
    }

    /// When date-only items remind: the start of the day, 09:00 if unset.
    pub fn day_start(&self) -> NaiveTime {
        NaiveTime::parse_from_str(&self.day_start, "%H:%M").unwrap_or(NaiveTime::from_hms_opt(9, 0, 0).unwrap())
    }
}

/// When a reminder snoozed at `now` comes back: `10m`, `1h`, `3h`, or
/// `tomorrow` (at the start of the day). Times are rounded up to the next
/// minute. None for anything else.
pub fn snooze_time(choice: &str, now: NaiveDateTime, settings: &ReminderSettings) -> Option<NaiveDateTime> {
    use chrono::Timelike;
    let later = |m: i64| {
        let t = now + Duration::minutes(m);
        let whole = t.with_second(0)?.with_nanosecond(0)?;
        Some(if whole < t { whole + Duration::minutes(1) } else { whole })
    };
    match choice {
        "10m" => later(10),
        "1h" => later(60),
        "3h" => later(180),
        "tomorrow" => Some((now.date() + Duration::days(1)).and_time(settings.day_start())),
        _ => None,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Reminder {
    /// Unique per item, date and reminder time, so a repeating item reminds
    /// again next time and an item with two reminders reminds twice.
    pub key: String,
    pub title: String,
    pub body: String,
    pub at: String,
    /// "task" or "event".
    pub kind: String,
    /// The task's or event's id.
    pub item_id: String,
    /// When it is due or starts: the date for date-only items.
    pub item_when: String,
}

fn when(dt: NaiveDateTime) -> String {
    dt.format("%-I:%M %p").to_string()
}

fn day(d: chrono::NaiveDate) -> String {
    d.format("%a, %b %-d").to_string()
}

/// "Due at 2:00 PM", or "Due Tue, Dec 15 at 2:00 PM" when it reminds on an
/// earlier day.
fn describe(verb: &str, item: NaiveDateTime, date_only: bool, at: NaiveDateTime, today: &str) -> String {
    let same_day = item.date() == at.date();
    match (date_only, same_day) {
        (true, true) => today.to_string(),
        (true, false) => format!("{verb} {}", day(item.date())),
        (false, true) => format!("{verb} at {}", when(item)),
        (false, false) => format!("{verb} {} at {}", day(item.date()), when(item)),
    }
}

/// The reminder key for one of an item's reminders. Its default reminder
/// keeps the key earlier versions used, so it doesn't fire again after an update.
fn key(base: String, offset: u32, default: u32) -> String {
    if offset == default {
        base
    } else {
        format!("{base}@{offset}")
    }
}

/// The part of a key that names the reminder, without a snooze.
fn base_key(key: &str) -> &str {
    key.split('~').next().unwrap_or(key)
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

    /// The furthest ahead any of `table`'s items reminds, in minutes.
    fn longest_lead(&self, table: &str, open: &str) -> Result<u32> {
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT reminders FROM {table} WHERE deleted = 0 AND {open} AND reminders IS NOT NULL AND reminders != '[]'"
        ))?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        let mut max = 0;
        for r in rows {
            if let Some(v) = decode_offsets(Some(r?)) {
                max = max.max(v.into_iter().max().unwrap_or(0).min(MAX_REMINDER_LEAD));
            }
        }
        Ok(max)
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

        // Tasks: by default at their due time, or at day_start for a
        // date-only due. Look a day back for those, and ahead by the longest
        // reminder any task has.
        let ahead = Duration::minutes(self.longest_lead("tasks", "completed_at IS NULL")?.into());
        let from = format(since - Duration::days(1), true);
        let to = format(now + ahead + Duration::days(1), true);
        for t in self.tasks_due_between(&from, &to)? {
            let due = t.due.as_deref().unwrap();
            let date_only = is_date_only(due);
            let item = parse(due)?;
            let base = if date_only { item.date().and_time(day_start) } else { item };
            for offset in t.reminders.clone().unwrap_or_else(|| vec![0]) {
                let at = base - Duration::minutes(offset.into());
                if at > since && at <= now {
                    out.push(Reminder {
                        key: key(format!("task:{}:{due}", t.id), offset, 0),
                        title: t.title.clone(),
                        body: describe("Due", item, date_only, at, "Due today"),
                        at: format(at, false),
                        kind: "task".into(),
                        item_id: t.id.clone(),
                        item_when: due.to_string(),
                    });
                }
            }
        }

        // Events: by default `event_lead_minutes` before a timed one, and
        // at day_start on an all-day one's first day.
        let lead = settings.event_lead_minutes.clamp(0, MAX_REMINDER_LEAD.into()) as u32;
        let ahead = Duration::minutes(lead.max(self.longest_lead("events", "cancelled = 0")?).into());
        let from = format(since - Duration::days(1), true);
        let to = format(now + ahead + Duration::days(1), true);
        for o in self.events_between(&from, &to)? {
            let start = parse(&o.start)?;
            let all_day = o.event.all_day;
            let base = if all_day { start.date().and_time(day_start) } else { start };
            let default = if all_day { 0 } else { lead };
            for offset in o.event.reminders.clone().unwrap_or_else(|| vec![default]) {
                let at = base - Duration::minutes(offset.into());
                if at > since && at <= now {
                    let mut body = describe("Starts", start, all_day, at, "Today");
                    if !o.event.location.is_empty() {
                        body.push_str(&format!(" · {}", o.event.location));
                    }
                    out.push(Reminder {
                        key: key(format!("event:{}:{}", o.event.id, o.start), offset, default),
                        title: o.event.title.clone(),
                        body,
                        at: format(at, false),
                        kind: "event".into(),
                        item_id: o.event.id.clone(),
                        item_when: o.start.clone(),
                    });
                }
            }
        }

        // Habits with a reminder time, on days they are due and not met yet.
        let mut day = since.date();
        while day <= now.date() {
            for (h, time) in self.habits_to_remind(day)? {
                let at = day.and_time(time);
                if at > since && at <= now {
                    let date = format(day.and_time(NaiveTime::MIN), true);
                    out.push(Reminder {
                        key: format!("habit:{}:{date}", h.id),
                        title: h.name,
                        body: "Not done yet today".into(),
                        at: format(at, false),
                        kind: "habit".into(),
                        item_id: h.id,
                        item_when: date,
                    });
                }
            }
            day += Duration::days(1);
        }

        // The end of a focus session or a break, at its planned end.
        for (e, end) in self.planned_ends()? {
            if end > since && end <= now {
                let focus = e.kind == crate::TimeKind::Focus;
                let what =
                    e.task_title.clone().filter(|t| !t.is_empty()).map(|t| format!(" on {t}")).unwrap_or_default();
                out.push(Reminder {
                    key: format!("focus:{}", e.id),
                    title: if focus { "Focus session done".into() } else { "Break's over".into() },
                    body: if focus {
                        format!("{} minutes{what}. Time for a break.", e.planned.unwrap_or(0))
                    } else {
                        "Ready for the next focus session?".into()
                    },
                    at: format(end, false),
                    kind: "focus".into(),
                    item_id: e.id,
                    item_when: format(end, false),
                });
            }
        }

        // Snoozed reminders, at the time they were put off to. Their key
        // carries that time, so snoozing twice reminds twice.
        let mut st = self.conn.prepare_cached(
            "SELECT key, kind, item_id, item_when, title, body, until FROM snoozed s \
             WHERE until > ?1 AND until <= ?2 AND NOT EXISTS (SELECT 1 FROM tasks t WHERE s.kind = 'task' \
             AND t.id = s.item_id AND (t.deleted = 1 OR t.completed_at IS NOT NULL)) \
             AND NOT EXISTS (SELECT 1 FROM events e WHERE s.kind = 'event' AND e.id = s.item_id AND e.deleted = 1)",
        )?;
        let snoozed = st.query_map(params![format(since, false), format(now, false)], |r| {
            let until: String = r.get(6)?;
            Ok(Reminder {
                key: format!("{}~{until}", r.get::<_, String>(0)?),
                kind: r.get(1)?,
                item_id: r.get(2)?,
                item_when: r.get(3)?,
                title: r.get(4)?,
                body: r.get(5)?,
                at: until,
            })
        })?;
        for r in snoozed {
            out.push(r?);
        }

        out.sort_by(|a, b| a.at.cmp(&b.at));
        Ok(out)
    }

    pub fn mark_notified(&self, key: &str) -> Result<()> {
        self.conn.execute("INSERT OR IGNORE INTO notified (key, at) VALUES (?1, ?2)", params![key, now_stamp()])?;
        // Keep the tables small: forget entries older than 60 days.
        let cutoff = (chrono::Utc::now() - Duration::days(60)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        self.conn.execute("DELETE FROM notified WHERE at < ?1", [cutoff])?;
        let old = format(chrono::Local::now().naive_local() - Duration::days(60), false);
        self.conn.execute("DELETE FROM snoozed WHERE until < ?1", [old])?;
        Ok(())
    }

    /// Remind again at `until` (local time). Snoozing a snoozed reminder
    /// moves it. The reminder counts as shown.
    pub fn snooze_reminder(&self, r: &Reminder, until: &str) -> Result<()> {
        let until = format(parse(until)?, false);
        self.conn.execute(
            "INSERT OR REPLACE INTO snoozed (key, kind, item_id, item_when, title, body, until) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![base_key(&r.key), r.kind, r.item_id, r.item_when, r.title, r.body, until],
        )?;
        self.mark_notified(&r.key)
    }

    /// Take a reminder off the recent reminders list.
    pub fn dismiss_reminder(&self, key: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO notified (key, at, dismissed) VALUES (?1, ?2, 1) \
             ON CONFLICT(key) DO UPDATE SET dismissed = 1",
            params![key, now_stamp()],
        )?;
        Ok(())
    }

    /// Reminders of the last `hours` up to `now`, newest first, for a list
    /// to act on: those snoozed, put away, or about finished tasks are left
    /// out. Each reminder that was snoozed shows once, at its latest time.
    pub fn recent_reminders(
        &self,
        settings: &ReminderSettings,
        now: NaiveDateTime,
        hours: i64,
    ) -> Result<Vec<Reminder>> {
        let all = self.reminders_between(settings, now - Duration::hours(hours), now)?;
        let mut away = self.conn.prepare_cached("SELECT 1 FROM notified WHERE key = ?1 AND dismissed = 1")?;
        let mut snoozed = self.conn.prepare_cached("SELECT until FROM snoozed WHERE key = ?1")?;
        let mut out = Vec::new();
        for r in all {
            if away.exists([&r.key])? {
                continue;
            }
            // Snoozed: only its snoozed copy shows, once that time has come.
            let until: Option<String> = snoozed.query_row([base_key(&r.key)], |row| row.get(0)).optional()?;
            match until {
                Some(u) if r.key.contains('~') => {
                    if !r.key.ends_with(&format!("~{u}")) {
                        continue;
                    }
                }
                Some(_) => continue,
                None => {}
            }
            out.push(r);
        }
        out.reverse();
        Ok(out)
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

    #[test]
    fn snooze_choices() {
        let cfg = ReminderSettings { day_start: "08:30".into(), ..Default::default() };
        let now = t("2026-12-14T23:55") + Duration::seconds(5);
        assert_eq!(snooze_time("10m", now, &cfg), Some(t("2026-12-15T00:06")), "rounded up");
        assert_eq!(snooze_time("1h", t("2026-12-14T09:00"), &cfg), Some(t("2026-12-14T10:00")));
        assert_eq!(snooze_time("3h", t("2026-12-14T09:00"), &cfg), Some(t("2026-12-14T12:00")));
        assert_eq!(snooze_time("tomorrow", now, &cfg), Some(t("2026-12-15T08:30")));
        assert_eq!(snooze_time("forever", now, &cfg), None);
    }

    #[test]
    fn habits_remind_on_due_days_until_done() {
        let s = Store::open_in_memory().unwrap();
        let cfg = ReminderSettings::default();
        let today = crate::time::today();
        let h = s
            .create_habit(crate::HabitInput {
                name: "Stretch".into(),
                remind_at: Some("20:00".into()),
                ..Default::default()
            })
            .unwrap();
        s.create_habit(crate::HabitInput { name: "Quiet".into(), ..Default::default() }).unwrap();
        let start = today.and_time(NaiveTime::MIN);
        let got = s.reminders_between(&cfg, start, start + Duration::days(2)).unwrap();
        assert_eq!(got.len(), 2, "today and tomorrow");
        assert_eq!((got[0].kind.as_str(), got[0].title.as_str()), ("habit", "Stretch"));
        assert!(got[0].at.ends_with("T20:00"));
        s.log_habit(&h.id, &format(start, true), Some(1.0)).unwrap();
        assert_eq!(s.reminders_between(&cfg, start, start + Duration::days(2)).unwrap().len(), 1, "done today");
    }

    #[test]
    fn focus_sessions_say_when_they_end_unless_stopped() {
        let s = Store::open_in_memory().unwrap();
        let cfg = ReminderSettings::default();
        let utc = chrono::Utc::now() - Duration::minutes(10);
        let t = s.create_task(crate::TaskInput { title: "Essay".into(), ..Default::default() }).unwrap();
        let start = crate::TimerStart {
            task_id: Some(t.id),
            kind: crate::TimeKind::Focus,
            planned: Some(25),
            ..Default::default()
        };
        let f = s.start_timer_at(start, utc).unwrap();
        let now = chrono::Local::now().naive_local();
        let got = s.reminders_between(&cfg, now, now + Duration::minutes(30)).unwrap();
        let r = got.iter().find(|r| r.kind == "focus").expect("a notice when the session ends");
        assert_eq!((r.key.as_str(), r.title.as_str()), (format!("focus:{}", f.id).as_str(), "Focus session done"));
        assert_eq!(r.body, "25 minutes on Essay. Time for a break.");
        let end = (utc + Duration::minutes(25)).with_timezone(&chrono::Local).naive_local();
        assert_eq!(r.at, format(end, false));
        s.stop_timer().unwrap();
        let got = s.reminders_between(&cfg, now, now + Duration::minutes(30)).unwrap();
        assert!(got.iter().all(|r| r.kind != "focus"), "stopped early: no notice");
    }

    #[test]
    fn settings_are_checked() {
        let ok = ReminderSettings { day_start: "7:30".into(), ..Default::default() }.clean().unwrap();
        assert_eq!(ok.day_start, "07:30");
        assert!(ReminderSettings { day_start: "25:00".into(), ..Default::default() }.clean().is_err());
        assert!(ReminderSettings { event_lead_minutes: -1, ..Default::default() }.clean().is_err());
    }

    #[test]
    fn offsets_are_checked() {
        assert_eq!(clean_offsets(None).unwrap(), None);
        assert_eq!(clean_offsets(Some(vec![60, 0, 60])).unwrap(), Some(vec![0, 60]));
        assert_eq!(clean_offsets(Some(vec![])).unwrap(), Some(vec![]));
        assert!(clean_offsets(Some(vec![MAX_REMINDER_LEAD + 1])).is_err());
        assert!(clean_offsets(Some(vec![1, 2, 3, 4, 5, 6])).is_err());
        assert_eq!(decode_offsets(Some("not json".into())), None);
        assert_eq!(decode_offsets(encode_offsets(&Some(vec![5]))), Some(vec![5]));
    }

    #[test]
    fn items_can_have_their_own_reminders() {
        let s = Store::open_in_memory().unwrap();
        let cfg = ReminderSettings::default();
        let call = s
            .create_task(TaskInput {
                title: "Call bank".into(),
                due: Some("2026-12-14T14:00".into()),
                reminders: Some(vec![60, 0]),
                ..Default::default()
            })
            .unwrap();
        s.create_task(TaskInput {
            title: "Taxes".into(),
            due: Some("2026-12-16".into()),
            reminders: Some(vec![2 * 1440]),
            ..Default::default()
        })
        .unwrap();
        // Three weeks out: still found, though far past the usual look-ahead.
        s.create_task(TaskInput {
            title: "Passport".into(),
            due: Some("2027-01-04".into()),
            reminders: Some(vec![3 * 7 * 1440]),
            ..Default::default()
        })
        .unwrap();
        s.create_event(EventInput {
            title: "Quiet".into(),
            start: "2026-12-14T10:00".into(),
            reminders: Some(vec![]),
            ..Default::default()
        })
        .unwrap();
        s.create_event(EventInput {
            title: "Dentist".into(),
            start: "2026-12-14T16:00".into(),
            reminders: Some(vec![10, 24 * 60]),
            ..Default::default()
        })
        .unwrap();

        let got = s.reminders_between(&cfg, t("2026-12-13T00:00"), t("2026-12-14T23:59")).unwrap();
        let seen: Vec<_> = got.iter().map(|r| (r.title.as_str(), r.at.as_str(), r.body.as_str())).collect();
        assert_eq!(
            seen,
            vec![
                ("Dentist", "2026-12-13T16:00", "Starts Mon, Dec 14 at 4:00 PM"),
                ("Taxes", "2026-12-14T09:00", "Due Wed, Dec 16"),
                ("Passport", "2026-12-14T09:00", "Due Mon, Jan 4"),
                ("Call bank", "2026-12-14T13:00", "Due at 2:00 PM"),
                ("Call bank", "2026-12-14T14:00", "Due at 2:00 PM"),
                ("Dentist", "2026-12-14T15:50", "Starts at 4:00 PM"),
            ]
        );
        // The reminder at the due time keeps the key it always had.
        let keys: Vec<_> = got.iter().filter(|r| r.item_id == call.id).map(|r| r.key.clone()).collect();
        assert_eq!(
            keys,
            vec![format!("task:{}:2026-12-14T14:00@60", call.id), format!("task:{}:2026-12-14T14:00", call.id)]
        );
        assert_eq!((got[3].kind.as_str(), got[3].item_when.as_str()), ("task", "2026-12-14T14:00"));
    }

    #[test]
    fn snoozed_reminders_come_back() {
        let s = Store::open_in_memory().unwrap();
        let cfg = ReminderSettings::default();
        let task = s
            .create_task(TaskInput {
                title: "Call bank".into(),
                due: Some("2026-12-14T14:00".into()),
                ..Default::default()
            })
            .unwrap();
        let now = t("2026-12-14T14:00");
        let r = s.due_reminders(&cfg, t("2026-12-14T13:59"), now).unwrap().remove(0);
        assert_eq!(s.recent_reminders(&cfg, now, 24).unwrap(), vec![r.clone()]);

        s.snooze_reminder(&r, "2026-12-14T14:10").unwrap();
        assert!(s.due_reminders(&cfg, t("2026-12-14T13:59"), now).unwrap().is_empty(), "it counts as shown");
        assert!(s.recent_reminders(&cfg, t("2026-12-14T14:05"), 24).unwrap().is_empty(), "hidden while snoozed");
        let again = s.due_reminders(&cfg, t("2026-12-14T14:09"), t("2026-12-14T14:10")).unwrap();
        assert_eq!(again.len(), 1);
        assert_eq!(
            (again[0].key.as_str(), again[0].at.as_str()),
            (format!("{}~2026-12-14T14:10", r.key).as_str(), "2026-12-14T14:10")
        );
        assert_eq!((again[0].title.as_str(), again[0].item_id.as_str()), ("Call bank", task.id.as_str()));
        assert_eq!(s.recent_reminders(&cfg, t("2026-12-14T14:20"), 24).unwrap(), again, "once, at its new time");

        // Snoozing the snoozed copy moves it.
        s.snooze_reminder(&again[0], "2026-12-14T15:00").unwrap();
        assert!(s
            .reminders_between(&cfg, t("2026-12-14T14:09"), t("2026-12-14T14:59"))
            .unwrap()
            .iter()
            .all(|x| x.key == r.key));
        assert_eq!(s.due_reminders(&cfg, t("2026-12-14T14:59"), t("2026-12-14T15:00")).unwrap().len(), 1);

        // Finished meanwhile: it stays quiet.
        s.snooze_reminder(&again[0], "2026-12-14T16:00").unwrap();
        s.complete_task(&task.id).unwrap();
        assert!(s.due_reminders(&cfg, t("2026-12-14T15:59"), t("2026-12-14T16:00")).unwrap().is_empty());
    }

    #[test]
    fn dismissed_reminders_leave_the_recent_list() {
        let s = Store::open_in_memory().unwrap();
        let cfg = ReminderSettings::default();
        for (title, due) in [("A", "2026-12-14T10:00"), ("B", "2026-12-14T11:00"), ("Old", "2026-12-13T09:00")] {
            s.create_task(TaskInput { title: title.into(), due: Some(due.into()), ..Default::default() }).unwrap();
        }
        let now = t("2026-12-14T12:00");
        let recent = s.recent_reminders(&cfg, now, 24).unwrap();
        assert_eq!(
            recent.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            vec!["B", "A"],
            "newest first, a day back"
        );
        s.mark_notified(&recent[0].key).unwrap();
        s.dismiss_reminder(&recent[0].key).unwrap();
        s.dismiss_reminder(&recent[1].key).unwrap();
        assert!(s.recent_reminders(&cfg, now, 24).unwrap().is_empty());
        assert!(s.due_reminders(&cfg, t("2026-12-14T09:00"), now).unwrap().is_empty(), "put away counts as shown");
    }
}
