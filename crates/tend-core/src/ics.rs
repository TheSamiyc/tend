//! .ics (iCalendar) import and export: VEVENTs with their title, notes,
//! location, times, time zone and repeat rule, including cancelled (EXDATE)
//! and changed (RECURRENCE-ID) occurrences. Re-importing a file updates events
//! with the same UID instead of duplicating them. Alarms are ignored.

use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use serde::Serialize;

use crate::events::{convert, event_from_row, parse_tz, EVENT_COLS};
use crate::time::{format, parse};
use crate::{Event, EventInput, Result, Store};

#[derive(Debug, Default, Serialize, PartialEq)]
pub struct ImportSummary {
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
}

/// Join folded lines (RFC 5545 §3.1).
fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        lines.push(line.to_string());
    }
    lines
}

fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A DTSTART, DTEND, EXDATE or RECURRENCE-ID value.
#[derive(Clone, Copy, Debug, PartialEq)]
enum When {
    Date(NaiveDate),
    /// No zone given: the device's own time.
    Floating(NaiveDateTime),
    Utc(NaiveDateTime),
    Zoned(NaiveDateTime, Tz),
}

impl When {
    fn is_date(&self) -> bool {
        matches!(self, When::Date(_))
    }

    /// The zone the event keeps (A4): only a named zone tend knows.
    fn zone(&self) -> Option<Tz> {
        match self {
            When::Zoned(_, z) => Some(*z),
            _ => None,
        }
    }

    /// Wall-clock time in `zone` (None: the device's own time).
    fn wall(&self, zone: Option<Tz>) -> NaiveDateTime {
        let instant = match *self {
            When::Date(d) => return d.and_hms_opt(0, 0, 0).unwrap(),
            // No zone: the same wall-clock time wherever it is read.
            When::Floating(t) => return t,
            When::Utc(t) => Utc.from_utc_datetime(&t),
            When::Zoned(t, z) => match z.from_local_datetime(&t).earliest() {
                Some(d) => d.with_timezone(&Utc),
                None => return t,
            },
        };
        match zone {
            Some(z) => instant.with_timezone(&z).naive_local(),
            None => instant.with_timezone(&Local).naive_local(),
        }
    }
}

/// Outlook writes Windows zone names. The common ones, as IANA names.
fn windows_zone(name: &str) -> Option<&'static str> {
    Some(match name {
        "Eastern Standard Time" => "America/New_York",
        "Central Standard Time" => "America/Chicago",
        "Mountain Standard Time" => "America/Denver",
        "US Mountain Standard Time" => "America/Phoenix",
        "Pacific Standard Time" => "America/Los_Angeles",
        "Alaskan Standard Time" => "America/Anchorage",
        "Hawaiian Standard Time" => "Pacific/Honolulu",
        "Atlantic Standard Time" => "America/Halifax",
        "SA Pacific Standard Time" => "America/Bogota",
        "Central Standard Time (Mexico)" => "America/Mexico_City",
        "Venezuela Standard Time" => "America/Caracas",
        "SA Western Standard Time" => "America/La_Paz",
        "Pacific SA Standard Time" => "America/Santiago",
        "Argentina Standard Time" => "America/Buenos_Aires",
        "E. South America Standard Time" => "America/Sao_Paulo",
        "GMT Standard Time" => "Europe/London",
        "Greenwich Standard Time" => "Atlantic/Reykjavik",
        "W. Europe Standard Time" => "Europe/Berlin",
        "Romance Standard Time" => "Europe/Paris",
        "Central Europe Standard Time" => "Europe/Budapest",
        "Central European Standard Time" => "Europe/Warsaw",
        "E. Europe Standard Time" => "Europe/Chisinau",
        "FLE Standard Time" => "Europe/Kiev",
        "GTB Standard Time" => "Europe/Bucharest",
        "Russian Standard Time" => "Europe/Moscow",
        "Turkey Standard Time" => "Europe/Istanbul",
        "Israel Standard Time" => "Asia/Jerusalem",
        "South Africa Standard Time" => "Africa/Johannesburg",
        "Arabian Standard Time" => "Asia/Dubai",
        "India Standard Time" => "Asia/Kolkata",
        "China Standard Time" => "Asia/Shanghai",
        "Singapore Standard Time" => "Asia/Singapore",
        "Tokyo Standard Time" => "Asia/Tokyo",
        "Korea Standard Time" => "Asia/Seoul",
        "AUS Eastern Standard Time" => "Australia/Sydney",
        "New Zealand Standard Time" => "Pacific/Auckland",
        "UTC" | "Coordinated Universal Time" => "UTC",
        _ => return None,
    })
}

fn param<'a>(params: &'a str, key: &str) -> Option<&'a str> {
    params.split(';').find_map(|p| {
        let (k, v) = p.split_once('=')?;
        k.eq_ignore_ascii_case(key).then(|| v.trim_matches('"'))
    })
}

fn parse_time(params: &str, value: &str) -> Option<When> {
    let value = value.trim();
    let date_only = param(params, "VALUE").is_some_and(|v| v.eq_ignore_ascii_case("DATE")) || value.len() == 8;
    if date_only {
        return NaiveDate::parse_from_str(value, "%Y%m%d").ok().map(When::Date);
    }
    if let Some(utc) = value.strip_suffix('Z') {
        return NaiveDateTime::parse_from_str(utc, "%Y%m%dT%H%M%S").ok().map(When::Utc);
    }
    let t = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S").ok()?;
    let zone = param(params, "TZID").and_then(|name| {
        // Some writers prefix a path, e.g. /citadel.org/.../Europe/Paris.
        let name = name.trim_start_matches('/');
        crate::events::parse_tz(name)
            .ok()
            .or_else(|| windows_zone(name).and_then(|n| crate::events::parse_tz(n).ok()))
            .or_else(|| {
                name.rsplit_once('/').and_then(|_| {
                    let parts: Vec<&str> = name.split('/').collect();
                    (parts.len() > 2)
                        .then(|| parts[parts.len() - 2..].join("/"))
                        .and_then(|n| crate::events::parse_tz(&n).ok())
                })
            })
    });
    Some(match zone {
        Some(z) => When::Zoned(t, z),
        // An unknown zone: the device's own time, as tend did before.
        None => When::Floating(t),
    })
}

#[derive(Default)]
struct Raw {
    uid: Option<String>,
    summary: Option<String>,
    description: String,
    location: String,
    start: Option<When>,
    end: Option<When>,
    rrule: Option<String>,
    exdates: Vec<When>,
    recurrence_id: Option<When>,
    cancelled: bool,
    /// Its alarms that tend can keep: minutes before the start.
    alarms: Vec<i64>,
}

/// An alarm's TRIGGER as minutes before the start, if it is relative to the
/// start (`-PT15M`, `-P1D`, `PT0S`). Alarms at a fixed time or relative to
/// the end are left out.
fn parse_trigger(params: &str, value: &str) -> Option<i64> {
    let params = params.to_ascii_uppercase();
    if params.contains("RELATED=END") || params.contains("VALUE=DATE-TIME") {
        return None;
    }
    let v = value.trim().to_ascii_uppercase();
    let (sign, rest) = match v.strip_prefix('-') {
        Some(r) => (1, r),
        None => (-1, v.strip_prefix('+').unwrap_or(&v)),
    };
    let rest = rest.strip_prefix('P')?;
    let (mut secs, mut num, mut time) = (0i64, String::new(), false);
    for c in rest.chars() {
        match c {
            '0'..='9' => num.push(c),
            'T' if num.is_empty() => time = true,
            _ => {
                let n: i64 = num.parse().ok()?;
                num.clear();
                secs += n * match (c, time) {
                    ('W', false) => 7 * 86_400,
                    ('D', false) => 86_400,
                    ('H', true) => 3600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return None,
                };
            }
        }
    }
    if !num.is_empty() {
        return None;
    }
    Some(sign * secs / 60)
}

fn parse_events(text: &str) -> Vec<Raw> {
    let mut out = Vec::new();
    let mut cur: Option<Raw> = None;
    // Components inside the event (VALARM...): their properties aren't the
    // event's. An alarm's trigger is kept as one of its reminders.
    let mut nested = 0usize;
    let mut in_alarm = false;
    for line in unfold(text) {
        let Some((head, value)) = line.split_once(':') else { continue };
        let (name, params) = head.split_once(';').unwrap_or((head, ""));
        let name = name.to_ascii_uppercase();
        if cur.is_some() {
            if name == "BEGIN" {
                nested += 1;
                in_alarm = nested == 1 && value.trim().eq_ignore_ascii_case("VALARM");
                continue;
            }
            if name == "END" && nested > 0 {
                nested -= 1;
                in_alarm = false;
                continue;
            }
            if nested > 0 {
                if in_alarm && name == "TRIGGER" {
                    if let (Some(m), Some(r)) = (parse_trigger(params, value), cur.as_mut()) {
                        r.alarms.push(m);
                    }
                }
                continue;
            }
        }
        match (name.as_str(), cur.as_mut()) {
            ("BEGIN", None) if value.eq_ignore_ascii_case("VEVENT") => {
                cur = Some(Raw::default());
                nested = 0;
            }
            ("END", Some(_)) if value.eq_ignore_ascii_case("VEVENT") => out.extend(cur.take()),
            ("UID", Some(r)) => r.uid = Some(value.trim().to_string()),
            ("SUMMARY", Some(r)) => r.summary = Some(unescape(value)),
            ("DESCRIPTION", Some(r)) => r.description = unescape(value),
            ("LOCATION", Some(r)) => r.location = unescape(value),
            ("DTSTART", Some(r)) => r.start = parse_time(params, value),
            ("DTEND", Some(r)) => r.end = parse_time(params, value),
            ("RRULE", Some(r)) => r.rrule = Some(value.trim().to_string()),
            ("EXDATE", Some(r)) => r.exdates.extend(value.split(',').filter_map(|v| parse_time(params, v))),
            ("RECURRENCE-ID", Some(r)) => r.recurrence_id = parse_time(params, value),
            ("STATUS", Some(r)) => r.cancelled = value.trim().eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }
    out
}

impl Raw {
    fn input(&self) -> Option<EventInput> {
        let start = self.start?;
        let all_day = start.is_date();
        let zone = start.zone();
        Some(EventInput {
            title: self.summary.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "(no title)".into()),
            notes: self.description.clone(),
            location: self.location.clone(),
            start: format(start.wall(zone), all_day),
            end: self.end.map(|e| format(e.wall(zone), all_day)),
            all_day,
            rrule: self.rrule.as_deref().map(|r| match zone {
                // tend keeps UNTIL on the event's own wall clock.
                Some(z) => map_until(r, |t, utc, date| match (utc, date) {
                    (true, false) => until_value(convert(t, &Utc, &z), false, false),
                    _ => until_value(t, date, utc),
                }),
                None => r.to_string(),
            }),
            tz: zone.map(|z| z.name().to_string()),
            reminders: self.reminders(all_day),
        })
    }

    /// Its alarms as tend reminders. An all-day event's alarms count from
    /// midnight, tend's from the start of the day, so they become whole days
    /// before it. None when it has none, so a re-import keeps what was set here.
    fn reminders(&self, all_day: bool) -> Option<Vec<u32>> {
        if self.alarms.is_empty() {
            return None;
        }
        let mut v: Vec<u32> = self
            .alarms
            .iter()
            .map(|&m| {
                let m = m.clamp(0, crate::reminders::MAX_REMINDER_LEAD.into());
                let m = if all_day { (m + 1439) / 1440 * 1440 } else { m };
                m.min(crate::reminders::MAX_REMINDER_LEAD.into()) as u32
            })
            .collect();
        v.sort_unstable();
        v.dedup();
        v.truncate(crate::reminders::MAX_ITEM_REMINDERS);
        Some(v)
    }
}

impl Store {
    pub fn import_ics(&self, text: &str) -> Result<ImportSummary> {
        let mut summary = ImportSummary::default();
        let tx = self.conn.unchecked_transaction()?;
        let (masters, changed): (Vec<Raw>, Vec<Raw>) =
            parse_events(text).into_iter().partition(|r| r.recurrence_id.is_none());
        for raw in &masters {
            let Some(mut input) = raw.input().filter(|_| !raw.cancelled) else {
                summary.skipped += 1;
                continue;
            };
            let existing = match &raw.uid {
                Some(uid) => self.event_id_by_uid(uid)?,
                None => None,
            };
            let res = match existing {
                Some(id) => {
                    if input.reminders.is_none() {
                        input.reminders = self.event(&id)?.reminders;
                    }
                    self.update_event(&id, input).map(|e| (e, true))
                }
                None => match input.clean() {
                    Ok(input) => self.insert_event(input, raw.uid.as_deref()).map(|e| (e, false)),
                    Err(e) => Err(e),
                },
            };
            match res {
                Ok((event, updated)) => {
                    if updated {
                        summary.updated += 1;
                    } else {
                        summary.added += 1;
                    }
                    // Cancelled occurrences.
                    let zone = event.tz.as_deref().and_then(|z| crate::events::parse_tz(z).ok());
                    for ex in &raw.exdates {
                        let at = format(ex.wall(zone), event.all_day);
                        let _ = self.cancel_occurrence(&event.id, &at);
                    }
                }
                Err(_) => summary.skipped += 1,
            }
        }
        // Single occurrences changed or cancelled in the calendar it came from.
        for raw in &changed {
            let series = match &raw.uid {
                Some(uid) => self.event_id_by_uid(uid)?,
                None => None,
            };
            let (Some(series), Some(rid)) = (series, raw.recurrence_id) else {
                summary.skipped += 1;
                continue;
            };
            let Ok(event) = self.event(&series) else {
                summary.skipped += 1;
                continue;
            };
            let zone = event.tz.as_deref().and_then(|z| crate::events::parse_tz(z).ok());
            let at = format(rid.wall(zone), event.all_day);
            let res = if raw.cancelled {
                self.cancel_occurrence(&series, &at).map(|_| ())
            } else {
                match raw.input() {
                    Some(mut input) => {
                        input.rrule = None;
                        if input.reminders.is_none() {
                            input.reminders = event.reminders.clone();
                        }
                        self.edit_occurrence(&series, &at, input).map(|_| ())
                    }
                    None => Err(crate::Error::Invalid("no start".into())),
                }
            };
            match res {
                Ok(()) => summary.updated += 1,
                Err(_) => summary.skipped += 1,
            }
        }
        tx.commit()?;
        Ok(summary)
    }
}

/// Rewrite the UNTIL part of a repeat rule. `f` gets its time (a date is its
/// start of day), whether it was UTC (`Z`) and whether it was a date.
fn map_until(rule: &str, f: impl Fn(NaiveDateTime, bool, bool) -> String) -> String {
    let rule = rule.trim();
    let rule = rule.strip_prefix("RRULE:").unwrap_or(rule);
    rule.split(';')
        .filter(|p| !p.is_empty())
        .map(|part| match part.split_once('=') {
            Some((k, v)) if k.eq_ignore_ascii_case("UNTIL") => {
                let utc = v.ends_with('Z') || v.ends_with('z');
                let bare = v.trim_end_matches(['Z', 'z']);
                let parsed = if bare.len() == 8 {
                    NaiveDate::parse_from_str(bare, "%Y%m%d").ok().map(|d| (d.and_hms_opt(0, 0, 0).unwrap(), true))
                } else {
                    NaiveDateTime::parse_from_str(bare, "%Y%m%dT%H%M%S").ok().map(|t| (t, false))
                };
                match parsed {
                    Some((t, date)) => format!("UNTIL={}", f(t, utc, date)),
                    None => part.to_string(),
                }
            }
            _ => part.to_string(),
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn until_value(t: NaiveDateTime, date: bool, utc: bool) -> String {
    if date {
        t.format("%Y%m%d").to_string()
    } else if utc {
        t.format("%Y%m%dT%H%M%SZ").to_string()
    } else {
        t.format("%Y%m%dT%H%M%S").to_string()
    }
}

/// A text value, escaped (RFC 5545 §3.3.11).
fn escape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// Add `line`, folded at 75 bytes without splitting a character (§3.1).
fn push_line(out: &mut String, line: &str) {
    let mut width = 0;
    for c in line.chars() {
        let n = c.len_utf8();
        if width + n > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += n;
    }
    out.push_str("\r\n");
}

/// A DTSTART, DTEND, RECURRENCE-ID or EXDATE line.
fn time_line(name: &str, value: &str, all_day: bool, tz: Option<&str>) -> Result<String> {
    let t = parse(value)?;
    Ok(if all_day {
        format!("{name};VALUE=DATE:{}", t.format("%Y%m%d"))
    } else if let Some(z) = tz {
        format!("{name};TZID={z}:{}", t.format("%Y%m%dT%H%M%S"))
    } else {
        format!("{name}:{}", t.format("%Y%m%dT%H%M%S"))
    })
}

/// The zone an event's times are in, if it names one tend knows.
fn event_zone(e: &Event) -> Option<Tz> {
    if e.all_day {
        return None;
    }
    e.tz.as_deref().and_then(|z| parse_tz(z).ok())
}

fn uid(e: &Event) -> String {
    e.ics_uid.clone().unwrap_or_else(|| format!("{}@tend", e.id))
}

/// One VEVENT. `series` is set for a changed occurrence of that series.
fn push_event(out: &mut String, e: &Event, series: Option<&Event>, exdates: &[&Event], stamp: &str) -> Result<()> {
    let zone = event_zone(e);
    let tz = zone.map(|z| z.name());
    push_line(out, "BEGIN:VEVENT");
    push_line(out, &format!("UID:{}", uid(series.unwrap_or(e))));
    push_line(out, &format!("DTSTAMP:{stamp}"));
    if let (Some(s), Some(rid)) = (series, &e.recurrence_id) {
        push_line(out, &time_line("RECURRENCE-ID", rid, s.all_day, event_zone(s).map(|z| z.name()))?);
    }
    push_line(out, &format!("SUMMARY:{}", escape(&e.title)));
    if !e.notes.is_empty() {
        push_line(out, &format!("DESCRIPTION:{}", escape(&e.notes)));
    }
    if !e.location.is_empty() {
        push_line(out, &format!("LOCATION:{}", escape(&e.location)));
    }
    push_line(out, &time_line("DTSTART", &e.start, e.all_day, tz)?);
    if let Some(end) = &e.end {
        push_line(out, &time_line("DTEND", end, e.all_day, tz)?);
    }
    if let Some(rule) = e.rrule.as_deref().filter(|r| !r.trim().is_empty()) {
        // UNTIL must match DTSTART: a date, a floating time, or UTC with a zone.
        let rule = map_until(rule, |t, utc, date| {
            if e.all_day {
                until_value(t, true, false)
            } else {
                let t = if date { t + chrono::Duration::seconds(86_399) } else { t };
                match zone {
                    Some(z) if !utc => until_value(convert(t, &z, &Utc), false, true),
                    Some(_) => until_value(t, false, true),
                    // tend reads a floating start's UNTIL as wall-clock either way.
                    None => until_value(t, false, false),
                }
            }
        });
        push_line(out, &format!("RRULE:{rule}"));
        for ex in exdates {
            if let Some(rid) = &ex.recurrence_id {
                push_line(out, &time_line("EXDATE", rid, e.all_day, tz)?);
            }
        }
    }
    for m in e.reminders.iter().flatten() {
        // For an all-day event the file's alarm counts from midnight, and
        // tend's from the start of the day: whole days land on the same day.
        push_line(out, "BEGIN:VALARM");
        push_line(out, "ACTION:DISPLAY");
        push_line(out, &format!("DESCRIPTION:{}", escape(&e.title)));
        push_line(out, &format!("TRIGGER:-PT{m}M"));
        push_line(out, "END:VALARM");
    }
    push_line(out, "END:VEVENT");
    Ok(())
}

impl Store {
    /// Every event as an .ics calendar, for other calendar apps. Times with a
    /// time zone carry its IANA name (`TZID=America/New_York`), which Google,
    /// Apple and Outlook calendars read; no VTIMEZONE rules are written.
    pub fn export_ics(&self) -> Result<String> {
        let mut st = self
            .conn
            .prepare(&format!("SELECT {EVENT_COLS}, cancelled FROM events WHERE deleted = 0 ORDER BY start, id"))?;
        let rows: Vec<(Event, bool)> =
            st.query_map([], |r| Ok((event_from_row(r)?, r.get::<_, bool>(13)?)))?.collect::<rusqlite::Result<_>>()?;
        let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let mut out = String::new();
        push_line(&mut out, "BEGIN:VCALENDAR");
        push_line(&mut out, "VERSION:2.0");
        push_line(&mut out, "PRODID:-//tend//tend//EN");
        push_line(&mut out, "CALSCALE:GREGORIAN");
        let masters: Vec<&Event> = rows.iter().filter(|(e, _)| e.series_id.is_none()).map(|(e, _)| e).collect();
        for m in &masters {
            let overrides: Vec<&(Event, bool)> =
                rows.iter().filter(|(e, _)| e.series_id.as_deref() == Some(m.id.as_str())).collect();
            let cancelled: Vec<&Event> = overrides.iter().filter(|(_, c)| *c).map(|(e, _)| e).collect();
            push_event(&mut out, m, None, &cancelled, &stamp)?;
            if m.rrule.is_some() {
                for (e, _) in overrides.iter().filter(|(_, c)| !*c) {
                    push_event(&mut out, e, Some(m), &[], &stamp)?;
                }
            }
        }
        push_line(&mut out, "END:VCALENDAR");
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a@x\r\nSUMMARY:Team\r\n  sync\r\nDESCRIPTION:Line one\\nLine two\\, ok\r\nDTSTART:20261214T090000\r\nDTEND:20261214T093000\r\nRRULE:FREQ=WEEKLY;UNTIL=20261231T235959Z\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:b@x\r\nSUMMARY:Holiday\r\nDTSTART;VALUE=DATE:20261225\r\nDTEND;VALUE=DATE:20261226\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nSUMMARY:Broken\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn imports_and_reimports() {
        let s = Store::open_in_memory().unwrap();
        let r = s.import_ics(SAMPLE).unwrap();
        assert_eq!(r, ImportSummary { added: 2, updated: 0, skipped: 1 });
        let occ = s.events_between("2026-12-01", "2027-01-01").unwrap();
        let team: Vec<_> = occ.iter().filter(|o| o.event.title == "Team sync").collect();
        assert_eq!(team.len(), 3);
        assert_eq!(team[0].event.notes, "Line one\nLine two, ok");
        let holiday = occ.iter().find(|o| o.event.title == "Holiday").unwrap();
        assert!(holiday.event.all_day);
        assert_eq!(holiday.start, "2026-12-25");
        let r = s.import_ics(SAMPLE).unwrap();
        assert_eq!(r, ImportSummary { added: 0, updated: 2, skipped: 1 });
    }

    #[test]
    fn zones_exceptions_and_alarms() {
        let ics = "BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\nUID:w@x\r\nSUMMARY:Weekly\r\nDESCRIPTION:Agenda\r\n\
DTSTART;TZID=America/New_York:20261207T090000\r\nDTEND;TZID=America/New_York:20261207T093000\r\n\
RRULE:FREQ=WEEKLY\r\nEXDATE;TZID=America/New_York:20261214T090000\r\n\
BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Reminder\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:w@x\r\nRECURRENCE-ID;TZID=America/New_York:20261221T090000\r\nSUMMARY:Weekly (late)\r\n\
DTSTART;TZID=America/New_York:20261221T110000\r\nDTEND;TZID=America/New_York:20261221T113000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:o@x\r\nSUMMARY:Outlook\r\nDTSTART;TZID=\"Eastern Standard Time\":20261210T150000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:c@x\r\nSUMMARY:Called off\r\nSTATUS:CANCELLED\r\nDTSTART:20261210T150000\r\nEND:VEVENT\r\n\
END:VCALENDAR\r\n";
        let s = Store::open_in_memory().unwrap();
        let r = s.import_ics(ics).unwrap();
        assert_eq!(r, ImportSummary { added: 2, updated: 1, skipped: 1 });
        // Read on a device in Madrid (six hours ahead of New York in December).
        let madrid: Tz = "Europe/Madrid".parse().unwrap();
        let occ = s.events_between_in("2026-12-01", "2027-01-01", &madrid).unwrap();
        let got: Vec<_> = occ.iter().map(|o| (o.start.as_str(), o.event.title.as_str())).collect();
        assert_eq!(
            got,
            vec![
                ("2026-12-07T15:00", "Weekly"),
                ("2026-12-10T21:00", "Outlook"),
                ("2026-12-21T17:00", "Weekly (late)"),
                ("2026-12-28T15:00", "Weekly"),
            ]
        );
        assert_eq!(occ[0].event.tz.as_deref(), Some("America/New_York"));
        assert_eq!(occ[0].event.notes, "Agenda", "the alarm's text must not replace the notes");
        assert_eq!(occ[0].event.reminders, Some(vec![15]), "the alarm becomes a reminder");
        assert_eq!(occ[1].event.tz.as_deref(), Some("America/New_York"));
        // Importing again changes nothing.
        let r = s.import_ics(ics).unwrap();
        assert_eq!(r, ImportSummary { added: 0, updated: 3, skipped: 1 });
        assert_eq!(s.events_between_in("2026-12-01", "2027-01-01", &madrid).unwrap().len(), 4);
    }

    #[test]
    fn alarm_triggers() {
        assert_eq!(parse_trigger("", "-PT15M"), Some(15));
        assert_eq!(parse_trigger("RELATED=START", "-P1DT2H"), Some(26 * 60));
        assert_eq!(parse_trigger("", "-P1W"), Some(7 * 24 * 60));
        assert_eq!(parse_trigger("", "PT0S"), Some(0));
        assert_eq!(parse_trigger("", "PT5M"), Some(-5));
        assert_eq!(parse_trigger("RELATED=END", "-PT15M"), None);
        assert_eq!(parse_trigger("VALUE=DATE-TIME", "20261215T090000Z"), None);
        assert_eq!(parse_trigger("", "-PT15"), None);
        assert_eq!(parse_trigger("", "-P1H"), None);
    }

    #[test]
    fn alarms_import_export_and_survive_reimport() {
        let s = Store::open_in_memory().unwrap();
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a1\r\nSUMMARY:Flight\r\nDTSTART:20261220T080000\r\n\
BEGIN:VALARM\r\nTRIGGER:-PT2H\r\nEND:VALARM\r\nBEGIN:VALARM\r\nTRIGGER;RELATED=END:PT0S\r\nEND:VALARM\r\n\
BEGIN:VALARM\r\nTRIGGER:-P1D\r\nEND:VALARM\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:a2\r\nSUMMARY:Holiday\r\nDTSTART;VALUE=DATE:20261224\r\n\
BEGIN:VALARM\r\nTRIGGER:-PT15H\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        s.import_ics(ics).unwrap();
        let by_title = |s: &Store, t: &str| {
            s.events_between("2026-12-01", "2027-01-01")
                .unwrap()
                .into_iter()
                .find(|o| o.event.title == t)
                .unwrap()
                .event
        };
        assert_eq!(by_title(&s, "Flight").reminders, Some(vec![120, 1440]));
        assert_eq!(by_title(&s, "Holiday").reminders, Some(vec![1440]), "15 h before midnight: the day before");

        // A re-import without alarms keeps the reminders set here.
        let flight = by_title(&s, "Flight");
        s.update_event(
            &flight.id,
            EventInput {
                title: flight.title.clone(),
                start: flight.start.clone(),
                reminders: Some(vec![30]),
                ..Default::default()
            },
        )
        .unwrap();
        s.import_ics("BEGIN:VEVENT\r\nUID:a1\r\nSUMMARY:Flight\r\nDTSTART:20261220T090000\r\nEND:VEVENT\r\n").unwrap();
        let flight = by_title(&s, "Flight");
        assert_eq!((flight.start.as_str(), flight.reminders.clone()), ("2026-12-20T09:00", Some(vec![30])));

        let text = s.export_ics().unwrap();
        assert!(text.contains("BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Flight\r\nTRIGGER:-PT30M\r\nEND:VALARM"));
        let b = Store::open_in_memory().unwrap();
        b.import_ics(&text).unwrap();
        assert_eq!(by_title(&b, "Flight").reminders, Some(vec![30]));
        assert_eq!(by_title(&b, "Holiday").reminders, Some(vec![1440]));
    }

    fn input(title: &str, start: &str, end: Option<&str>) -> EventInput {
        EventInput {
            title: title.into(),
            notes: String::new(),
            location: String::new(),
            start: start.into(),
            end: end.map(Into::into),
            all_day: start.len() == 10,
            rrule: None,
            tz: None,
            reminders: None,
        }
    }

    #[test]
    fn export_round_trips() {
        let a = Store::open_in_memory().unwrap();
        let weekly = a
            .create_event(EventInput {
                rrule: Some("FREQ=WEEKLY;UNTIL=20261228T090000".into()),
                tz: Some("Asia/Tokyo".into()),
                notes: "Bring: notes, laptop; coffee\nSecond line \\ done".into(),
                ..input("Weekly", "2026-12-07T09:00", Some("2026-12-07T09:30"))
            })
            .unwrap();
        a.cancel_occurrence(&weekly.id, "2026-12-14T09:00").unwrap();
        a.edit_occurrence(
            &weekly.id,
            "2026-12-21T09:00",
            EventInput { tz: Some("Asia/Tokyo".into()), ..input("Weekly (late)", "2026-12-21T11:00", None) },
        )
        .unwrap();
        a.create_event(EventInput {
            location: "Café São Paulo, sala 3".into(),
            ..input(
                "Holiday — a long title with ünïcödé that needs folding across lines",
                "2026-12-25",
                Some("2026-12-26"),
            )
        })
        .unwrap();
        a.create_event(input("Floating", "2026-12-10T15:00", None)).unwrap();
        let gone = a.create_event(input("Deleted", "2026-12-11T15:00", None)).unwrap();
        a.delete_event(&gone.id).unwrap();

        let text = a.export_ics().unwrap();
        assert!(text.lines().all(|l| l.trim_end_matches('\r').len() <= 75), "lines are folded");
        assert!(text.contains("RRULE:FREQ=WEEKLY;UNTIL=20261228T000000Z"), "UNTIL is UTC for a zoned start");
        assert!(!text.contains("Deleted"));

        let madrid: Tz = "Europe/Madrid".parse().unwrap();
        let read = |s: &Store| -> Vec<(String, String, String, String, String)> {
            s.events_between_in("2026-12-01", "2027-01-01", &madrid)
                .unwrap()
                .into_iter()
                .map(|o| (o.start, o.end, o.event.title, o.event.notes, o.event.location))
                .collect()
        };
        let b = Store::open_in_memory().unwrap();
        assert_eq!(b.import_ics(&text).unwrap(), ImportSummary { added: 3, updated: 1, skipped: 0 });
        let want = read(&a);
        assert_eq!(want.len(), 5);
        assert_eq!(read(&b), want);
        assert_eq!(b.export_ics().unwrap().lines().filter(|l| l.starts_with("RRULE")).count(), 1);

        // Importing the export into the same profile updates, not duplicates.
        assert_eq!(a.import_ics(&text).unwrap(), ImportSummary { added: 0, updated: 4, skipped: 0 });
        assert_eq!(read(&a), want);
    }
}
