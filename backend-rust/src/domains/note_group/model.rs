//! Note-group persistence model.
//!
//! Mirrors `backend/internal/domain/note-group/model/note_group_model.go`.
//! `position` is exposed only through the response DTO (Go keeps it `json:"-"`).

use chrono::{DateTime, Utc};
use sqlx::postgres::PgRow;
use sqlx::{FromRow, Row};

use super::dto::NoteGroupResponse;

#[derive(Debug, Clone)]
pub struct NoteGroup {
    pub id: i64,
    pub user_id: i64,
    pub name: String,
    pub position: i32,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
}

impl NoteGroup {
    pub fn into_response(self) -> NoteGroupResponse {
        NoteGroupResponse {
            created_at: self.created_at.unwrap_or(DateTime::<Utc>::UNIX_EPOCH),
            edited_at: self.updated_at.unwrap_or(DateTime::<Utc>::UNIX_EPOCH),
            name: self.name,
            position: self.position,
            id: self.id,
            user_id: self.user_id,
        }
    }
}

impl FromRow<'_, PgRow> for NoteGroup {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            name: row.try_get("name")?,
            position: row.try_get("position")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }
}
