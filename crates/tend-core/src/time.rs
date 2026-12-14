//! Times are stored as local wall-clock strings: `YYYY-MM-DD` for all-day
//! values and `YYYY-MM-DDTHH:MM` for timed ones. That keeps the files easy to
//! read and diff, and matches how people think about their schedule.

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};

use crate::{Error, Result};

pub fn now_stamp() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

/// Parse either a date or a date-time. Dates become midnight.
pub fn parse(s: &str) -> Result<NaiveDateTime> {
    let s = s.trim();
    if let Ok(dt) = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M") {
        return Ok(dt);
    }
    if let Ok(dt) = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S") {
        return Ok(dt);
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Ok(d.and_time(NaiveTime::MIN));
    }
    Err(Error::Invalid(format!("unrecognised date or time: {s}")))
}

pub fn is_date_only(s: &str) -> bool {
    s.trim().len() == 10
}

pub fn format(dt: NaiveDateTime, date_only: bool) -> String {
    if date_only {
        dt.format("%Y-%m-%d").to_string()
    } else {
        dt.format("%Y-%m-%dT%H:%M").to_string()
    }
}
