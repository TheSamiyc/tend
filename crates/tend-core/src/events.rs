use chrono::{DateTime, Duration, LocalResult, NaiveDateTime, TimeZone};
use chrono_tz::Tz;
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
    /// Set when this is one occurrence of a repeating event (`series_id`),
    /// changed on its own: `recurrence_id` is the occurrence's original start.
    #[serde(default)]
    pub series_id: Option<String>,
    #[serde(default)]
    pub recurrence_id: Option<String>,
    /// The IANA time zone `start` and `end` are in (e.g. `America/New_York`).
    /// None: the device's own time, wherever it is.
    #[serde(default)]
    pub tz: Option<String>,
    /// Its own reminders, in minutes before it starts. None: the default.
    #[serde(default)]
    pub reminders: Option<Vec<u32>>,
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
    /// See `Event::tz`. Ignored for all-day events.
    pub tz: Option<String>,
    /// See `Event::reminders`.
    pub reminders: Option<Vec<u32>>,
}

/// One appearance of an event on the calendar. Repeating events produce one
/// per date.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Occurrence {
    pub event: Event,
    /// In the device's own time.
    pub start: String,
    pub end: String,
    /// For an occurrence of a repeating event: its start in the series' own
    /// terms, which `edit_occurrence` and `cancel_occurrence` take.
    #[serde(default)]
    pub recurrence_id: Option<String>,
}

/// A time zone by its IANA name.
pub fn parse_tz(name: &str) -> Result<Tz> {
    name.trim().parse::<Tz>().map_err(|_| Error::Invalid(format!("unknown time zone: {name}")))
}

/// `t` on the wall clock in `z`. A time skipped by a daylight-saving change
/// moves an hour on; a repeated one takes its first instance.
fn instant<Z: TimeZone>(z: &Z, t: NaiveDateTime) -> DateTime<Z> {
    match z.from_local_datetime(&t) {
        LocalResult::Single(d) | LocalResult::Ambiguous(d, _) => d,
        LocalResult::None => {
            z.from_local_datetime(&(t + Duration::hours(1))).earliest().unwrap_or_else(|| z.from_utc_datetime(&t))
        }
    }
}

/// Wall-clock time `t` in `from`, as a wall-clock time in `to`.
pub(crate) fn convert<A: TimeZone, B: TimeZone>(t: NaiveDateTime, from: &A, to: &B) -> NaiveDateTime {
    instant(from, t).with_timezone(to).naive_local()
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
        self.tz = self.tz.map(|z| z.trim().to_string()).filter(|z| !z.is_empty() && !self.all_day);
        if let Some(z) = &self.tz {
            self.tz = Some(parse_tz(z)?.name().to_string());
        }
        self.reminders = crate::reminders::clean_offsets(self.reminders)?;
        self.rrule = self.rrule.map(|r| r.trim().to_string()).filter(|r| !r.is_empty());
        if let Some(r) = &self.rrule {
            recurrence::validate(r)?;
        }
        Ok(self)
    }
}

pub(crate) const EVENT_COLS: &str =
    "id, title, notes, location, start, end, all_day, rrule, ics_uid, series_id, recurrence_id, tz, reminders";

/// What `cancel_occurrence` did, so it can be undone.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CancelledOccurrence {
    /// The occurrence's own row.
    pub id: String,
    /// The row was made for this; undoing removes it again.
    pub created: bool,
}

/// The row id of one occurrence of a series.
pub(crate) fn occurrence_id(series_id: &str, recurrence_id: &str) -> String {
    format!("{series_id}:{recurrence_id}")
}

pub(crate) fn event_from_row(r: &Row) -> rusqlite::Result<Event> {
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
        series_id: r.get(9)?,
        recurrence_id: r.get(10)?,
        tz: r.get(11)?,
        reminders: crate::reminders::decode_offsets(r.get(12)?),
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

    /// The zone its times are in, if not the device's.
    fn zone(&self) -> Option<Tz> {
        if self.all_day {
            return None;
        }
        self.tz.as_deref().and_then(|z| parse_tz(z).ok())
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
            "INSERT INTO events (id, title, notes, location, start, end, all_day, rrule, ics_uid, tz, created_at, updated_at, \
             reminders) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11, ?12)",
            params![
                id,
                input.title,
                input.notes,
                input.location,
                input.start,
                input.end,
                input.all_day,
                input.rrule,
                ics_uid,
                input.tz,
                now,
                crate::reminders::encode_offsets(&input.reminders)
            ],
        )?;
        self.event(&id)
    }

    pub fn update_event(&self, id: &str, input: EventInput) -> Result<Event> {
        let input = input.clean()?;
        if input.rrule.is_some() && self.event(id).is_ok_and(|e| e.series_id.is_some()) {
            return Err(Error::Invalid("one occurrence of a repeating event can't repeat itself".into()));
        }
        let n = self.conn.execute(
            "UPDATE events SET title = ?2, notes = ?3, location = ?4, start = ?5, end = ?6, \
             all_day = ?7, rrule = ?8, tz = ?10, reminders = ?11, deleted = 0, updated_at = ?9 WHERE id = ?1",
            params![
                id,
                input.title,
                input.notes,
                input.location,
                input.start,
                input.end,
                input.all_day,
                input.rrule,
                now_stamp(),
                input.tz,
                crate::reminders::encode_offsets(&input.reminders)
            ],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("event {id}")));
        }
        self.event(id)
    }

    /// Delete an event (the whole series if it repeats). It is only marked
    /// deleted, so `restore_event` can bring it back. A changed occurrence of
    /// a series is cancelled instead, so the original doesn't come back.
    pub fn delete_event(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE events SET deleted = CASE WHEN series_id IS NULL THEN 1 ELSE deleted END, \
             cancelled = CASE WHEN series_id IS NULL THEN cancelled ELSE 1 END, updated_at = ?2 \
             WHERE id = ?1 AND deleted = 0 AND cancelled = 0",
            params![id, now_stamp()],
        )?;
        Ok(())
    }

    /// Undo `delete_event`.
    pub fn restore_event(&self, id: &str) -> Result<Event> {
        let n = self.conn.execute(
            "UPDATE events SET deleted = 0, cancelled = 0, updated_at = ?2 \
             WHERE id = ?1 AND (deleted = 1 OR cancelled = 1)",
            params![id, now_stamp()],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("deleted event {id}")));
        }
        self.event(id)
    }

    /// The series and the start of one of its occurrences, checked.
    fn series_occurrence(&self, series_id: &str, start: &str) -> Result<(Event, String)> {
        let series = self.event(series_id)?;
        let Some(rule) = series.rrule.clone() else {
            return Err(Error::Invalid(format!("event {series_id} doesn't repeat")));
        };
        if series.series_id.is_some() {
            return Err(Error::Invalid("that is already one occurrence".into()));
        }
        let at = parse(start)?;
        let first = parse(&series.start)?;
        let minute = Duration::minutes(1);
        if !recurrence::between(&rule, first, at - minute, at + minute)?.contains(&at) {
            return Err(Error::Invalid(format!("{start} is not an occurrence of this event")));
        }
        let rid = format(at, series.all_day);
        Ok((series, rid))
    }

    /// Change one occurrence of a repeating event (the one that starts at
    /// `start`), leaving the rest of the series as it is. Changing it again
    /// changes the same occurrence.
    pub fn edit_occurrence(&self, series_id: &str, start: &str, input: EventInput) -> Result<Event> {
        let (_, rid) = self.series_occurrence(series_id, start)?;
        let mut input = input.clean()?;
        input.rrule = None;
        let id = occurrence_id(series_id, &rid);
        let now = now_stamp();
        self.conn.execute(
            "INSERT INTO events (id, title, notes, location, start, end, all_day, rrule, series_id, recurrence_id, \
             tz, reminders, cancelled, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9, ?11, ?12, 0, ?10, ?10) \
             ON CONFLICT(id) DO UPDATE SET title = ?2, notes = ?3, location = ?4, start = ?5, end = ?6, \
             all_day = ?7, tz = ?11, reminders = ?12, cancelled = 0, deleted = 0, updated_at = ?10",
            params![
                id,
                input.title,
                input.notes,
                input.location,
                input.start,
                input.end,
                input.all_day,
                series_id,
                rid,
                now,
                input.tz,
                crate::reminders::encode_offsets(&input.reminders)
            ],
        )?;
        self.event(&id)
    }

    /// Cancel one occurrence of a repeating event, leaving the rest.
    pub fn cancel_occurrence(&self, series_id: &str, start: &str) -> Result<CancelledOccurrence> {
        let (series, rid) = self.series_occurrence(series_id, start)?;
        let id = occurrence_id(series_id, &rid);
        let now = now_stamp();
        let existing: Option<bool> =
            self.conn.query_row("SELECT deleted = 0 FROM events WHERE id = ?1", [&id], |r| r.get(0)).optional()?;
        if existing == Some(true) {
            self.conn.execute("UPDATE events SET cancelled = 1, updated_at = ?2 WHERE id = ?1", params![id, now])?;
            return Ok(CancelledOccurrence { id, created: false });
        }
        let len = series.duration()?;
        let at = parse(&rid)?;
        let end = series.end.as_ref().map(|_| format(at + len, series.all_day));
        self.conn.execute(
            "INSERT INTO events (id, title, notes, location, start, end, all_day, rrule, series_id, recurrence_id, \
             tz, cancelled, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?5, ?10, 1, ?9, ?9) \
             ON CONFLICT(id) DO UPDATE SET title = ?2, notes = ?3, location = ?4, start = ?5, end = ?6, \
             all_day = ?7, tz = ?10, cancelled = 1, deleted = 0, updated_at = ?9",
            params![
                id,
                series.title,
                series.notes,
                series.location,
                rid,
                end,
                series.all_day,
                series_id,
                now,
                series.tz
            ],
        )?;
        Ok(CancelledOccurrence { id, created: true })
    }

    /// Undo `cancel_occurrence`.
    pub fn undo_cancel_occurrence(&self, c: &CancelledOccurrence) -> Result<()> {
        let sql = if c.created {
            // Gone again, so the occurrence follows the series as before.
            "UPDATE events SET deleted = 1, cancelled = 0, updated_at = ?2 WHERE id = ?1 AND series_id IS NOT NULL"
        } else {
            "UPDATE events SET cancelled = 0, updated_at = ?2 WHERE id = ?1 AND series_id IS NOT NULL"
        };
        if self.conn.execute(sql, params![c.id, now_stamp()])? == 0 {
            return Err(Error::NotFound(format!("occurrence {}", c.id)));
        }
        Ok(())
    }

    /// Events (series and single ones, not cancelled occurrences) matching
    /// `where_sql`, newest start first.
    pub(crate) fn query_events(
        &self,
        where_sql: &str,
        args: &[&dyn rusqlite::ToSql],
        limit: usize,
    ) -> Result<Vec<Event>> {
        let sql = format!(
            "SELECT {EVENT_COLS} FROM events WHERE deleted = 0 AND cancelled = 0 AND ({where_sql}) \
             ORDER BY start DESC LIMIT {limit}"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(args, event_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn event_id_by_uid(&self, uid: &str) -> Result<Option<String>> {
        // tend's own export names events `<id>@tend`.
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM events WHERE ics_uid = ?1 OR (ics_uid IS NULL AND id || '@tend' = ?1)",
                [uid],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Every occurrence that overlaps `[from, to)` (the device's own time),
    /// sorted by start.
    pub fn events_between(&self, from: &str, to: &str) -> Result<Vec<Occurrence>> {
        self.events_between_in(from, to, &chrono::Local)
    }

    /// `events_between` for a device whose own time zone is `here`.
    pub fn events_between_in<Z: TimeZone>(&self, from: &str, to: &str, here: &Z) -> Result<Vec<Occurrence>> {
        let from_dt = parse(from)?;
        let to_dt = parse(to)?;
        // A rough first cut in SQL, exact checks below. Times are compared as
        // strings: dates sort before same-day times. Single events that ended
        // well before `from` are skipped (an event with no end lasts at most a
        // day, and a time zone moves it by at most a day, hence the margins);
        // repeating ones are always expanded.
        let margin = format(from_dt - Duration::days(3), true);
        let until = format(to_dt + Duration::days(1), false);
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT {EVENT_COLS} FROM events WHERE deleted = 0 AND cancelled = 0 AND start < ?1 \
             AND (rrule IS NOT NULL OR COALESCE(end, start) >= ?2) \
             AND (series_id IS NULL OR series_id IN (SELECT id FROM events WHERE deleted = 0))"
        ))?;
        let events: Vec<Event> =
            st.query_map(params![until, margin], event_from_row)?.collect::<rusqlite::Result<_>>()?;
        // Occurrences changed or cancelled on their own: the series skips them.
        let mut own = self.conn.prepare_cached(
            "SELECT series_id, recurrence_id FROM events WHERE deleted = 0 AND series_id IS NOT NULL",
        )?;
        let skip: std::collections::HashSet<(String, String)> =
            own.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;

        let mut out = Vec::new();
        for ev in events {
            let len = ev.duration()?;
            let start = parse(&ev.start)?;
            let zone = ev.zone();
            // Event-zone wall clock to the device's, and back.
            let to_here = |t: NaiveDateTime| match &zone {
                Some(z) => convert(t, z, here),
                None => t,
            };
            let mut keep = |s: NaiveDateTime, rid: Option<String>| {
                let (a, b) = (to_here(s), to_here(s + len));
                if a < to_dt && (b > from_dt || (len.is_zero() && a >= from_dt)) {
                    out.push(Occurrence {
                        event: ev.clone(),
                        start: format(a, ev.all_day),
                        end: format(b, ev.all_day),
                        recurrence_id: rid,
                    });
                }
            };
            match &ev.rrule {
                Some(rule) => {
                    // The window in the event's own time, a day wider for the
                    // zone, and early enough for long events begun before `from`.
                    let (lo, hi) = match &zone {
                        Some(z) => {
                            (convert(from_dt, here, z) - Duration::days(1), convert(to_dt, here, z) + Duration::days(1))
                        }
                        None => (from_dt, to_dt),
                    };
                    for s in recurrence::between(rule, start, lo - len, hi)? {
                        let rid = format(s, ev.all_day);
                        if skip.contains(&(ev.id.clone(), rid.clone())) {
                            continue;
                        }
                        keep(s, Some(rid));
                    }
                }
                None => keep(start, None),
            }
        }
        out.sort_by(|a, b| a.start.cmp(&b.start).then(a.event.title.cmp(&b.event.title)));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::Tz;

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

    fn standup(s: &Store) -> Event {
        s.create_event(EventInput {
            rrule: Some("FREQ=WEEKLY;BYDAY=MO".into()),
            ..ev("Standup", "2026-12-07T09:00", Some("2026-12-07T09:15"))
        })
        .unwrap()
    }

    fn december(s: &Store) -> Vec<(String, String)> {
        s.events_between("2026-12-01", "2027-01-01").unwrap().into_iter().map(|o| (o.start, o.event.title)).collect()
    }

    #[test]
    fn one_occurrence_can_change_on_its_own() {
        let s = Store::open_in_memory().unwrap();
        let e = standup(&s);
        let moved = s
            .edit_occurrence(
                &e.id,
                "2026-12-14T09:00",
                ev("Standup (moved)", "2026-12-15T10:00", Some("2026-12-15T10:30")),
            )
            .unwrap();
        assert_eq!(moved.series_id.as_deref(), Some(e.id.as_str()));
        assert_eq!(moved.recurrence_id.as_deref(), Some("2026-12-14T09:00"));
        let got = december(&s);
        assert_eq!(
            got,
            vec![
                ("2026-12-07T09:00".into(), "Standup".into()),
                ("2026-12-15T10:00".into(), "Standup (moved)".into()),
                ("2026-12-21T09:00".into(), "Standup".into()),
                ("2026-12-28T09:00".into(), "Standup".into()),
            ]
        );
        // Changing it again changes the same occurrence.
        let again = s.edit_occurrence(&e.id, "2026-12-14T09:00", ev("Standup", "2026-12-14T11:00", None)).unwrap();
        assert_eq!(again.id, moved.id);
        assert_eq!(december(&s).len(), 4);
        // It can't be made to repeat, and only real occurrences can be changed.
        let repeat = EventInput { rrule: Some("FREQ=DAILY".into()), ..ev("x", "2026-12-14T11:00", None) };
        assert!(s.update_event(&again.id, repeat).is_err());
        assert!(s.edit_occurrence(&e.id, "2026-12-15T09:00", ev("x", "2026-12-15T09:00", None)).is_err());
        assert!(s.edit_occurrence(&again.id, "2026-12-14T11:00", ev("x", "2026-12-14T11:00", None)).is_err());
    }

    #[test]
    fn one_occurrence_can_be_cancelled_and_brought_back() {
        let s = Store::open_in_memory().unwrap();
        let e = standup(&s);
        let c = s.cancel_occurrence(&e.id, "2026-12-21T09:00").unwrap();
        assert!(c.created);
        let starts: Vec<_> = december(&s).into_iter().map(|(st, _)| st).collect();
        assert_eq!(starts, vec!["2026-12-07T09:00", "2026-12-14T09:00", "2026-12-28T09:00"]);
        s.undo_cancel_occurrence(&c).unwrap();
        assert_eq!(december(&s).len(), 4);
        // Undone, the occurrence follows the series again.
        s.update_event(&e.id, EventInput { rrule: e.rrule.clone(), ..ev("Daily sync", "2026-12-07T09:00", None) })
            .unwrap();
        assert!(december(&s).iter().all(|(_, t)| t == "Daily sync"));

        // A changed occurrence, deleted: cancelled, not back to the original.
        let moved = s.edit_occurrence(&e.id, "2026-12-14T09:00", ev("Moved", "2026-12-15T09:00", None)).unwrap();
        s.delete_event(&moved.id).unwrap();
        assert!(!december(&s).iter().any(|(st, _)| st.starts_with("2026-12-14") || st.starts_with("2026-12-15")));
        s.restore_event(&moved.id).unwrap();
        assert!(december(&s).iter().any(|(_, t)| t == "Moved"));
        // Cancelling a changed occurrence keeps its changes for undo.
        let c = s.cancel_occurrence(&e.id, "2026-12-14T09:00").unwrap();
        assert!(!c.created);
        s.undo_cancel_occurrence(&c).unwrap();
        assert!(december(&s).iter().any(|(_, t)| t == "Moved"));
    }

    #[test]
    fn deleting_a_series_hides_its_changed_occurrences() {
        let s = Store::open_in_memory().unwrap();
        let e = standup(&s);
        s.edit_occurrence(&e.id, "2026-12-14T09:00", ev("Moved", "2026-12-15T09:00", None)).unwrap();
        s.delete_event(&e.id).unwrap();
        assert!(december(&s).is_empty());
        s.restore_event(&e.id).unwrap();
        assert_eq!(december(&s).len(), 4);
    }

    #[test]
    fn events_in_a_time_zone_follow_it() {
        let s = Store::open_in_memory().unwrap();
        let ny = |title: &str, start: &str| EventInput {
            tz: Some("America/New_York".into()),
            rrule: Some("FREQ=WEEKLY".into()),
            ..ev(title, start, None)
        };
        s.create_event(ny("Call", "2026-10-26T09:00")).unwrap();
        let bogota: Tz = "America/Bogota".parse().unwrap();
        let starts = |from: &str, to: &str| -> Vec<String> {
            s.events_between_in(from, to, &bogota).unwrap().into_iter().map(|o| o.start).collect()
        };
        // New York leaves daylight time on Nov 1; Bogota has none. 9:00 in
        // New York is 8:00 in Bogota before, and 9:00 after.
        assert_eq!(starts("2026-10-26", "2026-11-02"), vec!["2026-10-26T08:00"]);
        assert_eq!(starts("2026-11-02", "2026-11-03"), vec!["2026-11-02T09:00"]);
        // The window is the device's own day: 23:30 on Dec 31 in New York is
        // 13:30 on New Year's Day in Tokyo.
        s.create_event(EventInput { tz: Some("America/New_York".into()), ..ev("Late", "2026-12-31T23:30", None) })
            .unwrap();
        let tokyo: Tz = "Asia/Tokyo".parse().unwrap();
        let day = |d: &str, e: &str| {
            s.events_between_in(d, e, &tokyo)
                .unwrap()
                .into_iter()
                .filter(|o| o.event.title == "Late")
                .map(|o| o.start)
                .collect::<Vec<_>>()
        };
        assert!(day("2026-12-31", "2027-01-01").is_empty());
        assert_eq!(day("2027-01-01", "2027-01-02"), vec!["2027-01-01T13:30"]);
        // A bad zone is refused; all-day events have none.
        assert!(s
            .create_event(EventInput { tz: Some("Mars/Base".into()), ..ev("x", "2026-12-01T09:00", None) })
            .is_err());
        let day = s
            .create_event(EventInput {
                all_day: true,
                tz: Some("Asia/Tokyo".into()),
                ..ev("Holiday", "2026-12-25", None)
            })
            .unwrap();
        assert_eq!(day.tz, None);
    }

    #[test]
    fn changing_one_occurrence_of_a_zoned_series_uses_its_own_times() {
        let s = Store::open_in_memory().unwrap();
        let e = s
            .create_event(EventInput {
                tz: Some("Asia/Tokyo".into()),
                rrule: Some("FREQ=DAILY".into()),
                ..ev("Sync", "2026-12-01T09:00", None)
            })
            .unwrap();
        let bogota: Tz = "America/Bogota".parse().unwrap();
        // 09:00 Tokyo is 19:00 the day before in Bogota.
        let o = s.events_between_in("2026-12-02", "2026-12-03", &bogota).unwrap();
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].start, "2026-12-02T19:00");
        let rid = o[0].recurrence_id.clone().unwrap();
        assert_eq!(rid, "2026-12-03T09:00");
        s.cancel_occurrence(&e.id, &rid).unwrap();
        assert!(s.events_between_in("2026-12-02", "2026-12-03", &bogota).unwrap().is_empty());
    }
}
