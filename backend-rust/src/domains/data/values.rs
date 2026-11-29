//! Cell value codecs, ported from
//! `backend/internal/domain/data/service/values.go`.
//!
//! Encoding always produces a string. Decoding mirrors Go's `strconv` and
//! `time.Parse(time.RFC3339Nano)` semantics closely enough that a workbook
//! exported by either backend imports into the other.

use chrono::{DateTime, NaiveDate, NaiveTime, SecondsFormat, TimeZone, Utc};
use mongodb::bson::oid::ObjectId;

/// Go's zero `time.Time`, rendered as `time.RFC3339Nano` would render it.
pub const GO_ZERO_TIME: &str = "0001-01-01T00:00:00Z";

/// Go's zero `time.Time`.
pub fn zero_time() -> DateTime<Utc> {
    let date = NaiveDate::from_ymd_opt(1, 1, 1).expect("valid year 1");
    let time = NaiveTime::from_hms_opt(0, 0, 0).expect("valid midnight");
    Utc.from_utc_datetime(&date.and_time(time))
}

/// Format like Go's `t.UTC().Format(time.RFC3339Nano)`.
///
/// `RFC3339Nano` drops trailing zeros from the fractional part, so it can
/// emit 1 to 9 fractional digits (`AutoSi` would always pad to 3/6/9).
pub fn format_time(time: &DateTime<Utc>) -> String {
    let base = time.format("%Y-%m-%dT%H:%M:%S");
    let nanos = time.timestamp_subsec_nanos();
    if nanos == 0 {
        format!("{base}Z")
    } else {
        let fraction = format!("{nanos:09}");
        let fraction = fraction.trim_end_matches('0');
        format!("{base}.{fraction}Z")
    }
}

/// Encode a nullable timestamp: `None` becomes an empty cell.
pub fn encode_optional_time(time: Option<&DateTime<Utc>>) -> String {
    time.map(format_time).unwrap_or_default()
}

/// Encode a non-nullable timestamp; a missing value mirrors Go's zero time.
pub fn encode_time_or_zero(time: Option<&DateTime<Utc>>) -> String {
    time.map(format_time)
        .unwrap_or_else(|| GO_ZERO_TIME.to_string())
}

/// Parse RFC3339 / RFC3339Nano. Go accepts any number of fractional digits
/// (truncating beyond nanoseconds) and a comma as the decimal separator, so
/// normalize those before delegating to chrono.
pub fn decode_time(value: &str) -> Result<DateTime<Utc>, String> {
    if let Ok(parsed) = DateTime::parse_from_rfc3339(value) {
        return Ok(parsed.with_timezone(&Utc));
    }
    if let Some(normalized) = normalize_fractional(value)
        && let Ok(parsed) = DateTime::parse_from_rfc3339(&normalized)
    {
        return Ok(parsed.with_timezone(&Utc));
    }
    Err(format!("invalid time {value:?}"))
}

/// Rewrite the fractional seconds so chrono sees a form it understands:
/// a `.` separator and at most nine digits.
fn normalize_fractional(value: &str) -> Option<String> {
    let separator = value.find(['.', ','])?;
    let mut normalized = String::with_capacity(value.len());
    normalized.push_str(&value[..separator]);
    normalized.push('.');

    let rest = &value[separator + 1..];
    let zone_start = rest
        .char_indices()
        .find(|(_, c)| matches!(c, 'Z' | 'z' | '+' | '-'))
        .map(|(index, _)| index)
        .unwrap_or(rest.len());
    let digits = &rest[..zone_start];
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let kept = &digits[..digits.len().min(9)];
    normalized.push_str(kept);
    normalized.push_str(&rest[zone_start..]);
    Some(normalized)
}

/// Format a `DateTime<Utc>` the way calamine would expose an Excel date cell
/// (no timezone in the source, so assume UTC).
pub fn format_naive_datetime(time: &chrono::NaiveDateTime) -> String {
    let utc = Utc.from_utc_datetime(time);
    utc.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// Go's `strconv.FormatBool`.
pub fn encode_bool(value: bool) -> String {
    if value { "true" } else { "false" }.to_string()
}

/// Go's `strconv.ParseBool` accepts these exact spellings.
pub fn decode_bool(value: &str) -> Result<bool, String> {
    match value {
        "1" | "t" | "T" | "TRUE" | "true" | "True" => Ok(true),
        "0" | "f" | "F" | "FALSE" | "false" | "False" => Ok(false),
        _ => Err(format!("invalid boolean {value:?}")),
    }
}

/// Encode an unsigned id.
pub fn encode_uint(value: i64) -> String {
    value.to_string()
}

/// Go's `strconv.ParseUint(s, 10, 64)` then a `uint` cast. The Rust model
/// stores ids as `i64`, so reject values that cannot fit.
pub fn decode_uint(value: &str) -> Result<i64, String> {
    let parsed = value
        .parse::<u64>()
        .map_err(|_| format!("invalid id {value:?}"))?;
    i64::try_from(parsed).map_err(|_| format!("invalid id {value:?}"))
}

/// Encode a signed integer.
pub fn encode_int(value: i64) -> String {
    value.to_string()
}

/// Go's `strconv.Atoi`.
pub fn decode_int(value: &str) -> Result<i64, String> {
    value
        .parse::<i64>()
        .map_err(|_| format!("invalid number {value:?}"))
}

/// Go's `strconv.FormatFloat(f, 'f', -1, 64)`: shortest decimal form without
/// an exponent, and `+Inf`/`-Inf` spellings.
pub fn encode_float(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-Inf".to_string()
        } else {
            "+Inf".to_string()
        };
    }
    value.to_string()
}

/// Go's `strconv.ParseFloat(s, 64)`. Leading/trailing whitespace is rejected
/// (unlike `f64::from_str` after trimming).
pub fn decode_float(value: &str) -> Result<f64, String> {
    if value.trim() != value {
        return Err(format!("invalid number {value:?}"));
    }
    value
        .parse::<f64>()
        .map_err(|_| format!("invalid number {value:?}"))
}

/// Encode an ObjectID as its 24-character lowercase hex form.
pub fn encode_object_id(id: &ObjectId) -> String {
    id.to_hex()
}

/// Go's `primitive.ObjectIDFromHex`.
pub fn decode_object_id(value: &str) -> Result<ObjectId, String> {
    ObjectId::parse_str(value).map_err(|_| format!("invalid id {value:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: i64, nanos: u32) -> DateTime<Utc> {
        DateTime::from_timestamp(seconds, nanos).expect("valid timestamp")
    }

    #[test]
    fn time_format_matches_go_rfc3339nano() {
        assert_eq!(format_time(&at(1_790_000_000, 0)), "2026-09-21T14:13:20Z");
        // Go trims trailing zeros in the nanosecond fraction.
        assert_eq!(
            format_time(&at(1_790_000_000, 100_000_000)),
            "2026-09-21T14:13:20.1Z"
        );
        assert_eq!(
            format_time(&at(1_790_000_000, 123_450_000)),
            "2026-09-21T14:13:20.12345Z"
        );
        assert_eq!(
            format_time(&at(1_790_000_000, 123_456_789)),
            "2026-09-21T14:13:20.123456789Z"
        );
    }

    #[test]
    fn time_round_trips_and_accepts_go_variants() {
        let value = at(1_790_000_000, 123_450_000);
        assert_eq!(decode_time(&format_time(&value)).unwrap(), value);
        assert_eq!(
            decode_time("2026-09-21T14:13:20.123456789123Z").unwrap(),
            at(1_790_000_000, 123_456_789)
        );
        assert_eq!(
            decode_time("2026-09-21T15:13:20.5+01:00").unwrap(),
            at(1_790_000_000, 500_000_000)
        );
        assert_eq!(
            decode_time("2026-09-21T14:13:20,5Z").unwrap(),
            at(1_790_000_000, 500_000_000)
        );
        assert!(decode_time("").is_err());
        assert!(decode_time("not-a-time").is_err());
    }

    #[test]
    fn optional_and_zero_times() {
        assert_eq!(encode_optional_time(None), "");
        assert_eq!(encode_time_or_zero(None), GO_ZERO_TIME);
        assert_eq!(format_time(&zero_time()), GO_ZERO_TIME);
    }

    #[test]
    fn boolean_semantics_match_go_parse_bool() {
        for value in ["1", "t", "T", "TRUE", "true", "True"] {
            assert_eq!(decode_bool(value), Ok(true), "{value}");
        }
        for value in ["0", "f", "F", "FALSE", "false", "False"] {
            assert_eq!(decode_bool(value), Ok(false), "{value}");
        }
        for value in ["", "yes", "2", "truthy"] {
            assert!(decode_bool(value).is_err(), "{value}");
        }
        assert_eq!(encode_bool(true), "true");
        assert_eq!(encode_bool(false), "false");
    }

    #[test]
    fn unsigned_ids_reject_negatives_and_overflow() {
        assert_eq!(decode_uint("42"), Ok(42));
        assert_eq!(decode_uint("+42"), Ok(42));
        assert!(decode_uint("-1").is_err());
        assert!(decode_uint("not-a-number").is_err());
        assert!(decode_uint("18446744073709551616").is_err());
        assert!(decode_uint("18446744073709551615").is_err());
    }

    #[test]
    fn integers_match_atoi() {
        assert_eq!(decode_int("-12"), Ok(-12));
        assert_eq!(decode_int("+12"), Ok(12));
        assert!(decode_int("1.0").is_err());
        assert_eq!(encode_int(-12), "-12");
    }

    #[test]
    fn floats_use_go_formatting() {
        assert_eq!(encode_float(19.99), "19.99");
        assert_eq!(encode_float(1500.0), "1500");
        assert_eq!(encode_float(-0.0), "-0");
        assert_eq!(encode_float(f64::INFINITY), "+Inf");
        assert_eq!(encode_float(f64::NEG_INFINITY), "-Inf");
        assert_eq!(encode_float(f64::NAN), "NaN");
        assert_eq!(decode_float("1e3").unwrap(), 1000.0);
        assert_eq!(decode_float("19.99").unwrap(), 19.99);
        assert!(decode_float(" 1").is_err());
        assert!(decode_float("").is_err());
    }

    #[test]
    fn object_ids_round_trip() {
        let id = ObjectId::parse_str("507f1f77bcf86cd799439011").unwrap();
        assert_eq!(encode_object_id(&id), "507f1f77bcf86cd799439011");
        assert_eq!(decode_object_id("507F1F77BCF86CD799439011"), Ok(id));
        assert!(decode_object_id("not-an-object-id").is_err());
        assert!(decode_object_id("507f1f77bcf86cd79943901").is_err());
        assert_eq!(
            encode_object_id(&ObjectId::from_bytes([0u8; 12])),
            "000000000000000000000000"
        );
    }
}
