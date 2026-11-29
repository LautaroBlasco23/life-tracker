//! Sticky-note persistence model.
//!
//! Mirrors `backend/internal/domain/sticky-note/model/sticky_note_model.go`.
//! `updated_at` is exposed as `editedAt` in the response.

use chrono::{DateTime, Utc};
use sqlx::postgres::PgRow;
use sqlx::{FromRow, Row};

use super::dto::StickyNoteResponse;

#[derive(Debug, Clone)]
pub struct StickyNote {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub description: String,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
}

impl StickyNote {
    pub fn into_response(self) -> StickyNoteResponse {
        StickyNoteResponse {
            created_at: self.created_at.unwrap_or(DateTime::<Utc>::UNIX_EPOCH),
            edited_at: self.updated_at.unwrap_or(DateTime::<Utc>::UNIX_EPOCH),
            title: self.title,
            description: self.description,
            id: self.id,
            user_id: self.user_id,
        }
    }
}

impl FromRow<'_, PgRow> for StickyNote {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            title: row.try_get("title")?,
            description: row.try_get("description")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }
}
