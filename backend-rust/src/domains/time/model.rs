//! Persistence row for `time_records` and its response mapping.

use chrono::{DateTime, Utc};
use sqlx::{FromRow, Row};

use super::dto::TimeRecordResponse;
use super::support::go_zero_time;

#[derive(Debug, Clone)]
pub struct TimeRecordRow {
    pub id: i64,
    pub user_id: i64,
    pub category: String,
    pub description: Option<String>,
    pub duration_minutes: i64,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
}

impl<'r> FromRow<'r, sqlx::postgres::PgRow> for TimeRecordRow {
    fn from_row(row: &'r sqlx::postgres::PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            category: row.try_get("category")?,
            description: row.try_get("description")?,
            duration_minutes: row.try_get("duration_minutes")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }
}

impl TimeRecordRow {
    pub fn to_response(&self) -> TimeRecordResponse {
        TimeRecordResponse {
            created_at: self.created_at.unwrap_or_else(go_zero_time),
            updated_at: self.updated_at.unwrap_or_else(go_zero_time),
            category: self.category.clone(),
            description: self.description.clone().unwrap_or_default(),
            id: self.id,
            duration_minutes: self.duration_minutes,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewTimeRecord {
    pub user_id: i64,
    pub category: String,
    pub description: String,
    pub duration_minutes: i64,
}

#[derive(Debug, Clone, Default)]
pub struct TimeRecordUpdates {
    pub category: Option<String>,
    pub description: Option<String>,
    pub duration_minutes: Option<i64>,
}

impl TimeRecordUpdates {
    pub fn is_empty(&self) -> bool {
        self.category.is_none() && self.description.is_none() && self.duration_minutes.is_none()
    }
}

/// UTC range applied to `created_at` (inclusive on both ends like Go).
#[derive(Debug, Clone, Default)]
pub struct TimeRecordRange {
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
}
