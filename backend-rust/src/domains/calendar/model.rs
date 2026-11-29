//! Persistence row for `calendar_events` and its response mapping.
//!
//! Mirrors `backend/internal/domain/calendar/model.CalendarEvent` plus GORM's
//! default soft-delete scope (`deleted_at IS NULL`). Timestamps are decoded as
//! `Option` because the SQL columns are nullable (GORM scans NULL into the
//! zero `time.Time`, which is what [`crate::domains::calendar::support`]
//! reproduces).

use chrono::{DateTime, Utc};
use sqlx::{FromRow, Row};

use super::dto::CalendarEventResponse;
use super::support::go_zero_time;

#[derive(Debug, Clone)]
pub struct CalendarEventRow {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub description: Option<String>,
    pub category: String,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub series_id: Option<String>,
    pub occurrence_index: Option<i32>,
    pub recurrence_rule: Option<String>,
    pub recurrence_until: Option<DateTime<Utc>>,
    pub recurrence_interval: Option<i32>,
    pub recurrence_weekdays: Option<String>,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
}

impl<'r> FromRow<'r, sqlx::postgres::PgRow> for CalendarEventRow {
    fn from_row(row: &'r sqlx::postgres::PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            title: row.try_get("title")?,
            description: row.try_get("description")?,
            category: row.try_get("category")?,
            start_at: row.try_get("start_at")?,
            end_at: row.try_get("end_at")?,
            series_id: row.try_get("series_id")?,
            occurrence_index: row.try_get("occurrence_index")?,
            recurrence_rule: row.try_get("recurrence_rule")?,
            recurrence_until: row.try_get("recurrence_until")?,
            recurrence_interval: row.try_get("recurrence_interval")?,
            recurrence_weekdays: row.try_get("recurrence_weekdays")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }
}

impl CalendarEventRow {
    pub fn to_response(&self) -> CalendarEventResponse {
        CalendarEventResponse {
            created_at: self.created_at.unwrap_or_else(go_zero_time),
            updated_at: self.updated_at.unwrap_or_else(go_zero_time),
            title: self.title.clone(),
            description: self.description.clone().unwrap_or_default(),
            category: self.category.clone(),
            start_at: self.start_at,
            end_at: self.end_at,
            id: self.id,
            series_id: self.series_id.clone(),
            occurrence_index: self.occurrence_index,
            recurrence_rule: self.recurrence_rule.clone(),
            recurrence_until: self.recurrence_until,
            recurrence_interval: self.recurrence_interval,
            recurrence_weekdays: self.recurrence_weekdays.clone(),
        }
    }
}

/// Values for an INSERT. Series columns stay `None` for one-off events.
#[derive(Debug, Clone)]
pub struct NewCalendarEvent {
    pub user_id: i64,
    pub title: String,
    pub description: String,
    pub category: String,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub series_id: Option<String>,
    pub occurrence_index: Option<i32>,
    pub recurrence_rule: Option<String>,
    pub recurrence_until: Option<DateTime<Utc>>,
    pub recurrence_interval: Option<i32>,
    pub recurrence_weekdays: Option<String>,
}

/// Fields a partial update may change. `None` leaves the column untouched,
/// matching GORM's map-based `Updates`.
#[derive(Debug, Clone, Default)]
pub struct CalendarEventUpdates {
    pub title: Option<String>,
    pub description: Option<String>,
    pub category: Option<String>,
    pub start_at: Option<DateTime<Utc>>,
    pub end_at: Option<DateTime<Utc>>,
}

impl CalendarEventUpdates {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.description.is_none()
            && self.category.is_none()
            && self.start_at.is_none()
            && self.end_at.is_none()
    }
}

/// Range filter selecting events that overlap `[from, to)`.
#[derive(Debug, Clone, Default)]
pub struct CalendarEventFilter {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
}
