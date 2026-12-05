//! Persistence row for `reminders` and its response mapping.

use chrono::{DateTime, Utc};
use sqlx::{FromRow, Row};

use super::dto::ReminderResponse;
use super::support::go_zero_time;

#[derive(Debug, Clone)]
pub struct ReminderRow {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub description: Option<String>,
    pub due_at: Option<DateTime<Utc>>,
    pub active_from: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub privacy_status: String,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
}

impl<'r> FromRow<'r, sqlx::postgres::PgRow> for ReminderRow {
    fn from_row(row: &'r sqlx::postgres::PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            title: row.try_get("title")?,
            description: row.try_get("description")?,
            due_at: row.try_get("due_at")?,
            active_from: row.try_get("active_from")?,
            completed_at: row.try_get("completed_at")?,
            privacy_status: row.try_get("privacy_status")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }
}

impl ReminderRow {
    pub fn to_response(&self) -> ReminderResponse {
        ReminderResponse {
            id: self.id,
            user_id: self.user_id,
            title: self.title.clone(),
            description: self.description.clone().unwrap_or_default(),
            due_at: self.due_at.unwrap_or_else(go_zero_time),
            active_from: self.active_from,
            completed_at: self.completed_at,
            privacy_status: self.privacy_status.clone(),
            created_at: self.created_at.unwrap_or_else(go_zero_time),
            updated_at: self.updated_at.unwrap_or_else(go_zero_time),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewReminder {
    pub user_id: i64,
    pub title: String,
    pub description: String,
    pub due_at: DateTime<Utc>,
    pub active_from: Option<DateTime<Utc>>,
    pub privacy_status: String,
}

/// Fields a partial update may change. `completed_at` is a double option:
/// `None` leaves it alone, `Some(None)` writes SQL NULL (revert completion).
#[derive(Debug, Clone, Default)]
pub struct ReminderUpdates {
    pub title: Option<String>,
    pub description: Option<String>,
    pub due_at: Option<DateTime<Utc>>,
    pub active_from: Option<DateTime<Utc>>,
    pub privacy_status: Option<String>,
    pub completed_at: Option<Option<DateTime<Utc>>>,
}

impl ReminderUpdates {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.description.is_none()
            && self.due_at.is_none()
            && self.active_from.is_none()
            && self.privacy_status.is_none()
            && self.completed_at.is_none()
    }
}
