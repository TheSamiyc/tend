//! Analytics: what got done over a range of days, counted from history.
//!
//! Everything here is a plain count or sum over data the profile already
//! keeps (completions, time entries, habit entries). There is no score: the
//! dashboard shows what happened and leaves the judging to the person.
//!
//! Days are local days. Time that runs past midnight is split between the
//! days it falls on; breaks are left out of tracked time.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Local, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::time::today;
use crate::timer::TimeKind;
use crate::{Error, Result, Store};

/// The longest range asked for at once.
pub const MAX_STATS_DAYS: i64 = 400;

/// One day of the range.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DayStats {
    pub date: String,
    /// Task completions (a repeating task once per occurrence).
    pub tasks_done: u32,
    /// Seconds tracked with a timer or typed in.
    pub tracked: i64,
    /// Seconds in focus sessions.
    pub focus: i64,
    /// Habits due that count so far (today only once it's done).
    pub habits_due: u32,
    pub habits_done: u32,
}

/// Time on one task (or on nothing in particular, `task_id` None).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TaskTime {
    pub task_id: Option<String>,
    pub title: String,
    pub seconds: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TagCount {
    pub tag: String,
    pub done: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HabitCount {
    pub habit_id: String,
    pub name: String,
    pub color: Option<String>,
    pub due: u32,
    pub done: u32,
}

/// What happened from `from` up to, not including, `to`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Stats {
    pub from: String,
    pub to: String,
    pub days: Vec<DayStats>,
    pub tasks_done: u32,
    pub tracked: i64,
    pub focus: i64,
    /// Focus sessions that ran their full length.
    pub focus_sessions: u32,
    /// Where tracked and focus time went, most first, at most ten.
    pub top_tasks: Vec<TaskTime>,
    /// Completions by the task's tags, most first.
    pub tags: Vec<TagCount>,
    pub habits: Vec<HabitCount>,
}

fn parse_day(s: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").map_err(|_| Error::Invalid(format!("not a date: {s}")))
}

/// Local midnight at the start of `d`, as an instant.
fn midnight(d: NaiveDate) -> DateTime<Utc> {
    let t = d.and_hms_opt(0, 0, 0).unwrap_or_default();
    // A day that starts in a daylight-saving gap starts when the gap ends.
    use chrono::TimeZone;
    Local
        .from_local_datetime(&t)
        .earliest()
        .or_else(|| Local.from_local_datetime(&(t + Duration::hours(1))).earliest())
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or_else(|| t.and_utc())
}

impl Store {
    /// Counts for each local day in `[from, to)` (dates, `YYYY-MM-DD`).
    pub fn stats(&self, from: &str, to: &str) -> Result<Stats> {
        self.stats_at(parse_day(from)?, parse_day(to)?, today(), Utc::now())
    }

    pub(crate) fn stats_at(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        today: NaiveDate,
        now: DateTime<Utc>,
    ) -> Result<Stats> {
        let n = (to - from).num_days();
        if n <= 0 {
            return Err(Error::Invalid("the range must end after it starts".into()));
        }
        if n > MAX_STATS_DAYS {
            return Err(Error::Invalid(format!("ask for at most {MAX_STATS_DAYS} days at a time")));
        }
        let mut days: Vec<DayStats> = (0..n)
            .map(|i| DayStats { date: (from + Duration::days(i)).format("%Y-%m-%d").to_string(), ..Default::default() })
            .collect();
        let index = |d: NaiveDate| -> Option<usize> {
            let i = (d - from).num_days();
            (0..n).contains(&i).then_some(i as usize)
        };

        // Completions: `at` is local wall-clock time, so its date is the day.
        let (from_s, to_s) = (from.format("%Y-%m-%d").to_string(), to.format("%Y-%m-%d").to_string());
        let mut tags: HashMap<String, u32> = HashMap::new();
        {
            let mut st = self.conn.prepare_cached(
                "SELECT substr(c.at, 1, 10), \
                 (SELECT group_concat(tag, char(31)) FROM task_tags tt WHERE tt.task_id = c.task_id) \
                 FROM completions c WHERE c.deleted = 0 AND c.at >= ?1 AND c.at < ?2",
            )?;
            let rows =
                st.query_map([&from_s, &to_s], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
            for row in rows {
                let (day, tag_list) = row?;
                if let Some(i) = parse_day(&day).ok().and_then(index) {
                    days[i].tasks_done += 1;
                }
                for tag in tag_list.iter().flat_map(|t| t.split('\u{1f}')) {
                    *tags.entry(tag.to_string()).or_default() += 1;
                }
            }
        }

        // Time, split at local midnights.
        let (start, end) = (midnight(from), midnight(to));
        let mut by_task: HashMap<Option<String>, TaskTime> = HashMap::new();
        let mut focus_sessions = 0;
        for e in self.entries_between_at(start, end, now)? {
            if e.kind == TimeKind::Break {
                continue;
            }
            let Ok(s) = DateTime::parse_from_rfc3339(&e.start).map(|t| t.with_timezone(&Utc)) else { continue };
            let f = s + Duration::seconds(e.seconds);
            if e.kind == TimeKind::Focus && e.end.is_some() && e.planned.is_some_and(|p| e.seconds >= i64::from(p) * 60)
            {
                focus_sessions += u32::from(s >= start && s < end);
            }
            let (mut a, b) = (s.max(start), f.min(end));
            let mut counted = 0;
            while a < b {
                let day = a.with_timezone(&Local).date_naive();
                let next = midnight(day + Duration::days(1)).min(b).max(a + Duration::seconds(1));
                let secs = (next - a).num_seconds();
                if let Some(i) = index(day) {
                    if e.kind == TimeKind::Focus {
                        days[i].focus += secs;
                    } else {
                        days[i].tracked += secs;
                    }
                    counted += secs;
                }
                a = next;
            }
            if counted > 0 {
                let t = by_task.entry(e.task_id.clone()).or_insert_with(|| TaskTime {
                    task_id: e.task_id.clone(),
                    title: e.task_title.clone().unwrap_or_default(),
                    seconds: 0,
                });
                t.seconds += counted;
            }
        }

        // Habits: due days from when the habit was made (or first logged),
        // and today only once it's done; future days don't count yet.
        let mut habits = Vec::new();
        let last = to.min(today + Duration::days(1));
        if from < last {
            for h in self.habits(true)? {
                let made = DateTime::parse_from_rfc3339(&h.created_at)
                    .map(|t| t.with_timezone(&Local).date_naive())
                    .unwrap_or(from);
                let mut count = HabitCount {
                    habit_id: h.id.clone(),
                    name: h.name.clone(),
                    color: h.color.clone(),
                    due: 0,
                    done: 0,
                };
                let hdays = self.habit_days(&h.id, &from_s, &last.format("%Y-%m-%d").to_string())?;
                for d in hdays {
                    let Ok(date) = parse_day(&d.date) else { continue };
                    let started = date >= made || d.value.is_some();
                    if !d.scheduled || !started || (date == today && !d.done) {
                        continue;
                    }
                    count.due += 1;
                    count.done += u32::from(d.done);
                    if let Some(i) = index(date) {
                        days[i].habits_due += 1;
                        days[i].habits_done += u32::from(d.done);
                    }
                }
                if count.due > 0 {
                    habits.push(count);
                }
            }
        }

        let mut top_tasks: Vec<TaskTime> = by_task.into_values().collect();
        top_tasks.sort_by(|a, b| b.seconds.cmp(&a.seconds).then_with(|| a.title.cmp(&b.title)));
        top_tasks.truncate(10);
        let mut tags: Vec<TagCount> = tags.into_iter().map(|(tag, done)| TagCount { tag, done }).collect();
        tags.sort_by(|a, b| b.done.cmp(&a.done).then_with(|| a.tag.cmp(&b.tag)));
        habits.sort_by_key(|a| a.name.to_lowercase());
        Ok(Stats {
            from: from_s,
            to: to_s,
            tasks_done: days.iter().map(|d| d.tasks_done).sum(),
            tracked: days.iter().map(|d| d.tracked).sum(),
            focus: days.iter().map(|d| d.focus).sum(),
            focus_sessions,
            days,
            top_tasks,
            tags,
            habits,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::habits::{HabitInput, HabitKind};
    use crate::timer::{TimeEntryInput, TimerStart};
    use crate::TaskInput;

    fn d(s: &str) -> NaiveDate {
        parse_day(s).unwrap()
    }

    #[test]
    fn counts_completions_by_day_and_tag() {
        let s = Store::open_in_memory().unwrap();
        let a = s
            .create_task(TaskInput { title: "Run".into(), tags: vec!["health".into()], ..Default::default() })
            .unwrap();
        let b = s.create_task(TaskInput { title: "Read".into(), ..Default::default() }).unwrap();
        s.complete_task(&a.id).unwrap();
        s.complete_task(&b.id).unwrap();
        s.conn.execute("UPDATE completions SET at = '2026-12-10T09:00' WHERE task_id = ?1", [&a.id]).unwrap();
        s.conn.execute("UPDATE completions SET at = '2026-12-12T23:59' WHERE task_id = ?1", [&b.id]).unwrap();
        let st = s.stats_at(d("2026-12-10"), d("2026-12-13"), d("2026-12-20"), Utc::now()).unwrap();
        let per_day: Vec<u32> = st.days.iter().map(|x| x.tasks_done).collect();
        assert_eq!(per_day, vec![1, 0, 1]);
        assert_eq!(st.tasks_done, 2);
        assert_eq!(st.tags, vec![TagCount { tag: "health".into(), done: 1 }]);
        // Outside the range: not counted.
        let st = s.stats_at(d("2026-12-11"), d("2026-12-12"), d("2026-12-20"), Utc::now()).unwrap();
        assert_eq!(st.tasks_done, 0);
    }

    #[test]
    fn time_is_split_at_midnight_and_breaks_are_left_out() {
        let s = Store::open_in_memory().unwrap();
        let t = s.create_task(TaskInput { title: "Write".into(), ..Default::default() }).unwrap();
        s.add_time_entry(TimeEntryInput {
            task_id: Some(t.id.clone()),
            note: String::new(),
            start: "2026-12-10T23:00".into(),
            end: "2026-12-11T01:30".into(),
        })
        .unwrap();
        // A full focus session and its break, from a local time.
        let start = midnight(d("2026-12-11")) + Duration::hours(9);
        s.start_timer_at(TimerStart { kind: TimeKind::Focus, planned: Some(25), ..Default::default() }, start).unwrap();
        s.start_timer_at(
            TimerStart { kind: TimeKind::Break, planned: Some(5), ..Default::default() },
            start + Duration::minutes(25),
        )
        .unwrap();
        let now = start + Duration::hours(1);
        let st = s.stats_at(d("2026-12-10"), d("2026-12-12"), d("2026-12-20"), now).unwrap();
        assert_eq!((st.days[0].tracked, st.days[1].tracked), (3600, 5400));
        assert_eq!((st.days[0].focus, st.days[1].focus), (0, 25 * 60));
        assert_eq!((st.tracked, st.focus, st.focus_sessions), (9000, 1500, 1));
        assert_eq!(st.top_tasks[0], TaskTime { task_id: Some(t.id), title: "Write".into(), seconds: 9000 });
        assert_eq!(st.top_tasks[1].task_id, None);
        // Only the part inside the range counts.
        let st = s.stats_at(d("2026-12-11"), d("2026-12-12"), d("2026-12-20"), now).unwrap();
        assert_eq!(st.tracked, 5400);
    }

    #[test]
    fn habits_count_from_when_they_start_and_today_once_done() {
        let s = Store::open_in_memory().unwrap();
        let h = s
            .create_habit(HabitInput { name: "Stretch".into(), kind: HabitKind::Check, ..Default::default() })
            .unwrap();
        let today = today();
        let day = |n: i64| (today - Duration::days(n)).format("%Y-%m-%d").to_string();
        // Logged the day before it was made: that day counts; earlier ones don't.
        s.log_habit(&h.id, &day(1), Some(1.0)).unwrap();
        let st = s.stats_at(today - Duration::days(6), today + Duration::days(7), today, Utc::now()).unwrap();
        assert_eq!((st.habits[0].due, st.habits[0].done), (1, 1));
        assert!(st.days.iter().skip(7).all(|x| x.habits_due == 0), "future days don't count");
        s.log_habit(&h.id, &day(0), Some(1.0)).unwrap();
        let st = s.stats_at(today - Duration::days(6), today + Duration::days(1), today, Utc::now()).unwrap();
        assert_eq!((st.habits[0].due, st.habits[0].done), (2, 2));
        assert_eq!(st.days[6].habits_done, 1);
    }

    #[test]
    fn ranges_are_checked() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.stats("2026-12-10", "2026-12-10").is_err());
        assert!(s.stats("2025-01-01", "2026-12-10").is_err());
        assert!(s.stats("nope", "2026-12-10").is_err());
        assert_eq!(s.stats("2026-12-01", "2026-12-08").unwrap().days.len(), 7);
    }
}
