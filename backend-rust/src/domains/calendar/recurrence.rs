//! Pure weekly-recurrence expansion.
//!
//! Ports `buildOccurrences` / `normalizeWeekdays` from
//! `backend/internal/domain/calendar/service`. Occurrences are materialized
//! one row per event, so the read path needs no special casing. The step is
//! applied on the wall clock in the user's timezone (not by adding 7*24h to
//! the instant): a class at 10:00 stays at 10:00 after a DST change.

use chrono::{DateTime, Datelike, LocalResult, TimeDelta, TimeZone, Utc, Weekday};
use chrono_tz::Tz;

use super::dto::{CalendarRecurrenceRequest, CreateCalendarEventRequest, RECURRENCE_RULE_WEEKLY};

/// A calendar block may not exceed 24 hours.
pub const MAX_EVENT_DURATION_HOURS: i64 = 24;
/// Cap on the rows a single series may create.
pub const MAX_OCCURRENCES_PER_SERIES: usize = 100;
/// Widest gap between two occurrences, in weeks.
pub const MAX_RECURRENCE_INTERVAL_WEEKS: i32 = 52;
/// Step of a weekly rule.
const DAYS_PER_WEEK: i64 = 7;

const WEEKDAY_NAMES: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// One generated occurrence (still without ids/series metadata).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
}

/// Validate an event interval: strictly positive and at most 24 hours.
pub fn validate_event_interval(start: DateTime<Utc>, end: DateTime<Utc>) -> Result<(), String> {
    let duration = end.signed_duration_since(start);
    if duration <= TimeDelta::zero() {
        return Err("end must be after start".to_string());
    }
    if duration > TimeDelta::hours(MAX_EVENT_DURATION_HOURS) {
        return Err("calendar event cannot exceed 24 hours".to_string());
    }
    Ok(())
}

/// Number of weeks between two occurrences; defaults to 1 like Go.
pub fn recurrence_interval(recurrence: &CalendarRecurrenceRequest) -> i32 {
    recurrence.interval.unwrap_or(1)
}

/// Build the occurrences of a weekly rule, plus the normalized weekday list.
///
/// The returned list is sorted, lowercase and de-duplicated; it is persisted
/// as the series echo (`recurrence_weekdays`).
pub fn build_occurrences(
    req: &CreateCalendarEventRequest,
    tz: Tz,
) -> Result<(Vec<Occurrence>, Vec<&'static str>), String> {
    let recurrence = req
        .recurrence
        .as_ref()
        .ok_or_else(|| "recurrence is required".to_string())?;

    if recurrence.rule != RECURRENCE_RULE_WEEKLY {
        return Err("unsupported recurrence rule".to_string());
    }

    let until = recurrence
        .until
        .ok_or_else(|| "recurrence until is required for weekly events".to_string())?;

    let interval = recurrence_interval(recurrence);
    if !(1..=MAX_RECURRENCE_INTERVAL_WEEKS).contains(&interval) {
        return Err(format!(
            "recurrence interval must be between 1 and {MAX_RECURRENCE_INTERVAL_WEEKS} weeks"
        ));
    }

    if until < req.start_at {
        return Err("recurrence until must not be before the event start".to_string());
    }

    let local_start = req.start_at.with_timezone(&tz);
    let raw_weekdays = recurrence.weekdays.clone().unwrap_or_default();
    let weekdays = normalize_weekdays(&raw_weekdays, local_start.weekday())?;

    let duration = req.end_at.signed_duration_since(req.start_at);
    let step = DAYS_PER_WEEK * i64::from(interval);
    let start_offset = i64::from(local_start.weekday().num_days_from_monday());
    let base_date = local_start.date_naive();
    let time_of_day = local_start.time();
    let offsets = weekday_offsets(&weekdays);

    let mut occurrences: Vec<Occurrence> = Vec::with_capacity(weekdays.len() * 2);
    let mut weeks: i64 = 0;
    loop {
        for day_offset in &offsets {
            let days = weeks * step + (*day_offset as i64) - start_offset;
            let Some(date) = base_date.checked_add_signed(TimeDelta::days(days)) else {
                return Err("recurring event exceeds the supported date range".to_string());
            };
            let start = resolve_local(tz, date.and_time(time_of_day)).with_timezone(&Utc);

            // Candidates of the starting week that fall before the event
            // start (selected days earlier in that week) are skipped.
            if start < req.start_at {
                continue;
            }
            // The sequence is strictly increasing, so the first candidate past
            // `until` ends the whole series.
            if start > until {
                return Ok((occurrences, weekdays));
            }
            if occurrences.len() >= MAX_OCCURRENCES_PER_SERIES {
                return Err(format!(
                    "recurring event exceeds the maximum of {MAX_OCCURRENCES_PER_SERIES} occurrences"
                ));
            }

            occurrences.push(Occurrence {
                start_at: start,
                end_at: start + duration,
            });
        }
        weeks += 1;
    }
}

/// Validate day names and return them sorted, de-duplicated, lowercase. An
/// empty list defaults to the weekday of `local_start_weekday`.
pub fn normalize_weekdays(
    raw: &[String],
    local_start_weekday: Weekday,
) -> Result<Vec<&'static str>, String> {
    if raw.is_empty() {
        return Ok(vec![
            WEEKDAY_NAMES[local_start_weekday.num_days_from_monday() as usize],
        ]);
    }

    let mut offsets: Vec<usize> = Vec::with_capacity(raw.len());
    for name in raw {
        let normalized = name.trim().to_lowercase();
        let Some(offset) = WEEKDAY_NAMES.iter().position(|day| *day == normalized) else {
            return Err(format!("unsupported recurrence weekday {name:?}"));
        };
        if !offsets.contains(&offset) {
            offsets.push(offset);
        }
    }
    offsets.sort_unstable();

    Ok(offsets
        .into_iter()
        .map(|offset| WEEKDAY_NAMES[offset])
        .collect())
}

/// Map normalized day names back to their Monday-based offsets.
pub fn weekday_offsets(weekdays: &[&'static str]) -> Vec<usize> {
    weekdays
        .iter()
        .map(|name| {
            WEEKDAY_NAMES
                .iter()
                .position(|day| day == name)
                .expect("normalized weekday name")
        })
        .collect()
}

/// Resolve a local wall-clock time in `tz`. Ambiguous times pick the earliest
/// offset (both offsets describe the same instant on the clock); nonexistent
/// times (spring-forward gap) shift forward by one hour, mirroring Go's
/// normalization in `time.Date`.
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

/// Identifier shared by every occurrence of a series: 16 random bytes as 32
/// lowercase hex characters (Go's `newSeriesID`).
pub fn new_series_id() -> String {
    use rand::Rng;

    let mut bytes = [0u8; 16];
    rand::rng().fill(&mut bytes);
    hex_lower(&bytes)
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Format the `recurrence_weekdays` echo (`"monday,wednesday"`).
pub fn weekdays_echo(weekdays: &[&'static str]) -> String {
    weekdays.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domains::calendar::dto::CalendarRecurrenceRequest;
    use chrono::Timelike;

    fn request(
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        until: Option<DateTime<Utc>>,
        weekdays: Option<Vec<String>>,
    ) -> CreateCalendarEventRequest {
        CreateCalendarEventRequest {
            title: "English class".into(),
            description: String::new(),
            category: "Study".into(),
            start_at: start,
            end_at: end,
            recurrence: Some(CalendarRecurrenceRequest {
                rule: RECURRENCE_RULE_WEEKLY.into(),
                interval: Some(1),
                until,
                weekdays,
            }),
        }
    }

    fn monday() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-10-19T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn interval_validation_matches_go() {
        let start = monday();
        assert_eq!(
            validate_event_interval(start, start),
            Err("end must be after start".to_string())
        );
        assert_eq!(
            validate_event_interval(start, start + TimeDelta::hours(25)),
            Err("calendar event cannot exceed 24 hours".to_string())
        );
        assert!(validate_event_interval(start, start + TimeDelta::hours(24)).is_ok());
    }

    #[test]
    fn normalizes_weekdays_sorted_deduplicated_and_defaulted() {
        let raw = vec![
            "friday".to_string(),
            " Wednesday ".to_string(),
            "monday".to_string(),
            "monday".to_string(),
        ];
        assert_eq!(
            normalize_weekdays(&raw, Weekday::Mon).unwrap(),
            vec!["monday", "wednesday", "friday"]
        );
        assert_eq!(
            normalize_weekdays(&[], Weekday::Sun).unwrap(),
            vec!["sunday"]
        );
        assert_eq!(
            normalize_weekdays(&["funday".to_string()], Weekday::Mon),
            Err("unsupported recurrence weekday \"funday\"".to_string())
        );
    }

    #[test]
    fn weekly_series_steps_one_week_and_respects_until_inclusive() {
        let start = monday();
        let until = start + TimeDelta::days(14);
        let req = request(start, start + TimeDelta::hours(2), Some(until), None);
        let (occurrences, weekdays) = build_occurrences(&req, Tz::UTC).unwrap();

        assert_eq!(weekdays, vec!["monday"]);
        assert_eq!(occurrences.len(), 3);
        for (index, occurrence) in occurrences.iter().enumerate() {
            assert_eq!(
                occurrence.start_at,
                start + TimeDelta::days(7 * index as i64)
            );
            assert_eq!(occurrence.end_at, occurrence.start_at + TimeDelta::hours(2));
        }
    }

    #[test]
    fn until_before_last_occurrence_excludes_it() {
        let start = monday();
        let req = request(
            start,
            start + TimeDelta::hours(2),
            Some(start + TimeDelta::days(14) - TimeDelta::seconds(1)),
            None,
        );
        let (occurrences, _) = build_occurrences(&req, Tz::UTC).unwrap();
        assert_eq!(occurrences.len(), 2);
    }

    #[test]
    fn rejects_invalid_rules_matching_go_messages() {
        let start = monday();
        let mut req = request(start, start + TimeDelta::hours(1), None, None);
        assert_eq!(
            build_occurrences(&req, Tz::UTC).unwrap_err(),
            "recurrence until is required for weekly events"
        );

        req.recurrence.as_mut().unwrap().rule = "daily".into();
        assert_eq!(
            build_occurrences(&req, Tz::UTC).unwrap_err(),
            "unsupported recurrence rule"
        );

        req.recurrence.as_mut().unwrap().rule = RECURRENCE_RULE_WEEKLY.into();
        req.recurrence.as_mut().unwrap().until = Some(start);
        req.recurrence.as_mut().unwrap().interval = Some(0);
        assert_eq!(
            build_occurrences(&req, Tz::UTC).unwrap_err(),
            "recurrence interval must be between 1 and 52 weeks"
        );

        req.recurrence.as_mut().unwrap().interval = Some(1);
        req.recurrence.as_mut().unwrap().until = Some(start - TimeDelta::hours(1));
        assert_eq!(
            build_occurrences(&req, Tz::UTC).unwrap_err(),
            "recurrence until must not be before the event start"
        );
    }

    #[test]
    fn caps_the_number_of_occurrences() {
        let start = monday();
        let hundred = request(
            start,
            start + TimeDelta::hours(1),
            Some(start + TimeDelta::days(99 * 7)),
            None,
        );
        let (occurrences, _) = build_occurrences(&hundred, Tz::UTC).unwrap();
        assert_eq!(occurrences.len(), 100);

        let hundred_and_one = request(
            start,
            start + TimeDelta::hours(1),
            Some(start + TimeDelta::days(100 * 7)),
            None,
        );
        assert_eq!(
            build_occurrences(&hundred_and_one, Tz::UTC).unwrap_err(),
            "recurring event exceeds the maximum of 100 occurrences"
        );
    }

    #[test]
    fn multi_weekday_series_is_chronological() {
        let start = monday();
        let until = start + TimeDelta::days(27);
        let req = request(
            start,
            start + TimeDelta::hours(2),
            Some(until),
            Some(vec![
                "friday".into(),
                "wednesday".into(),
                "monday".into(),
                "monday".into(),
            ]),
        );
        let (occurrences, weekdays) = build_occurrences(&req, Tz::UTC).unwrap();
        assert_eq!(weekdays, vec!["monday", "wednesday", "friday"]);
        assert_eq!(occurrences.len(), 12);

        let day_offsets = [0, 2, 4];
        for (index, occurrence) in occurrences.iter().enumerate() {
            let expected =
                start + TimeDelta::days(((index / 3) * 7 + day_offsets[index % 3]) as i64);
            assert_eq!(occurrence.start_at, expected);
        }
    }

    #[test]
    fn dst_transition_keeps_wall_clock_time() {
        let tz: Tz = "America/New_York".parse().unwrap();
        // 2026-03-02 10:00 EST (UTC-5) = 15:00 UTC.
        let start = DateTime::parse_from_rfc3339("2026-03-02T15:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let until = start + TimeDelta::days(21);
        let req = request(start, start + TimeDelta::hours(2), Some(until), None);

        let (occurrences, _) = build_occurrences(&req, tz).unwrap();
        assert_eq!(occurrences.len(), 4);
        for occurrence in &occurrences {
            let local = occurrence.start_at.with_timezone(&tz);
            assert_eq!(local.hour(), 10);
            assert_eq!(local.minute(), 0);
        }
        assert_eq!(occurrences[0].start_at.hour(), 15);
        assert_eq!(occurrences[1].start_at.hour(), 14);
    }

    #[test]
    fn multi_weekday_dst_transition_keeps_wall_clock_time() {
        let tz: Tz = "America/New_York".parse().unwrap();
        let start = DateTime::parse_from_rfc3339("2026-03-02T15:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let until = start + TimeDelta::days(25);
        let req = request(
            start,
            start + TimeDelta::hours(2),
            Some(until),
            Some(vec!["sunday".into(), "monday".into()]),
        );

        let (occurrences, weekdays) = build_occurrences(&req, tz).unwrap();
        assert_eq!(weekdays, vec!["monday", "sunday"]);
        assert_eq!(occurrences.len(), 7);
        for (index, occurrence) in occurrences.iter().enumerate() {
            let local = occurrence.start_at.with_timezone(&tz);
            let expected = if index % 2 == 0 {
                Weekday::Mon
            } else {
                Weekday::Sun
            };
            assert_eq!(local.weekday(), expected);
            assert_eq!(local.hour(), 10);
        }
        assert_eq!(occurrences[0].start_at.hour(), 15);
        assert_eq!(occurrences[1].start_at.hour(), 14);
    }

    #[test]
    fn series_ids_are_32_lowercase_hex_chars() {
        let id = new_series_id();
        assert_eq!(id.len(), 32);
        assert!(
            id.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_ne!(id, new_series_id());
    }

    #[test]
    fn weekdays_echo_joins_normalized_names() {
        assert_eq!(weekdays_echo(&["monday", "wednesday"]), "monday,wednesday");
    }
}
