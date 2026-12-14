//! Repeat rules use the iCalendar RRULE format (`FREQ=WEEKLY;BYDAY=MO,WE`),
//! so imported calendars and tasks share one rule language.
//!
//! Times are wall-clock, so they are expanded as if they were UTC. That keeps
//! "9:00 every Monday" at 9:00 across daylight-saving changes.

use chrono::{NaiveDateTime, TimeZone, Utc};
use rrule::{RRuleSet, Tz};

use crate::{Error, Result};

/// Hard cap on occurrences returned by one expansion.
const LIMIT: u16 = 2000;

fn normalise(rule: &str) -> String {
    let rule = rule.trim();
    let rule = rule.strip_prefix("RRULE:").unwrap_or(rule);
    rule.split(';')
        .filter(|p| !p.is_empty())
        .map(|part| match part.split_once('=') {
            Some(("UNTIL", v)) => {
                // Make UNTIL a UTC date-time, as the parser requires with a UTC start.
                let v = v.trim_end_matches('Z');
                if v.len() == 8 {
                    format!("UNTIL={v}T235959Z")
                } else {
                    format!("UNTIL={v}Z")
                }
            }
            _ => part.to_string(),
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn to_tz(dt: NaiveDateTime) -> chrono::DateTime<Tz> {
    Utc.from_utc_datetime(&dt).with_timezone(&Tz::UTC)
}

fn build(rule: &str, start: NaiveDateTime) -> Result<RRuleSet> {
    let text = format!(
        "DTSTART:{}Z\nRRULE:{}",
        start.format("%Y%m%dT%H%M%S"),
        normalise(rule)
    );
    text.parse::<RRuleSet>()
        .map_err(|e| Error::Invalid(format!("repeat rule: {e}")))
}

/// Check that a rule can be used.
pub fn validate(rule: &str) -> Result<()> {
    build(rule, chrono::NaiveDate::from_ymd_opt(2000, 1, 1).unwrap().into()).map(|_| ())
}

/// Occurrences of a series that starts at `start`, within `[from, to)`.
pub fn between(
    rule: &str,
    start: NaiveDateTime,
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Result<Vec<NaiveDateTime>> {
    let set = build(rule, start)?;
    let from_tz = to_tz(from - chrono::Duration::seconds(1));
    let res = set.after(from_tz).before(to_tz(to)).all(LIMIT);
    Ok(res
        .dates
        .into_iter()
        .map(|d| d.naive_utc())
        .filter(|d| *d >= from && *d < to)
        .collect())
}

/// The first occurrence strictly after `after`, if the series has one.
pub fn next_after(rule: &str, start: NaiveDateTime, after: NaiveDateTime) -> Result<Option<NaiveDateTime>> {
    let set = build(rule, start)?;
    let res = set.after(to_tz(after)).all(2);
    Ok(res.dates.into_iter().map(|d| d.naive_utc()).find(|d| *d > after))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::parse;

    #[test]
    fn weekly_between() {
        let got = between(
            "FREQ=WEEKLY;BYDAY=MO,WE",
            parse("2026-12-14T09:00").unwrap(),
            parse("2026-12-14").unwrap(),
            parse("2026-12-21").unwrap(),
        )
        .unwrap();
        assert_eq!(got, vec![parse("2026-12-14T09:00").unwrap(), parse("2026-12-16T09:00").unwrap()]);
    }

    #[test]
    fn next_and_until() {
        let start = parse("2026-01-31").unwrap();
        assert_eq!(
            next_after("FREQ=DAILY;INTERVAL=2", start, start).unwrap(),
            Some(parse("2026-02-02").unwrap())
        );
        assert_eq!(next_after("RRULE:FREQ=DAILY;UNTIL=20260131", start, start).unwrap(), None);
        assert!(validate("FREQ=NEVER").is_err());
    }
}
