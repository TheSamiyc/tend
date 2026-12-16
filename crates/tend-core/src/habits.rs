//! Habits: something to do on a schedule, checked off or counted each day.
//!
//! - A habit is a yes/no check, a count (glasses of water) or a duration in
//!   minutes, with a goal for the day (`target`).
//! - Which days it is due comes from a repeat rule. Changing the rule starts a
//!   new schedule from that day on; past days keep the schedule they had, so a
//!   change never breaks or invents a streak after the fact.
//! - A streak counts scheduled days in a row that met the goal. Days off the
//!   schedule don't count either way, and today doesn't break a streak until
//!   it is over.
//! - Each day's value is one row whose id is `<habit>:<date>`, so two devices
//!   that log the same day edit the same row and sync settles it like any field.

use std::collections::HashMap;

use chrono::{Duration, NaiveDate, NaiveTime};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::time::{now_stamp, today};
use crate::{recurrence, Error, Result, Store};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HabitKind {
    /// Done or not.
    #[default]
    Check,
    /// A number of times or things, e.g. glasses of water.
    Count,
    /// Minutes.
    Duration,
}

impl HabitKind {
    fn as_str(self) -> &'static str {
        match self {
            HabitKind::Check => "check",
            HabitKind::Count => "count",
            HabitKind::Duration => "duration",
        }
    }

    fn parse(s: &str) -> HabitKind {
        match s {
            "count" => HabitKind::Count,
            "duration" => HabitKind::Duration,
            _ => HabitKind::Check,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Habit {
    pub id: String,
    pub name: String,
    pub kind: HabitKind,
    /// The day's goal: 1 for a check, else the count or minutes.
    pub target: f64,
    /// What a count counts ("glasses"); empty for checks and durations.
    pub unit: String,
    pub color: Option<String>,
    /// When to remind on a due day it isn't done yet, `HH:MM`.
    pub remind_at: Option<String>,
    pub archived: bool,
    /// The repeat rule in use from today on.
    pub rrule: String,
    pub created_at: String,
    /// The goal it counts toward; set with `set_habit_goal`.
    #[serde(default)]
    pub goal_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HabitInput {
    pub name: String,
    pub kind: HabitKind,
    /// Defaults to 1.
    pub target: Option<f64>,
    pub unit: String,
    pub color: Option<String>,
    pub remind_at: Option<String>,
    pub archived: bool,
    /// Defaults to every day.
    pub rrule: Option<String>,
}

/// One day of a habit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HabitDay {
    pub date: String,
    /// Due that day by its schedule.
    pub scheduled: bool,
    /// What was logged; None if nothing.
    pub value: Option<f64>,
    /// The goal was met.
    pub done: bool,
}

/// A habit with how it is going, for the habits list.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HabitStatus {
    pub habit: Habit,
    pub today: HabitDay,
    /// Due days in a row with the goal met, up to today.
    pub streak: u32,
    pub best_streak: u32,
    /// The last 7 days, oldest first, today last.
    pub week: Vec<HabitDay>,
    /// Share of due days met in the last 30 days (today counts once met).
    /// None when none were due.
    pub rate_30: Option<f64>,
}

pub const DAILY: &str = "FREQ=DAILY";
/// How far back streaks look: five years.
const HISTORY_DAYS: i64 = 5 * 366;
const MAX_TARGET: f64 = 100_000.0;

fn date_str(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn parse_date(s: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(s.get(..10).unwrap_or(s), "%Y-%m-%d")
        .map_err(|_| Error::Invalid(format!("not a date: {s}")))
}

impl HabitInput {
    fn clean(mut self) -> Result<Self> {
        self.name = self.name.trim().chars().take(200).collect();
        if self.name.is_empty() {
            return Err(Error::Invalid("habit name is empty".into()));
        }
        let target = match self.kind {
            HabitKind::Check => 1.0,
            _ => self.target.unwrap_or(1.0),
        };
        if !(target > 0.0 && target <= MAX_TARGET) {
            return Err(Error::Invalid("a habit's goal must be more than 0".into()));
        }
        self.target = Some(target);
        self.unit =
            if self.kind == HabitKind::Count { self.unit.trim().chars().take(40).collect() } else { String::new() };
        self.remind_at = match self.remind_at.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => Some(
                NaiveTime::parse_from_str(t, "%H:%M")
                    .map_err(|_| Error::Invalid(format!("not a time of day: {t}")))?
                    .format("%H:%M")
                    .to_string(),
            ),
            None => None,
        };
        let rule = self.rrule.as_deref().map(str::trim).filter(|r| !r.is_empty()).unwrap_or(DAILY).to_string();
        let rule = rule.strip_prefix("RRULE:").unwrap_or(&rule).to_string();
        recurrence::validate(&rule)?;
        if rule.to_ascii_uppercase().contains("COUNT=") || rule.to_ascii_uppercase().contains("UNTIL=") {
            return Err(Error::Invalid("a habit's schedule can't end; archive the habit instead".into()));
        }
        self.rrule = Some(rule);
        Ok(self)
    }
}

/// Current and best streak, from due days in order and which were met.
/// Today (the last day, if it is `today`) only adds to a streak: not done
/// yet, it is skipped.
pub(crate) fn streaks(days: &[(NaiveDate, bool)], today: NaiveDate) -> (u32, u32) {
    let (mut best, mut run) = (0u32, 0u32);
    for (_, done) in days {
        run = if *done { run + 1 } else { 0 };
        best = best.max(run);
    }
    let mut current = 0;
    for (i, (d, done)) in days.iter().enumerate().rev() {
        if *done {
            current += 1;
        } else if *d == today && i == days.len() - 1 {
            continue;
        } else {
            break;
        }
    }
    (current, best)
}

struct Schedule {
    rrule: String,
    start: NaiveDate,
}

fn habit_from_row(r: &Row) -> rusqlite::Result<Habit> {
    Ok(Habit {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: HabitKind::parse(&r.get::<_, String>(2)?),
        target: r.get(3)?,
        unit: r.get(4)?,
        color: r.get(5)?,
        remind_at: r.get(6)?,
        archived: r.get(7)?,
        created_at: r.get(8)?,
        rrule: String::new(),
        goal_id: r.get(9)?,
    })
}

const HABIT_COLS: &str = "id, name, kind, target, unit, color, remind_at, archived, created_at, goal_id";

impl Store {
    /// Habits in order; archived ones only if asked.
    pub fn habits(&self, include_archived: bool) -> Result<Vec<Habit>> {
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT {HABIT_COLS} FROM habits WHERE deleted = 0 AND (archived = 0 OR ?1) ORDER BY position, created_at, id"
        ))?;
        let mut out: Vec<Habit> = st.query_map([include_archived], habit_from_row)?.collect::<rusqlite::Result<_>>()?;
        let day = today();
        for h in &mut out {
            h.rrule = self.schedule_on(&h.id, day)?.map(|s| s.rrule).unwrap_or_else(|| DAILY.into());
        }
        Ok(out)
    }

    pub fn habit(&self, id: &str) -> Result<Habit> {
        let mut h = self
            .conn
            .query_row(&format!("SELECT {HABIT_COLS} FROM habits WHERE id = ?1 AND deleted = 0"), [id], habit_from_row)
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("habit {id}")))?;
        h.rrule = self.schedule_on(id, today())?.map(|s| s.rrule).unwrap_or_else(|| DAILY.into());
        Ok(h)
    }

    pub fn create_habit(&self, input: HabitInput) -> Result<Habit> {
        let input = input.clean()?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_stamp();
        self.atomic(|| {
            let position: i64 =
                self.conn.query_row("SELECT COALESCE(MAX(position), 0) + 1 FROM habits", [], |r| r.get(0))?;
            self.conn.execute(
                "INSERT INTO habits (id, name, kind, target, unit, color, remind_at, archived, position, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
                params![
                    id,
                    input.name,
                    input.kind.as_str(),
                    input.target,
                    input.unit,
                    input.color,
                    input.remind_at,
                    input.archived,
                    position,
                    now
                ],
            )?;
            // The first schedule covers the past too, so a habit logged for
            // an earlier day still has a schedule there.
            self.set_schedule(&id, input.rrule.as_deref().unwrap_or(DAILY), NaiveDate::MIN, &now)?;
            self.habit(&id)
        })
    }

    /// Change a habit. A new repeat rule applies from today on.
    pub fn update_habit(&self, id: &str, input: HabitInput) -> Result<Habit> {
        let input = input.clean()?;
        let cur = self.habit(id)?;
        let now = now_stamp();
        self.atomic(|| {
            self.conn.execute(
                "UPDATE habits SET name = ?2, kind = ?3, target = ?4, unit = ?5, color = ?6, remind_at = ?7, \
                 archived = ?8, updated_at = ?9 WHERE id = ?1",
                params![
                    id,
                    input.name,
                    input.kind.as_str(),
                    input.target,
                    input.unit,
                    input.color,
                    input.remind_at,
                    input.archived,
                    now
                ],
            )?;
            let rule = input.rrule.as_deref().unwrap_or(DAILY);
            if rule != cur.rrule {
                self.set_schedule(id, rule, today(), &now)?;
            }
            self.habit(id)
        })
    }

    fn set_schedule(&self, habit_id: &str, rule: &str, from: NaiveDate, now: &str) -> Result<()> {
        let start = if from == NaiveDate::MIN { "0000-01-01".to_string() } else { date_str(from) };
        self.conn.execute(
            "INSERT INTO habit_schedules (id, habit_id, rrule, start_date, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?5) \
             ON CONFLICT(id) DO UPDATE SET rrule = ?3, deleted = 0, updated_at = ?5",
            params![format!("{habit_id}:{start}"), habit_id, rule, start, now],
        )?;
        Ok(())
    }

    /// A habit's schedules, oldest first.
    fn schedules(&self, habit_id: &str) -> Result<Vec<Schedule>> {
        let mut st = self.conn.prepare_cached(
            "SELECT rrule, start_date FROM habit_schedules WHERE habit_id = ?1 AND deleted = 0 ORDER BY start_date",
        )?;
        let rows = st.query_map([habit_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (rrule, start) = row?;
            // "0000-01-01": from the beginning.
            let start = if start.starts_with("0000") { NaiveDate::MIN } else { parse_date(&start)? };
            out.push(Schedule { rrule, start });
        }
        Ok(out)
    }

    fn schedule_on(&self, habit_id: &str, day: NaiveDate) -> Result<Option<Schedule>> {
        Ok(self.schedules(habit_id)?.into_iter().rfind(|s| s.start <= day))
    }

    /// The days in `[from, to)` a habit is due.
    fn due_days(&self, habit_id: &str, from: NaiveDate, to: NaiveDate) -> Result<Vec<NaiveDate>> {
        let schedules = self.schedules(habit_id)?;
        let mut out = Vec::new();
        for (i, s) in schedules.iter().enumerate() {
            let end = schedules.get(i + 1).map(|n| n.start).unwrap_or(NaiveDate::MAX).min(to);
            let begin = s.start.max(from);
            if begin >= end {
                continue;
            }
            // A schedule from the beginning repeats from the habit's first day
            // shown, so "every 2 days" keeps a steady rhythm within a range.
            let anchor = if s.start == NaiveDate::MIN { from } else { s.start };
            let midnight = |d: NaiveDate| d.and_time(NaiveTime::MIN);
            for d in recurrence::between(&s.rrule, midnight(anchor), midnight(begin), midnight(end))? {
                out.push(d.date());
            }
        }
        Ok(out)
    }

    /// What was logged per day in `[from, to)`.
    fn values(&self, habit_id: &str, from: NaiveDate, to: NaiveDate) -> Result<HashMap<NaiveDate, f64>> {
        let mut st = self.conn.prepare_cached(
            "SELECT date, value FROM habit_entries WHERE habit_id = ?1 AND deleted = 0 AND date >= ?2 AND date < ?3",
        )?;
        let rows = st.query_map(params![habit_id, date_str(from), date_str(to)], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (d, v) = row?;
            if let Ok(d) = parse_date(&d) {
                out.insert(d, v);
            }
        }
        Ok(out)
    }

    /// Log a day's value (`None` clears it). A check is 1 for done.
    pub fn log_habit(&self, habit_id: &str, date: &str, value: Option<f64>) -> Result<HabitDay> {
        let h = self.habit(habit_id)?;
        let day = parse_date(date)?;
        if day > today() + Duration::days(1) {
            return Err(Error::Invalid("can't log a habit for a day that hasn't come".into()));
        }
        let now = now_stamp();
        let id = format!("{habit_id}:{}", date_str(day));
        match value {
            Some(v) if v.is_finite() && (0.0..=MAX_TARGET * 10.0).contains(&v) => {
                let v = if h.kind == HabitKind::Check {
                    if v > 0.0 {
                        1.0
                    } else {
                        0.0
                    }
                } else {
                    v
                };
                self.conn.execute(
                    "INSERT INTO habit_entries (id, habit_id, date, value, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?5) \
                     ON CONFLICT(id) DO UPDATE SET value = ?4, deleted = 0, updated_at = ?5",
                    params![id, habit_id, date_str(day), v, now],
                )?;
            }
            Some(_) => return Err(Error::Invalid("not a value a habit can log".into())),
            None => {
                self.conn.execute(
                    "UPDATE habit_entries SET deleted = 1, updated_at = ?2 WHERE id = ?1 AND deleted = 0",
                    params![id, now],
                )?;
            }
        }
        Ok(self.habit_days(habit_id, date, &date_str(day + Duration::days(1)))?.remove(0))
    }

    /// Each day in `[from, to)` for one habit.
    pub fn habit_days(&self, habit_id: &str, from: &str, to: &str) -> Result<Vec<HabitDay>> {
        let h = self.habit(habit_id)?;
        let (from, to) = (parse_date(from)?, parse_date(to)?);
        if (to - from).num_days() > HISTORY_DAYS {
            return Err(Error::Invalid("ask for at most five years of a habit at once".into()));
        }
        let due: std::collections::HashSet<_> = self.due_days(habit_id, from, to)?.into_iter().collect();
        let values = self.values(habit_id, from, to)?;
        let mut out = Vec::new();
        let mut d = from;
        while d < to {
            let value = values.get(&d).copied();
            out.push(HabitDay {
                date: date_str(d),
                scheduled: due.contains(&d),
                value,
                done: value.is_some_and(|v| v >= h.target),
            });
            d += Duration::days(1);
        }
        Ok(out)
    }

    /// Every habit that isn't archived, with today, streaks and the week.
    pub fn habit_statuses(&self) -> Result<Vec<HabitStatus>> {
        self.habit_statuses_on(today())
    }

    pub(crate) fn habit_statuses_on(&self, day: NaiveDate) -> Result<Vec<HabitStatus>> {
        let mut out = Vec::new();
        for habit in self.habits(false)? {
            out.push(self.habit_status_on(habit, day)?);
        }
        Ok(out)
    }

    pub(crate) fn habit_status_on(&self, habit: Habit, day: NaiveDate) -> Result<HabitStatus> {
        let end = day + Duration::days(1);
        let start = day - Duration::days(HISTORY_DAYS);
        let values = self.values(&habit.id, start, end)?;
        let met = |d: &NaiveDate| values.get(d).is_some_and(|v| *v >= habit.target);
        // Streaks start from the first day anything was logged, so a new
        // habit's "every day since forever" doesn't count as missed.
        let first = values.keys().min().copied().unwrap_or(day).min(day);
        let due: Vec<(NaiveDate, bool)> =
            self.due_days(&habit.id, first, end)?.into_iter().map(|d| (d, met(&d))).collect();
        let (streak, best_streak) = streaks(&due, day);
        let month_from = day - Duration::days(29);
        let month: Vec<_> = due.iter().filter(|(d, _)| *d >= month_from).collect();
        // Today counts against the rate only once it's met.
        let counted: Vec<_> = month.iter().filter(|(d, done)| *d < day || *done).collect();
        let rate_30 = (!counted.is_empty())
            .then(|| counted.iter().filter(|(_, done)| *done).count() as f64 / counted.len() as f64);
        let mut week = self.habit_days(&habit.id, &date_str(day - Duration::days(6)), &date_str(end))?;
        let today = week.last().cloned().ok_or_else(|| Error::Invalid("no days".into()))?;
        // Days before the habit was logged at all still show their schedule.
        for d in &mut week {
            d.done = d.value.is_some_and(|v| v >= habit.target);
        }
        Ok(HabitStatus { habit, today, streak, best_streak, week, rate_30 })
    }

    pub fn delete_habit(&self, id: &str) -> Result<()> {
        self.set_habit_deleted(id, true)
    }

    pub fn restore_habit(&self, id: &str) -> Result<()> {
        self.set_habit_deleted(id, false)
    }

    fn set_habit_deleted(&self, id: &str, deleted: bool) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE habits SET deleted = ?2, updated_at = ?3 WHERE id = ?1 AND deleted = ?4",
            params![id, deleted, now_stamp(), !deleted],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("habit {id}")));
        }
        Ok(())
    }

    /// Habits with a reminder time that are due on `day` and not met yet.
    pub(crate) fn habits_to_remind(&self, day: NaiveDate) -> Result<Vec<(Habit, NaiveTime)>> {
        let mut out = Vec::new();
        for h in self.habits(false)? {
            let Some(at) = h.remind_at.as_deref().and_then(|t| NaiveTime::parse_from_str(t, "%H:%M").ok()) else {
                continue;
            };
            let next = day + Duration::days(1);
            if self.due_days(&h.id, day, next)?.is_empty() {
                continue;
            }
            if self.values(&h.id, day, next)?.get(&day).is_some_and(|v| *v >= h.target) {
                continue;
            }
            out.push((h, at));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        parse_date(s).unwrap()
    }

    #[test]
    fn streak_rules() {
        let t = d("2026-12-15");
        let days = |v: &[(&str, bool)]| v.iter().map(|(s, b)| (d(s), *b)).collect::<Vec<_>>();
        // Today not done yet doesn't break it.
        assert_eq!(streaks(&days(&[("2026-12-13", true), ("2026-12-14", true), ("2026-12-15", false)]), t), (2, 2));
        assert_eq!(streaks(&days(&[("2026-12-13", true), ("2026-12-14", true), ("2026-12-15", true)]), t), (3, 3));
        // A missed day before today does.
        assert_eq!(streaks(&days(&[("2026-12-12", true), ("2026-12-13", true), ("2026-12-14", false)]), t), (0, 2));
        assert_eq!(streaks(&[], t), (0, 0));
    }

    #[test]
    fn checks_counts_and_input_rules() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.create_habit(HabitInput { name: " ".into(), ..Default::default() }).is_err());
        assert!(s
            .create_habit(HabitInput {
                name: "x".into(),
                rrule: Some("FREQ=DAILY;COUNT=3".into()),
                ..Default::default()
            })
            .is_err());
        assert!(s
            .create_habit(HabitInput {
                name: "x".into(),
                kind: HabitKind::Count,
                target: Some(0.0),
                ..Default::default()
            })
            .is_err());
        let water = s
            .create_habit(HabitInput {
                name: "Water".into(),
                kind: HabitKind::Count,
                target: Some(8.0),
                unit: "glasses".into(),
                remind_at: Some("8:00".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!((water.rrule.as_str(), water.remind_at.as_deref()), (DAILY, Some("08:00")));
        let today = date_str(crate::time::today());
        let day = s.log_habit(&water.id, &today, Some(5.0)).unwrap();
        assert!(day.scheduled && !day.done);
        assert!(s.log_habit(&water.id, &today, Some(8.0)).unwrap().done);
        assert!(s.log_habit(&water.id, "2999-01-01", Some(1.0)).is_err(), "not the future");
        assert!(s.log_habit(&water.id, &today, Some(f64::NAN)).is_err());
        let cleared = s.log_habit(&water.id, &today, None).unwrap();
        assert_eq!((cleared.value, cleared.done), (None, false));
        // A check stores 1 or 0, whatever it's given.
        let walk = s.create_habit(HabitInput { name: "Walk".into(), target: Some(9.0), ..Default::default() }).unwrap();
        assert_eq!(walk.target, 1.0);
        assert_eq!(s.log_habit(&walk.id, &today, Some(3.0)).unwrap().value, Some(1.0));
    }

    #[test]
    fn streaks_follow_the_schedule_and_its_changes() {
        let s = Store::open_in_memory().unwrap();
        // Mondays, Wednesdays and Fridays.
        let gym = s
            .create_habit(HabitInput {
                name: "Gym".into(),
                rrule: Some("FREQ=WEEKLY;BYDAY=MO,WE,FR".into()),
                ..Default::default()
            })
            .unwrap();
        // Dec 2026: 7 Mon, 9 Wed, 11 Fri, 14 Mon, 16 Wed.
        for day in ["2026-12-07", "2026-12-09", "2026-12-11", "2026-12-14"] {
            s.conn
                .execute(
                    "INSERT INTO habit_entries (id, habit_id, date, value, created_at, updated_at) VALUES (?1, ?2, ?3, 1, 'x', 'x')",
                    params![format!("{}:{day}", gym.id), gym.id, day],
                )
                .unwrap();
        }
        let on = |day: &str| s.habit_statuses_on(d(day)).unwrap().remove(0);
        // Tuesday the 15th: not a gym day, and the streak holds.
        let st = on("2026-12-15");
        assert_eq!((st.streak, st.best_streak), (4, 4));
        assert!(!st.today.scheduled);
        assert_eq!(st.week.iter().filter(|w| w.scheduled).count(), 3, "Wed 9, Fri 11, Mon 14");
        assert_eq!(st.rate_30, Some(1.0));
        // Thursday the 17th: Wednesday was missed.
        let st = on("2026-12-17");
        assert_eq!((st.streak, st.best_streak), (0, 4));
        assert_eq!(st.rate_30, Some(0.8));

        // From the 16th on it's every day: the past keeps its schedule.
        s.conn.execute("DELETE FROM habit_schedules", []).unwrap();
        s.set_schedule(&gym.id, "FREQ=WEEKLY;BYDAY=MO,WE,FR", NaiveDate::MIN, "x").unwrap();
        s.set_schedule(&gym.id, DAILY, d("2026-12-16"), "x").unwrap();
        let days = s.due_days(&gym.id, d("2026-12-07"), d("2026-12-19")).unwrap();
        let shown: Vec<_> = days.iter().map(|x| date_str(*x)).collect();
        assert_eq!(
            shown,
            vec!["2026-12-07", "2026-12-09", "2026-12-11", "2026-12-14", "2026-12-16", "2026-12-17", "2026-12-18"]
        );
    }

    #[test]
    fn a_new_rule_applies_from_today() {
        let s = Store::open_in_memory().unwrap();
        let h = s.create_habit(HabitInput { name: "Read".into(), ..Default::default() }).unwrap();
        let input =
            HabitInput { name: "Read".into(), rrule: Some("FREQ=WEEKLY;BYDAY=SA".into()), ..Default::default() };
        let h2 = s.update_habit(&h.id, input.clone()).unwrap();
        assert_eq!(h2.rrule, "FREQ=WEEKLY;BYDAY=SA");
        s.update_habit(&h.id, input).unwrap();
        assert_eq!(s.schedules(&h.id).unwrap().len(), 2, "the first one, and today's");
        let yesterday = crate::time::today() - Duration::days(1);
        assert_eq!(s.schedule_on(&h.id, yesterday).unwrap().unwrap().rrule, DAILY, "the past keeps its rule");
        s.delete_habit(&h.id).unwrap();
        assert!(s.habits(true).unwrap().is_empty());
        s.restore_habit(&h.id).unwrap();
        assert_eq!(s.habits(false).unwrap().len(), 1);
    }
}
