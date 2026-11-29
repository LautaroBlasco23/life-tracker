//! Calendar event sheet codec, ported from
//! `backend/internal/domain/data/service/calendar_events.go`.
//!
//! In Go the `calendar_events` sheet is generated from the GORM model with
//! reflection. The Rust port keeps the resulting column order as a constant
//! in [`super::schema::CALENDAR_EVENTS_HEADER`] and encodes/decodes the
//! nullable recurrence columns explicitly.

use chrono::{DateTime, Utc};

use super::model::CalendarEvent;
use super::schema::CALENDAR_EVENTS_HEADER;
use super::values::{
    decode_int, decode_time, encode_int, encode_optional_time, encode_time_or_zero, encode_uint,
};

/// One sheet row, in `CALENDAR_EVENTS_HEADER` order.
pub fn encode_calendar_event(event: &CalendarEvent) -> Vec<String> {
    debug_assert_eq!(CALENDAR_EVENTS_HEADER.len(), 16);
    vec![
        encode_time_or_zero(event.created_at.as_ref()),
        encode_time_or_zero(event.updated_at.as_ref()),
        encode_optional_time(event.deleted_at.as_ref()),
        event.title.clone(),
        event.description.clone(),
        event.category.clone(),
        encode_uint(event.id),
        encode_uint(event.user_id),
        encode_time_or_zero(Some(&event.start_at)),
        encode_time_or_zero(Some(&event.end_at)),
        event.series_id.clone().unwrap_or_default(),
        event
            .occurrence_index
            .map(|value| encode_int(i64::from(value)))
            .unwrap_or_default(),
        event.recurrence_rule.clone().unwrap_or_default(),
        encode_optional_time(event.recurrence_until.as_ref()),
        event
            .recurrence_interval
            .map(|value| encode_int(i64::from(value)))
            .unwrap_or_default(),
        event.recurrence_weekdays.clone().unwrap_or_default(),
    ]
}

/// Read one row into an event. The archived id and owner are ignored on
/// purpose: an import always mints a fresh id (the sequence is global, so an
/// archived id could belong to another user's row) and re-owns the row with
/// the importing user.
pub fn decode_calendar_event<F>(get: F) -> Result<CalendarEvent, String>
where
    F: Fn(&str) -> String,
{
    let created_at = decode_time(&get("created_at"))?;
    let updated_at = decode_time(&get("updated_at"))?;
    let deleted_at = decode_optional_time(&get("deleted_at"))?;
    let title = get("title");
    let description = get("description");
    let category = get("category");
    let start_at = decode_time(&get("start_at"))?;
    let end_at = decode_time(&get("end_at"))?;
    let series_id = decode_optional_string(&get("series_id"));
    let occurrence_index = decode_optional_int(&get("occurrence_index"))?;
    let recurrence_rule = decode_optional_string(&get("recurrence_rule"));
    let recurrence_until = decode_optional_time(&get("recurrence_until"))?;
    let recurrence_interval = decode_optional_int(&get("recurrence_interval"))?;
    let recurrence_weekdays = decode_optional_string(&get("recurrence_weekdays"));

    Ok(CalendarEvent {
        id: 0,
        user_id: 0,
        title,
        description,
        category,
        start_at,
        end_at,
        created_at: Some(created_at),
        updated_at: Some(updated_at),
        deleted_at,
        series_id,
        occurrence_index,
        recurrence_rule,
        recurrence_until,
        recurrence_interval,
        recurrence_weekdays,
    })
}

fn decode_optional_time(value: &str) -> Result<Option<DateTime<Utc>>, String> {
    if value.is_empty() {
        return Ok(None);
    }
    decode_time(value).map(Some)
}

fn decode_optional_string(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn decode_optional_int(value: &str) -> Result<Option<i32>, String> {
    if value.is_empty() {
        return Ok(None);
    }
    let parsed = decode_int(value)?;
    i32::try_from(parsed)
        .map(Some)
        .map_err(|_| format!("invalid number {value:?}"))
}

/// An event may not be longer than 24 hours, mirroring the calendar domain.
pub const MAX_CALENDAR_EVENT_DURATION: chrono::Duration = chrono::Duration::hours(24);

/// Apply the calendar domain rules to a row read from a backup file, so a
/// restored event is always a valid event.
pub fn validate_calendar_event(event: &CalendarEvent) -> Result<(), String> {
    if event.title.is_empty() {
        return Err("title must not be empty".to_string());
    }
    if event.end_at <= event.start_at {
        return Err("end_at must be after start_at".to_string());
    }
    if event.end_at - event.start_at > MAX_CALENDAR_EVENT_DURATION {
        return Err("event must not exceed 24 hours".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domains::data::values::decode_time;

    fn sample() -> CalendarEvent {
        CalendarEvent {
            id: 21,
            user_id: 1,
            title: "English class".to_string(),
            description: "B2 conversation".to_string(),
            category: "Study".to_string(),
            start_at: decode_time("2026-10-19T10:00:00Z").unwrap(),
            end_at: decode_time("2026-10-19T12:00:00Z").unwrap(),
            created_at: Some(decode_time("2026-10-01T08:00:00Z").unwrap()),
            updated_at: Some(decode_time("2026-10-01T08:00:00Z").unwrap()),
            deleted_at: None,
            series_id: None,
            occurrence_index: None,
            recurrence_rule: None,
            recurrence_until: None,
            recurrence_interval: None,
            recurrence_weekdays: None,
        }
    }

    fn lookup(row: Vec<String>) -> impl Fn(&str) -> String {
        move |column: &str| {
            let index = CALENDAR_EVENTS_HEADER
                .iter()
                .position(|name| *name == column)
                .expect("known column");
            row.get(index).cloned().unwrap_or_default()
        }
    }

    #[test]
    fn encodes_all_columns_in_header_order() {
        let row = encode_calendar_event(&sample());
        assert_eq!(row.len(), CALENDAR_EVENTS_HEADER.len());
        assert_eq!(row[3], "English class");
        assert_eq!(row[4], "B2 conversation");
        assert_eq!(row[5], "Study");
        assert_eq!(row[6], "21");
        assert_eq!(row[7], "1");
        assert_eq!(row[8], "2026-10-19T10:00:00Z");
        assert_eq!(row[9], "2026-10-19T12:00:00Z");
        assert_eq!(row[2], "");
    }

    #[test]
    fn round_trips_single_and_recurring_events() {
        let event = sample();
        let decoded = decode_calendar_event(lookup(encode_calendar_event(&event))).unwrap();
        assert_eq!(decoded.title, event.title);
        assert_eq!(decoded.start_at, event.start_at);
        assert_eq!(decoded.end_at, event.end_at);
        assert_eq!(decoded.deleted_at, None);
        assert_eq!(decoded.series_id, None);

        let recurring = CalendarEvent {
            series_id: Some("a1b2c3d4e5f60718".to_string()),
            occurrence_index: Some(2),
            recurrence_rule: Some("weekly".to_string()),
            recurrence_until: Some(decode_time("2026-11-30T23:59:59Z").unwrap()),
            recurrence_interval: Some(1),
            recurrence_weekdays: Some("monday,wednesday".to_string()),
            ..sample()
        };
        let decoded = decode_calendar_event(lookup(encode_calendar_event(&recurring))).unwrap();
        assert_eq!(decoded.series_id.as_deref(), Some("a1b2c3d4e5f60718"));
        assert_eq!(decoded.occurrence_index, Some(2));
        assert_eq!(decoded.recurrence_rule.as_deref(), Some("weekly"));
        assert_eq!(
            decoded.recurrence_until,
            Some(decode_time("2026-11-30T23:59:59Z").unwrap())
        );
        assert_eq!(decoded.recurrence_interval, Some(1));
        assert_eq!(
            decoded.recurrence_weekdays.as_deref(),
            Some("monday,wednesday")
        );
    }

    #[test]
    fn validates_calendar_domain_rules() {
        assert!(validate_calendar_event(&sample()).is_ok());

        let empty_title = CalendarEvent {
            title: String::new(),
            ..sample()
        };
        assert_eq!(
            validate_calendar_event(&empty_title).unwrap_err(),
            "title must not be empty"
        );

        let backwards = CalendarEvent {
            end_at: decode_time("2026-10-19T09:00:00Z").unwrap(),
            ..sample()
        };
        assert_eq!(
            validate_calendar_event(&backwards).unwrap_err(),
            "end_at must be after start_at"
        );

        let too_long = CalendarEvent {
            end_at: decode_time("2026-10-20T11:00:00Z").unwrap(),
            ..sample()
        };
        assert_eq!(
            validate_calendar_event(&too_long).unwrap_err(),
            "event must not exceed 24 hours"
        );

        let exactly_a_day = CalendarEvent {
            end_at: decode_time("2026-10-20T10:00:00Z").unwrap(),
            ..sample()
        };
        assert!(validate_calendar_event(&exactly_a_day).is_ok());

        // A fraction of a second over 24 hours is rejected too.
        let fraction_over = CalendarEvent {
            end_at: decode_time("2026-10-20T10:00:00.5Z").unwrap(),
            ..sample()
        };
        assert_eq!(
            validate_calendar_event(&fraction_over).unwrap_err(),
            "event must not exceed 24 hours"
        );
    }

    #[test]
    fn rejects_invalid_timestamps_and_numbers() {
        let mut row = encode_calendar_event(&sample());
        let start_index = CALENDAR_EVENTS_HEADER
            .iter()
            .position(|column| *column == "start_at")
            .unwrap();
        row[start_index] = "not-a-time".to_string();
        assert!(decode_calendar_event(lookup(row)).is_err());

        let mut row = encode_calendar_event(&sample());
        let index = CALENDAR_EVENTS_HEADER
            .iter()
            .position(|column| *column == "occurrence_index")
            .unwrap();
        row[index] = "not-a-number".to_string();
        assert!(decode_calendar_event(lookup(row)).is_err());
    }
}
