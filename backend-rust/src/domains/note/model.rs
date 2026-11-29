//! Note persistence model.
//!
//! Mirrors `backend/internal/domain/note/model/note_model.go`. Timestamps are
//! nullable in the SQL schema, so they are selected as `Option` and mapped to
//! the epoch in the response (GORM always writes them; NULL only appears for
//! rows inserted outside the API).

use chrono::{DateTime, Utc};
use sqlx::postgres::PgRow;
use sqlx::{FromRow, Row};

use super::dto::NoteResponse;

#[derive(Debug, Clone)]
pub struct Note {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    /// `content` is a nullable `text` column; the API treats NULL as `""`.
    pub content: Option<String>,
    pub group_id: Option<i64>,
    pub position: i32,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
}

impl Note {
    pub fn into_response(self) -> NoteResponse {
        NoteResponse {
            created_at: self.created_at.unwrap_or(DateTime::<Utc>::UNIX_EPOCH),
            edited_at: self.updated_at.unwrap_or(DateTime::<Utc>::UNIX_EPOCH),
            title: self.title,
            content: self.content.unwrap_or_default(),
            group_id: self.group_id,
            position: self.position,
            id: self.id,
            user_id: self.user_id,
        }
    }
}

impl FromRow<'_, PgRow> for Note {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            title: row.try_get("title")?,
            content: row.try_get("content")?,
            group_id: row.try_get("group_id")?,
            position: row.try_get("position")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }
}
