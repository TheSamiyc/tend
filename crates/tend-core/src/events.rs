use chrono::{Duration, NaiveDateTime};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::time::{format, now_stamp, parse};
use crate::{recurrence, Error, Result, Store};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub notes: String,
    pub location: String,
    /// `YYYY-MM-DD` when `all_day`, else `YYYY-MM-DDTHH:MM`.
    pub start: String,
    /// Exclusive end. For all-day events, the day after the last day.
    pub end: Option<String>,
    pub all_day: bool,
    pub rrule: Option<String>,
    /// Set for events imported from an .ics file, so re-importing updates them.
    pub ics_uid: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EventInput {
    pub title: String,
    pub notes: String,
    pub location: String,
    pub start: String,
    pub end: Option<String>,
    pub all_day: bool,
    pub rrule: Option<String>,
}

/// One appearance of an event on the calendar. Repeating events produce one
/// per date.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Occurrence {
    pub event: Event,
    pub start: String,
    pub end: String,
}

impl EventInput {
    pub(crate) fn clean(mut self) -> Result<Self> {
        self.title = self.title.trim().to_string();
        if self.title.is_empty() {
            return Err(Error::Invalid("event title is empty".into()));
        }
        let start = parse(&self.start)?;
        self.start = format(start, self.all_day);
        self.end = self.end.map(|e| e.trim().to_string()).filter(|e| !e.is_empty());
        if let Some(e) = &self.end {
            let end = parse(e)?;
            if end < start {
                return Err(Error::Invalid("event ends before it starts".into()));
            }
            self.end = Some(format(end, self.all_day));
        }
        self.rrule = self.rrule.map(|r| r.trim().to_string()).filter(|r| !r.is_empty());
        if let Some(r) = &self.rrule {
            recurrence::validate(r)?;
        }
        Ok(self)
    }
}

const EVENT_COLS: &str = "id, title, notes, location, start, end, all_day, rrule, ics_uid";

fn event_from_row(r: &Row) -> rusqlite::Result<Event> {
    Ok(Event {
        id: r.get(0)?,
        title: r.get(1)?,
        notes: r.get(2)?,
        location: r.get(3)?,
        start: r.get(4)?,
        end: r.get(5)?,
        all_day: r.get(6)?,
        rrule: r.get(7)?,
        ics_uid: r.get(8)?,
    })
}

impl Event {
    /// How long one occurrence lasts. Missing ends mean one day for all-day
    /// events and one hour otherwise.
    fn duration(&self) -> Result<Duration> {
        let start = parse(&self.start)?;
        Ok(match &self.end {
            Some(e) => parse(e)? - start,
            None if self.all_day => Duration::days(1),
            None => Duration::hours(1),
        })
    }

    fn occurrence(&self, start: NaiveDateTime, len: Duration) -> Occurrence {
        Occurrence { event: self.clone(), start: format(start, self.all_day), end: format(start + len, self.all_day) }
    }
}

impl Store {
    pub fn event(&self, id: &str) -> Result<Event> {
        self.conn
            .query_row(&format!("SELECT {EVENT_COLS} FROM events WHERE id = ?1 AND deleted = 0"), [id], event_from_row)
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("event {id}")))
    }

    pub fn create_event(&self, input: EventInput) -> Result<Event> {
        self.insert_event(input.clean()?, None)
    }

    pub(crate) fn insert_event(&self, input: EventInput, ics_uid: Option<&str>) -> Result<Event> {
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_stamp();
        self.conn.execute(
            "INSERT INTO events (id, title, notes, location, start, end, all_day, rrule, ics_uid, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
            params![id, input.title, input.notes, input.location, input.start, input.end, input.all_day, input.rrule, ics_uid, now],
        )?;
        self.event(&id)
    }

    pub fn update_event(&self, id: &str, input: EventInput) -> Result<Event> {
        let input = input.clean()?;
        let n = self.conn.execute(
            "UPDATE events SET title = ?2, notes = ?3, location = ?4, start = ?5, end = ?6, \
             all_day = ?7, rrule = ?8, deleted = 0, updated_at = ?9 WHERE id = ?1",
            params![
                id,
                input.title,
                input.notes,
                input.location,
                input.start,
                input.end,
                input.all_day,
                input.rrule,
                now_stamp()
            ],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("event {id}")));
        }
        self.event(id)
    }

    /// Delete an event (the whole series if it repeats). It is only marked
    /// deleted, so `restore_event` can bring it back.
    pub fn delete_event(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE events SET deleted = 1, updated_at = ?2 WHERE id = ?1 AND deleted = 0",
            params![id, now_stamp()],
        )?;
        Ok(())
    }

    /// Undo `delete_event`.
    pub fn restore_event(&self, id: &str) -> Result<Event> {
        let n = self.conn.execute(
            "UPDATE events SET deleted = 0, updated_at = ?2 WHERE id = ?1 AND deleted = 1",
            params![id, now_stamp()],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("deleted event {id}")));
        }
        self.event(id)
    }

    pub(crate) fn event_id_by_uid(&self, uid: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT id FROM events WHERE ics_uid = ?1", [uid], |r| r.get(0)).optional()?)
    }

    /// Every occurrence that overlaps `[from, to)`, sorted by start.
    pub fn events_between(&self, from: &str, to: &str) -> Result<Vec<Occurrence>> {
        let from_dt = parse(from)?;
        let to_dt = parse(to)?;
        // A rough first cut in SQL, exact checks below. Times are compared as
        // strings: dates sort before same-day times. Single events that ended
        // well before `from` are skipped (an event with no end lasts at most a
        // day, hence the two-day margin); repeating ones are always expanded.
        let margin = format(from_dt - Duration::days(2), true);
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT {EVENT_COLS} FROM events WHERE deleted = 0 AND start < ?1 \
             AND (rrule IS NOT NULL OR COALESCE(end, start) >= ?2)"
        ))?;
        let events: Vec<Event> =
            st.query_map(params![format(to_dt, false), margin], event_from_row)?.collect::<rusqlite::Result<_>>()?;

        let mut out = Vec::new();
        for ev in events {
            let len = ev.duration()?;
            let start = parse(&ev.start)?;
            match &ev.rrule {
                Some(rule) => {
                    // Start the search early enough to catch long events that began before `from`.
                    for s in recurrence::between(rule, start, from_dt - len, to_dt)? {
                        if s + len > from_dt || (len.is_zero() && s >= from_dt) {
                            out.push(ev.occurrence(s, len));
                        }
                    }
                }
                None => {
                    if start < to_dt && (start + len > from_dt || (len.is_zero() && start >= from_dt)) {
                        out.push(ev.occurrence(start, len));
                    }
                }
            }
        }
        out.sort_by(|a, b| a.start.cmp(&b.start).then(a.event.title.cmp(&b.event.title)));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(title: &str, start: &str, end: Option<&str>) -> EventInput {
        EventInput { title: title.into(), start: start.into(), end: end.map(Into::into), ..Default::default() }
    }

    #[test]
    fn single_events_in_range() {
        let s = Store::open_in_memory().unwrap();
        s.create_event(ev("Dentist", "2026-12-15T10:00", Some("2026-12-15T11:00"))).unwrap();
        s.create_event(EventInput { all_day: true, ..ev("Trip", "2026-12-14", Some("2026-12-17")) }).unwrap();
        s.create_event(ev("Next year", "2027-01-05T09:00", None)).unwrap();
        let got = s.events_between("2026-12-15", "2026-12-16").unwrap();
        let titles: Vec<_> = got.iter().map(|o| o.event.title.as_str()).collect();
        assert_eq!(titles, vec!["Trip", "Dentist"]);
        assert!(s.create_event(ev("Backwards", "2026-12-15T10:00", Some("2026-12-15T09:00"))).is_err());
    }

    #[test]
    fn long_and_old_events() {
        let s = Store::open_in_memory().unwrap();
        s.create_event(EventInput { all_day: true, ..ev("Year", "2026-01-01", Some("2027-01-01")) }).unwrap();
        s.create_event(ev("Long ago", "2020-03-01T10:00", None)).unwrap();
        s.create_event(ev("Overnight", "2026-12-14T22:00", Some("2026-12-15T02:00"))).unwrap();
        s.create_event(ev("Open end", "2026-12-14T23:30", None)).unwrap();
        let titles: Vec<_> =
            s.events_between("2026-12-15", "2026-12-16").unwrap().into_iter().map(|o| o.event.title).collect();
        assert_eq!(titles, vec!["Year", "Overnight", "Open end"]);
    }

    #[test]
    fn deleted_event_can_be_restored() {
        let s = Store::open_in_memory().unwrap();
        let e = s.create_event(ev("Dentist", "2026-12-15T10:00", None)).unwrap();
        s.delete_event(&e.id).unwrap();
        assert!(s.event(&e.id).is_err());
        s.restore_event(&e.id).unwrap();
        assert!(s.event(&e.id).is_ok());
        assert!(s.restore_event(&e.id).is_err());
    }

    #[test]
    fn repeating_events_expand() {
        let s = Store::open_in_memory().unwrap();
        let e = s
            .create_event(EventInput {
                rrule: Some("FREQ=WEEKLY;BYDAY=MO".into()),
                ..ev("Standup", "2026-12-07T09:00", Some("2026-12-07T09:15"))
            })
            .unwrap();
        let got = s.events_between("2026-12-01", "2027-01-01").unwrap();
        let starts: Vec<_> = got.iter().map(|o| o.start.as_str()).collect();
        assert_eq!(starts, vec!["2026-12-07T09:00", "2026-12-14T09:00", "2026-12-21T09:00", "2026-12-28T09:00"]);
        assert_eq!(got[1].end, "2026-12-14T09:15");
        s.delete_event(&e.id).unwrap();
        assert!(s.events_between("2026-12-01", "2027-01-01").unwrap().is_empty());
    }
}
