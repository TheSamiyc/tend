//! .ics (iCalendar) import: VEVENTs with their title, notes, location,
//! times, time zone and repeat rule, including cancelled (EXDATE) and changed
//! (RECURRENCE-ID) occurrences. Re-importing a file updates events with the
//! same UID instead of duplicating them. Alarms are ignored.

use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use serde::Serialize;

use crate::time::format;
use crate::{EventInput, Result, Store};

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
}

fn parse_events(text: &str) -> Vec<Raw> {
    let mut out = Vec::new();
    let mut cur: Option<Raw> = None;
    // Components inside the event (VALARM...): their properties aren't the event's.
    let mut nested = 0usize;
    for line in unfold(text) {
        let Some((head, value)) = line.split_once(':') else { continue };
        let (name, params) = head.split_once(';').unwrap_or((head, ""));
        let name = name.to_ascii_uppercase();
        if cur.is_some() {
            if name == "BEGIN" {
                nested += 1;
                continue;
            }
            if name == "END" && nested > 0 {
                nested -= 1;
                continue;
            }
            if nested > 0 {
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
            rrule: self.rrule.clone(),
            tz: zone.map(|z| z.name().to_string()),
        })
    }
}

impl Store {
    pub fn import_ics(&self, text: &str) -> Result<ImportSummary> {
        let mut summary = ImportSummary::default();
        let tx = self.conn.unchecked_transaction()?;
        let (masters, changed): (Vec<Raw>, Vec<Raw>) =
            parse_events(text).into_iter().partition(|r| r.recurrence_id.is_none());
        for raw in &masters {
            let Some(input) = raw.input().filter(|_| !raw.cancelled) else {
                summary.skipped += 1;
                continue;
            };
            let existing = match &raw.uid {
                Some(uid) => self.event_id_by_uid(uid)?,
                None => None,
            };
            let res = match existing {
                Some(id) => self.update_event(&id, input).map(|e| (e, true)),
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
        assert_eq!(occ[1].event.tz.as_deref(), Some("America/New_York"));
        // Importing again changes nothing.
        let r = s.import_ics(ics).unwrap();
        assert_eq!(r, ImportSummary { added: 0, updated: 3, skipped: 1 });
        assert_eq!(s.events_between_in("2026-12-01", "2027-01-01", &madrid).unwrap().len(), 4);
    }
}
