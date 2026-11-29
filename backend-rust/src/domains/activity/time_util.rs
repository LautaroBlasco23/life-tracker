//! Timezone/date helpers reproducing the Go `time` semantics the activity,
//! routine and social domains rely on.
//!
//! Go buckets days in the request (or owner) timezone and compares BSON dates
//! against UTC instants derived from local midnights. `chrono_tz` provides the
//! IANA database; the helpers below resolve local midnights the same way
//! `time.Date(y, m, d, 0, 0, 0, 0, loc)` does.

use chrono::{DateTime, Datelike, Duration, LocalResult, NaiveDate, TimeZone, Utc, Weekday};
use chrono_tz::Tz;

/// Go `time.Now().In(loc)`.
pub fn now_in(tz: Tz) -> DateTime<Tz> {
    Utc::now().with_timezone(&tz)
}

/// Go `time.Date(y, m, d, 0, 0, 0, 0, loc)`.
///
/// A non-existent local midnight (DST spring-forward gap) is moved to the
/// first valid instant of that day; an ambiguous one takes the earlier offset.
pub fn local_midnight(date: NaiveDate, tz: Tz) -> DateTime<Tz> {
    let naive = date.and_hms_opt(0, 0, 0).expect("valid midnight");
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => dt,
        LocalResult::Ambiguous(earlier, _later) => earlier,
        LocalResult::None => {
            for minutes in 1..=180 {
                let candidate = naive + Duration::minutes(minutes);
                match tz.from_local_datetime(&candidate) {
                    LocalResult::Single(dt) => return dt,
                    LocalResult::Ambiguous(earlier, _) => return earlier,
                    LocalResult::None => {}
                }
            }
            // Extremely defensive: treat the wall clock as UTC.
            tz.from_utc_datetime(&naive)
        }
    }
}

/// Local midnight instant converted to UTC, the form used for Mongo filters.
pub fn local_midnight_utc(date: NaiveDate, tz: Tz) -> DateTime<Utc> {
    local_midnight(date, tz).with_timezone(&Utc)
}

/// Calendar date of an instant in `tz`.
pub fn local_date(instant: DateTime<Utc>, tz: Tz) -> NaiveDate {
    instant.with_timezone(&tz).date_naive()
}

/// Go `t.Format("2006-01-02")` in `tz`.
pub fn format_day(instant: DateTime<Utc>, tz: Tz) -> String {
    instant.with_timezone(&tz).format("%Y-%m-%d").to_string()
}

/// Go `t.Format("2006-01")` in `tz`.
pub fn format_month(instant: DateTime<Utc>, tz: Tz) -> String {
    instant.with_timezone(&tz).format("%Y-%m").to_string()
}

/// Go `t.Format("2006-01-02")` on a date.
pub fn format_date(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

/// Go `t.Format("2006-01")` on a date.
pub fn format_date_month(date: NaiveDate) -> String {
    date.format("%Y-%m").to_string()
}

/// Lowercase English weekday name, matching `strings.ToLower(time.Weekday.String())`.
pub fn weekday_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "monday",
        Weekday::Tue => "tuesday",
        Weekday::Wed => "wednesday",
        Weekday::Thu => "thursday",
        Weekday::Fri => "friday",
        Weekday::Sat => "saturday",
        Weekday::Sun => "sunday",
    }
}

/// Parse a Go day name (`sunday` .. `saturday`). Invalid names are ignored,
/// like the streak package's `weekdayFromName` returning `ok=false`.
pub fn weekday_from_name(name: &str) -> Option<Weekday> {
    match name.to_ascii_lowercase().as_str() {
        "sunday" => Some(Weekday::Sun),
        "monday" => Some(Weekday::Mon),
        "tuesday" => Some(Weekday::Tue),
        "wednesday" => Some(Weekday::Wed),
        "thursday" => Some(Weekday::Thu),
        "friday" => Some(Weekday::Fri),
        "saturday" => Some(Weekday::Sat),
        _ => None,
    }
}

/// Go `AddDate(0, months, 0)` normalization: surplus days spill into the
/// following month instead of failing (e.g. Jan 31 − 2 months → Dec 1).
pub fn add_months(date: NaiveDate, months: i32) -> NaiveDate {
    let total = date.year() * 12 + date.month0() as i32 + months;
    let year = total.div_euclid(12);
    let month0 = total.rem_euclid(12) as u32;
    let first = NaiveDate::from_ymd_opt(year, month0 + 1, 1).expect("valid first of month");
    first + Duration::days(i64::from(date.day()) - 1)
}

/// Parse `X-Timezone` style IANA name, falling back to UTC.
pub fn parse_tz_or_utc(name: &str) -> Tz {
    if name.is_empty() {
        return Tz::UTC;
    }
    name.parse::<Tz>().unwrap_or(Tz::UTC)
}

/// Owner timezone semantics from `ProfileService.ownerLocation`: nil/empty or
/// invalid values fall back to UTC.
pub fn owner_tz(timezone: &Option<String>) -> Tz {
    match timezone {
        Some(value) if !value.is_empty() => parse_tz_or_utc(value),
        _ => Tz::UTC,
    }
}

/// Convert a JSON-provided instant to UTC, treating Go's zero time as absent.
pub fn normalize_completion_date(value: Option<DateTime<chrono::FixedOffset>>) -> DateTime<Utc> {
    match value {
        Some(dt) if dt.year() > 1 => dt.with_timezone(&Utc),
        _ => Utc::now(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn midnight_is_utc_in_utc() {
        let instant = local_midnight_utc(date(2026, 8, 13), Tz::UTC);
        assert_eq!(instant.to_rfc3339(), "2026-08-13T00:00:00+00:00");
    }

    #[test]
    fn midnight_respects_offsets() {
        let instant = local_midnight_utc(date(2026, 8, 13), chrono_tz::America::New_York);
        assert_eq!(instant.to_rfc3339(), "2026-08-13T04:00:00+00:00");

        let winter = local_midnight_utc(date(2026, 1, 13), chrono_tz::America::New_York);
        assert_eq!(winter.to_rfc3339(), "2026-01-13T05:00:00+00:00");
    }

    #[test]
    fn add_months_matches_go_normalization() {
        assert_eq!(add_months(date(2026, 8, 20), -1), date(2026, 7, 20));
        assert_eq!(add_months(date(2026, 3, 31), -1), date(2026, 3, 3));
        assert_eq!(add_months(date(2026, 1, 31), -2), date(2025, 12, 1));
        assert_eq!(add_months(date(2026, 1, 15), -13), date(2024, 12, 15));
    }

    #[test]
    fn weekday_names_are_lowercase_english() {
        assert_eq!(weekday_name(Weekday::Mon), "monday");
        assert_eq!(weekday_name(Weekday::Sun), "sunday");
        assert_eq!(weekday_from_name("WEDNESDAY"), Some(Weekday::Wed));
        assert_eq!(weekday_from_name("funday"), None);
    }
}
