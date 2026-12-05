//! Small helpers shared by the reminder modules.

use chrono::{DateTime, NaiveDate, Utc};

/// Go's zero `time.Time` for nullable timestamp scans.
pub fn go_zero_time() -> DateTime<Utc> {
    DateTime::from_naive_utc_and_offset(
        NaiveDate::from_ymd_opt(1, 1, 1)
            .expect("year 1 is valid")
            .and_hms_opt(0, 0, 0)
            .expect("midnight is valid"),
        Utc,
    )
}

/// Parse a path id like Go's `strconv.ParseUint(raw, 10, 32)`.
pub fn parse_uint32(raw: &str) -> Option<u32> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u32>().ok()
}
