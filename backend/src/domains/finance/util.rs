//! Date/time helpers shared by the finance port.
//!
//! Go's `time.Time` JSON encoding is RFC3339 with nanosecond precision and a
//! trailing `Z` for UTC. `chrono`'s default serde impl can emit `+00:00`, so the
//! DTOs use the serializer below to stay wire-compatible.

use chrono::{
    DateTime, Datelike, LocalResult, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc,
};
use chrono_tz::Tz;

/// Serialize a UTC instant the way Go's `time.Time.MarshalJSON` does:
/// `2006-01-02T15:04:05[.999999999]Z`, trimming trailing fractional zeros.
pub fn format_go_time(value: &DateTime<Utc>) -> String {
    let base = value.format("%Y-%m-%dT%H:%M:%S").to_string();
    let nanos = value.timestamp_subsec_nanos();
    if nanos == 0 {
        return format!("{base}Z");
    }

    let mut fraction = format!("{nanos:09}");
    while fraction.ends_with('0') {
        fraction.pop();
    }
    format!("{base}.{fraction}Z")
}

/// Parse an RFC3339 timestamp exactly like Go's `time.Time.UnmarshalJSON`
/// (fractional seconds and numeric offsets accepted).
pub fn parse_go_time(raw: &str) -> Result<DateTime<Utc>, chrono::ParseError> {
    DateTime::parse_from_rfc3339(raw).map(|dt| dt.with_timezone(&Utc))
}

/// Serde adapter for required timestamps.
pub mod go_time {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(value: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&super::format_go_time(value))
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<DateTime<Utc>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        super::parse_go_time(&raw).map_err(serde::de::Error::custom)
    }
}

/// Serde adapter for optional timestamps (omitted/`null` become `None`, which
/// is Go's zero `time.Time`).
pub mod go_time_opt {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(value: &Option<DateTime<Utc>>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match value {
            Some(value) => serializer.serialize_str(&super::format_go_time(value)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<DateTime<Utc>>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = Option::<String>::deserialize(deserializer)?;
        match raw {
            None => Ok(None),
            Some(raw) => super::parse_go_time(&raw)
                .map(Some)
                .map_err(serde::de::Error::custom),
        }
    }
}

/// Serde adapter for BSON documents: `chrono::DateTime<Utc>` <-> BSON UTC
/// datetime with the driver's millisecond precision. The `bson` crate's own
/// helper is behind its `chrono-0_4` feature, which the crate graph does not
/// enable, so the conversion lives here.
pub mod bson_datetime {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(value: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let datetime = mongodb::bson::DateTime::from_millis(value.timestamp_millis());
        serde::Serialize::serialize(&datetime, serializer)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<DateTime<Utc>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let datetime = mongodb::bson::DateTime::deserialize(deserializer)?;
        DateTime::from_timestamp_millis(datetime.timestamp_millis())
            .ok_or_else(|| serde::de::Error::custom("timestamp out of range"))
    }
}

/// Strict `2006-01-02` parser. Go's layout requires a 4-2-2 digit date, so
/// inputs such as `2024-1-1` are rejected instead of normalised.
pub fn parse_date_query(raw: &str) -> Option<NaiveDate> {
    let bytes = raw.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return None;
    }

    let year: i32 = raw[0..4].parse().ok()?;
    let month: u32 = raw[5..7].parse().ok()?;
    let day: u32 = raw[8..10].parse().ok()?;
    NaiveDate::from_ymd_opt(year, month, day)
}

/// Resolve a local wall-clock time to a UTC instant. In a DST gap Go's
/// `time.Date` normalises forward; `chrono-tz` returns `None`, so walk forward
/// until a valid instant appears.
pub fn local_to_utc(tz: Tz, naive: NaiveDateTime) -> DateTime<Utc> {
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(value) => value.with_timezone(&Utc),
        LocalResult::Ambiguous(earlier, _later) => earlier.with_timezone(&Utc),
        LocalResult::None => {
            let mut candidate = naive;
            for _ in 0..(24 * 60) {
                candidate += chrono::Duration::minutes(1);
                match tz.from_local_datetime(&candidate) {
                    LocalResult::Single(value) => return value.with_timezone(&Utc),
                    LocalResult::Ambiguous(earlier, _) => return earlier.with_timezone(&Utc),
                    LocalResult::None => {}
                }
            }
            // Unreachable for real IANA zones; keep a deterministic fallback.
            naive.and_utc()
        }
    }
}

/// Start of a local calendar month as a UTC instant.
pub fn month_start(tz: Tz, year: i32, month: u32) -> DateTime<Utc> {
    let naive = NaiveDate::from_ymd_opt(year, month, 1)
        .expect("valid month start")
        .and_hms_opt(0, 0, 0)
        .expect("valid midnight");
    local_to_utc(tz, naive)
}

/// Start of the next local calendar month as a UTC instant.
pub fn next_month_start(tz: Tz, year: i32, month: u32) -> DateTime<Utc> {
    if month == 12 {
        month_start(tz, year + 1, 1)
    } else {
        month_start(tz, year, month + 1)
    }
}

/// Last representable nanosecond of a local calendar month (`start of next
/// month - 1ns`), matching Go's `AddDate(0, 1, 0).Add(-time.Nanosecond)`.
pub fn month_end(tz: Tz, year: i32, month: u32) -> DateTime<Utc> {
    next_month_start(tz, year, month) - chrono::Duration::nanoseconds(1)
}

/// 23:59:59.999999999 local time on the given date.
pub fn end_of_local_day(tz: Tz, date: NaiveDate) -> DateTime<Utc> {
    let naive = date
        .and_hms_nano_opt(23, 59, 59, 999_999_999)
        .expect("valid end of day");
    local_to_utc(tz, naive)
}

/// Midnight local time on the given date.
pub fn start_of_local_day(tz: Tz, date: NaiveDate) -> DateTime<Utc> {
    let naive = date.and_hms_opt(0, 0, 0).expect("valid midnight");
    local_to_utc(tz, naive)
}

/// Midnight UTC on the given calendar date. Used by payment date filters,
/// which Go parses with `time.Parse` (UTC) and does not shift to the request
/// timezone.
pub fn utc_date_midnight(date: NaiveDate) -> DateTime<Utc> {
    date.and_hms_opt(0, 0, 0).expect("valid midnight").and_utc()
}

/// 1 January 00:00:00 local time.
pub fn year_start(tz: Tz, year: i32) -> DateTime<Utc> {
    let naive = NaiveDate::from_ymd_opt(year, 1, 1)
        .expect("valid year start")
        .and_hms_opt(0, 0, 0)
        .expect("valid midnight");
    local_to_utc(tz, naive)
}

/// 31 December 23:59:59.999999999 local time.
pub fn year_end(tz: Tz, year: i32) -> DateTime<Utc> {
    let naive = NaiveDate::from_ymd_opt(year, 12, 31)
        .expect("valid year end")
        .and_hms_nano_opt(23, 59, 59, 999_999_999)
        .expect("valid end of year");
    local_to_utc(tz, naive)
}

/// Start of the current local month at local midnight.
pub fn current_month_start(tz: Tz) -> DateTime<Utc> {
    let now = Utc::now().with_timezone(&tz);
    month_start(tz, now.year(), now.month())
}

/// Start of the current payment period anchored in the request timezone.
///
/// Mirrors `FinanceService.currentPeriodStart`: bimonthly periods begin on
/// odd months (Jan, Mar, …), yearly in January, everything else monthly.
pub fn current_period_start(frequency: &str, tz: Tz) -> DateTime<Utc> {
    let now = Utc::now().with_timezone(&tz);
    let (year, month) = match frequency {
        "bimonthly" => {
            let period = (now.month0()) / 2;
            (now.year(), period * 2 + 1)
        }
        "yearly" => (now.year(), 1),
        _ => (now.year(), now.month()),
    };
    month_start(tz, year, month)
}

/// Go's `time.Month(month).String()`.
pub fn month_name(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

/// Serialize a float the way Go's `encoding/json` does for ordinary values:
/// integral floats have no `.0` suffix (`0`, `500`), while fractional values
/// keep their shortest representation. serde_json/ryu would emit `0.0`.
pub fn go_f64<S>(value: &f64, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    // 2^53: every integer up to here is exactly representable, so the
    // round-trip through i64 is lossless (and matches Go's output).
    const MAX_EXACT_INT: f64 = 9_007_199_254_740_992.0;
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= MAX_EXACT_INT {
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

/// Convert an instant to the BSON millisecond precision used by the Go driver.
pub fn to_bson_millis(value: DateTime<Utc>) -> mongodb::bson::DateTime {
    mongodb::bson::DateTime::from_millis(value.timestamp_millis())
}

/// Format used by `time.Time.Format(time.RFC3339Nano)` in tests/logs.
pub fn rfc3339_nanos(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike;

    #[test]
    fn go_time_format_omits_empty_fraction_and_trims_zeros() {
        let base = Utc.with_ymd_and_hms(2026, 3, 1, 12, 30, 0).unwrap();
        assert_eq!(format_go_time(&base), "2026-03-01T12:30:00Z");
        assert_eq!(
            format_go_time(&(base + chrono::Duration::milliseconds(120))),
            "2026-03-01T12:30:00.12Z"
        );
        assert_eq!(
            format_go_time(&(base + chrono::Duration::nanoseconds(123_456_789))),
            "2026-03-01T12:30:00.123456789Z"
        );
    }

    #[test]
    fn go_time_roundtrip_accepts_offsets() {
        let parsed = parse_go_time("2026-03-01T12:30:00.5+02:00").unwrap();
        assert_eq!(
            parsed,
            Utc.with_ymd_and_hms(2026, 3, 1, 10, 30, 0).unwrap()
                + chrono::Duration::milliseconds(500)
        );
    }

    #[test]
    fn strict_date_parser_matches_go_layout() {
        assert_eq!(
            parse_date_query("2024-02-29"),
            NaiveDate::from_ymd_opt(2024, 2, 29)
        );
        assert_eq!(parse_date_query("2024-2-9"), None);
        assert_eq!(parse_date_query("2024-13-01"), None);
        assert_eq!(parse_date_query("2024/02/09"), None);
    }

    #[test]
    fn month_boundaries_match_go_add_date() {
        let tz = chrono_tz::America::New_York;
        let start = month_start(tz, 2026, 2);
        let end = month_end(tz, 2026, 2);
        let local_start = start.with_timezone(&tz);
        let local_end = end.with_timezone(&tz);
        assert_eq!(
            (local_start.month(), local_start.day(), local_start.hour()),
            (2, 1, 0)
        );
        assert_eq!(
            (local_end.month(), local_end.day(), local_end.hour()),
            (2, 28, 23)
        );
        assert_eq!(local_end.nanosecond(), 999_999_999);
    }

    #[test]
    fn go_float_serialization_matches_encoding_json() {
        #[derive(serde::Serialize)]
        struct Sample {
            #[serde(serialize_with = "go_f64")]
            value: f64,
        }

        let integer = serde_json::to_string(&Sample { value: 500.0 }).unwrap();
        assert_eq!(integer, r#"{"value":500}"#);
        let zero = serde_json::to_string(&Sample { value: 0.0 }).unwrap();
        assert_eq!(zero, r#"{"value":0}"#);
        let fractional = serde_json::to_string(&Sample { value: 12.5 }).unwrap();
        assert_eq!(fractional, r#"{"value":12.5}"#);
    }

    #[test]
    fn month_names_match_go() {
        assert_eq!(month_name(1), "January");
        assert_eq!(month_name(12), "December");
        assert_eq!(month_name(0), "");
    }
}
