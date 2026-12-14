//! Minimal .ics (iCalendar) import: VEVENTs with their title, notes,
//! location, times and repeat rule. Re-importing a file updates events with
//! the same UID instead of duplicating them.

use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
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

/// Returns the local wall-clock time and whether the value was a bare date.
fn parse_time(params: &str, value: &str) -> Option<(NaiveDateTime, bool)> {
    let value = value.trim();
    if params.contains("VALUE=DATE") && !params.contains("VALUE=DATE-TIME") || value.len() == 8 {
        let d = NaiveDate::parse_from_str(value, "%Y%m%d").ok()?;
        return Some((d.and_hms_opt(0, 0, 0)?, true));
    }
    if let Some(utc) = value.strip_suffix('Z') {
        let dt = NaiveDateTime::parse_from_str(utc, "%Y%m%dT%H%M%S").ok()?;
        return Some((Utc.from_utc_datetime(&dt).with_timezone(&Local).naive_local(), false));
    }
    // Floating time or TZID: treated as local wall-clock time.
    let dt = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S").ok()?;
    Some((dt, false))
}

#[derive(Default)]
struct Raw {
    uid: Option<String>,
    summary: Option<String>,
    description: String,
    location: String,
    start: Option<(NaiveDateTime, bool)>,
    end: Option<(NaiveDateTime, bool)>,
    rrule: Option<String>,
    has_recurrence_id: bool,
}

fn parse_events(text: &str) -> Vec<Raw> {
    let mut out = Vec::new();
    let mut cur: Option<Raw> = None;
    for line in unfold(text) {
        let Some((head, value)) = line.split_once(':') else { continue };
        let (name, params) = head.split_once(';').unwrap_or((head, ""));
        match (name.to_ascii_uppercase().as_str(), cur.as_mut()) {
            ("BEGIN", None) if value.eq_ignore_ascii_case("VEVENT") => cur = Some(Raw::default()),
            ("END", Some(_)) if value.eq_ignore_ascii_case("VEVENT") => out.extend(cur.take()),
            ("UID", Some(r)) => r.uid = Some(value.trim().to_string()),
            ("SUMMARY", Some(r)) => r.summary = Some(unescape(value)),
            ("DESCRIPTION", Some(r)) => r.description = unescape(value),
            ("LOCATION", Some(r)) => r.location = unescape(value),
            ("DTSTART", Some(r)) => r.start = parse_time(params, value),
            ("DTEND", Some(r)) => r.end = parse_time(params, value),
            ("RRULE", Some(r)) => r.rrule = Some(value.trim().to_string()),
            ("RECURRENCE-ID", Some(r)) => r.has_recurrence_id = true,
            _ => {}
        }
    }
    out
}

impl Store {
    pub fn import_ics(&self, text: &str) -> Result<ImportSummary> {
        let mut summary = ImportSummary::default();
        let tx = self.conn.unchecked_transaction()?;
        for raw in parse_events(text) {
            // Single changed occurrences of a series are not supported yet.
            let Some((start, all_day)) = raw.start else {
                summary.skipped += 1;
                continue;
            };
            if raw.has_recurrence_id {
                summary.skipped += 1;
                continue;
            }
            let input = EventInput {
                title: raw.summary.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "(no title)".into()),
                notes: raw.description,
                location: raw.location,
                start: format(start, all_day),
                end: raw.end.map(|(e, _)| format(e, all_day)),
                all_day,
                rrule: raw.rrule,
            };
            let existing = match &raw.uid {
                Some(uid) => self.event_id_by_uid(uid)?,
                None => None,
            };
            let res = match existing {
                Some(id) => self.update_event(&id, input).map(|_| true),
                None => {
                    let input = match input.clean() {
                        Ok(i) => i,
                        Err(_) => {
                            summary.skipped += 1;
                            continue;
                        }
                    };
                    self.insert_event(input, raw.uid.as_deref()).map(|_| false)
                }
            };
            match res {
                Ok(true) => summary.updated += 1,
                Ok(false) => summary.added += 1,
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
}
