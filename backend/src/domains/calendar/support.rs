//! Small helpers shared by the calendar modules.

use chrono::{DateTime, NaiveDate, Utc};

/// Go's zero `time.Time` (0001-01-01T00:00:00Z). GORM scans a SQL NULL into
/// this value instead of failing, so the port reproduces it for nullable
/// timestamp columns.
pub fn go_zero_time() -> DateTime<Utc> {
    DateTime::from_naive_utc_and_offset(
        NaiveDate::from_ymd_opt(1, 1, 1)
            .expect("year 1 is valid")
            .and_hms_opt(0, 0, 0)
            .expect("midnight is valid"),
        Utc,
    )
}

/// Parse a path id the way Go's `strconv.ParseUint(raw, 10, 32)` does:
/// decimal ASCII digits only, no sign, at most `u32::MAX`.
pub fn parse_uint32(raw: &str) -> Option<u32> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u32>().ok()
}
