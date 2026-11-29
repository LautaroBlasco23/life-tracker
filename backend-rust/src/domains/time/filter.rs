//! Date-range derivation for the time listing.
//!
//! Ports `calculateDateRange` from `backend/internal/domain/time/repository`.
//! Every boundary is built on the wall clock in the user's timezone and then
//! converted to UTC for the SQL comparison:
//!
//! * explicit `start_date`/`end_date` take precedence and cover whole days;
//! * otherwise `month`+`year`, `month` (current year) or `year`;
//! * month ranges end one nanosecond before the first of the next month.

use chrono::{DateTime, Datelike, LocalResult, NaiveDate, TimeDelta, TimeZone, Utc};
use chrono_tz::Tz;

use super::dto::TimeRecordFilter;
use super::model::TimeRecordRange;

/// Compute the UTC range for a filter. `now` is injected so the month-only
/// "current year" branch is testable.
pub fn calculate_range(filter: &TimeRecordFilter, tz: Tz, now: DateTime<Utc>) -> TimeRecordRange {
    if filter.start_date.is_some() || filter.end_date.is_some() {
        let start = filter.start_date.map(|date| start_of_day(date, tz));
        let end = filter.end_date.map(|date| end_of_day(date, tz));
        return TimeRecordRange { start, end };
    }

    if let (Some(month), Some(year)) = (filter.month, filter.year) {
        let (start, end) = month_range(year, month, tz);
        return TimeRecordRange {
            start: Some(start),
            end: Some(end),
        };
    }

    if let Some(month) = filter.month {
        let current_year = now.with_timezone(&tz).year();
        let (start, end) = month_range(current_year, month, tz);
        return TimeRecordRange {
            start: Some(start),
            end: Some(end),
        };
    }

    if let Some(year) = filter.year {
        return TimeRecordRange {
            start: Some(start_of_day(
                NaiveDate::from_ymd_opt(year, 1, 1).expect("valid year start"),
                tz,
            )),
            end: Some(end_of_day(
                NaiveDate::from_ymd_opt(year, 12, 31).expect("valid year end"),
                tz,
            )),
        };
    }

    TimeRecordRange::default()
}

fn month_range(year: i32, month: i32, tz: Tz) -> (DateTime<Utc>, DateTime<Utc>) {
    let start_date = NaiveDate::from_ymd_opt(year, month as u32, 1).expect("valid month start");
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let next_start =
        NaiveDate::from_ymd_opt(next_year, next_month as u32, 1).expect("valid next month start");

    let start = start_of_day(start_date, tz);
    let end = resolve_local(
        tz,
        next_start.and_hms_opt(0, 0, 0).expect("midnight is valid"),
    )
    .with_timezone(&Utc)
        - TimeDelta::nanoseconds(1);
    (start, end)
}

fn start_of_day(date: NaiveDate, tz: Tz) -> DateTime<Utc> {
    resolve_local(tz, date.and_hms_opt(0, 0, 0).expect("midnight is valid")).with_timezone(&Utc)
}

fn end_of_day(date: NaiveDate, tz: Tz) -> DateTime<Utc> {
    resolve_local(
        tz,
        date.and_hms_nano_opt(23, 59, 59, 999_999_999)
            .expect("end of day is valid"),
    )
    .with_timezone(&Utc)
}

/// Resolve a local wall clock in `tz`, mirroring Go's `time.Date`:
/// ambiguous times pick the earliest offset, nonexistent times shift forward
/// one hour.
fn resolve_local(tz: Tz, naive: chrono::NaiveDateTime) -> DateTime<Tz> {
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(value) => value,
        LocalResult::Ambiguous(earliest, _) => earliest,
        LocalResult::None => {
            let shifted = naive + TimeDelta::hours(1);
            tz.from_local_datetime(&shifted)
                .earliest()
                .unwrap_or_else(|| tz.from_utc_datetime(&naive))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(value: &str) -> NaiveDate {
        NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap()
    }

    fn filter() -> TimeRecordFilter {
        TimeRecordFilter::default()
    }

    #[test]
    fn no_filter_has_no_range() {
        let range = calculate_range(&filter(), Tz::UTC, Utc::now());
        assert!(range.start.is_none());
        assert!(range.end.is_none());
    }

    #[test]
    fn explicit_dates_cover_whole_days() {
        let filter = TimeRecordFilter {
            start_date: Some(date("2024-03-10")),
            end_date: Some(date("2024-03-31")),
            ..filter()
        };
        let range = calculate_range(&filter, Tz::UTC, Utc::now());
        assert_eq!(
            range.start.unwrap().to_rfc3339(),
            "2024-03-10T00:00:00+00:00"
        );
        assert_eq!(
            range.end.unwrap().to_rfc3339(),
            "2024-03-31T23:59:59.999999999+00:00"
        );
    }

    #[test]
    fn explicit_dates_are_anchored_in_the_request_timezone() {
        let tz: Tz = "America/New_York".parse().unwrap();
        let filter = TimeRecordFilter {
            start_date: Some(date("2024-03-10")),
            ..filter()
        };
        // 2024-03-10 00:00 EST is 05:00 UTC.
        let range = calculate_range(&filter, tz, Utc::now());
        assert_eq!(
            range.start.unwrap().to_rfc3339(),
            "2024-03-10T05:00:00+00:00"
        );
    }

    #[test]
    fn month_and_year_span_the_calendar_month() {
        let filter = TimeRecordFilter {
            month: Some(1),
            year: Some(2024),
            ..filter()
        };
        let range = calculate_range(&filter, Tz::UTC, Utc::now());
        assert_eq!(
            range.start.unwrap().to_rfc3339(),
            "2024-01-01T00:00:00+00:00"
        );
        assert_eq!(
            range.end.unwrap().to_rfc3339(),
            "2024-01-31T23:59:59.999999999+00:00"
        );
    }

    #[test]
    fn december_wraps_to_the_next_year() {
        let filter = TimeRecordFilter {
            month: Some(12),
            year: Some(2024),
            ..filter()
        };
        let range = calculate_range(&filter, Tz::UTC, Utc::now());
        assert_eq!(
            range.end.unwrap().to_rfc3339(),
            "2024-12-31T23:59:59.999999999+00:00"
        );
    }

    #[test]
    fn month_only_uses_the_current_year_in_the_timezone() {
        let tz: Tz = "America/New_York".parse().unwrap();
        // 2025-01-01T02:00Z is still 2024-12-31 in New York.
        let now = DateTime::parse_from_rfc3339("2025-01-01T02:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let filter = TimeRecordFilter {
            month: Some(6),
            ..filter()
        };
        let range = calculate_range(&filter, tz, now);
        assert_eq!(
            range.start.unwrap().to_rfc3339(),
            "2024-06-01T04:00:00+00:00"
        );
    }

    #[test]
    fn year_only_spans_the_calendar_year() {
        let filter = TimeRecordFilter {
            year: Some(2024),
            ..filter()
        };
        let range = calculate_range(&filter, Tz::UTC, Utc::now());
        assert_eq!(
            range.start.unwrap().to_rfc3339(),
            "2024-01-01T00:00:00+00:00"
        );
        assert_eq!(
            range.end.unwrap().to_rfc3339(),
            "2024-12-31T23:59:59.999999999+00:00"
        );
    }

    #[test]
    fn explicit_dates_win_over_month_and_year() {
        let filter = TimeRecordFilter {
            start_date: Some(date("2024-05-01")),
            end_date: Some(date("2024-05-02")),
            month: Some(1),
            year: Some(2024),
            ..filter()
        };
        let range = calculate_range(&filter, Tz::UTC, Utc::now());
        assert_eq!(
            range.start.unwrap().to_rfc3339(),
            "2024-05-01T00:00:00+00:00"
        );
    }
}
