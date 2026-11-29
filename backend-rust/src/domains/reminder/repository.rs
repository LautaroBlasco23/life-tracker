//! SQLx repository for `reminders`, mirroring
//! `backend/internal/domain/reminder/repository`.

use sqlx::PgPool;

use super::model::{NewReminder, ReminderRow, ReminderUpdates};

const INSERT: &str = "INSERT INTO reminders \
     (user_id, title, description, due_at, active_from, completed_at, privacy_status, \
     created_at, updated_at) \
     VALUES ($1,$2,$3,$4,$5,NULL,$6,$7,$7) \
     RETURNING id, user_id, title, description, due_at, active_from, completed_at, \
     privacy_status, created_at, updated_at";

const FIND_BY_ID: &str = "SELECT id, user_id, title, description, due_at, active_from, \
     completed_at, privacy_status, created_at, updated_at FROM reminders \
     WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL";

const FIND_BY_USER: &str = "SELECT id, user_id, title, description, due_at, active_from, \
     completed_at, privacy_status, created_at, updated_at FROM reminders \
     WHERE user_id = $1 AND deleted_at IS NULL ORDER BY id ASC";

const UPDATE: &str = "UPDATE reminders SET \
     title = COALESCE($2::text, title), \
     description = COALESCE($3::text, description), \
     due_at = COALESCE($4::timestamptz, due_at), \
     active_from = COALESCE($5::timestamptz, active_from), \
     privacy_status = COALESCE($6::text, privacy_status), \
     completed_at = CASE WHEN $7 THEN $8::timestamptz ELSE completed_at END, \
     updated_at = now() \
     WHERE id = $1 AND deleted_at IS NULL";

const DELETE: &str = "UPDATE reminders SET deleted_at = now() \
     WHERE user_id = $1 AND id = $2 AND deleted_at IS NULL";

#[derive(Debug, thiserror::Error)]
pub enum RepositoryError {
    #[error("reminder not found")]
    NotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

#[derive(Clone)]
pub struct ReminderRepository {
    db: PgPool,
}

impl ReminderRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    pub async fn create(&self, reminder: &NewReminder) -> Result<ReminderRow, RepositoryError> {
        let now = chrono::Utc::now();
        let row = sqlx::query_as::<_, ReminderRow>(INSERT)
            .bind(reminder.user_id)
            .bind(&reminder.title)
            .bind(&reminder.description)
            .bind(reminder.due_at)
            .bind(reminder.active_from)
            .bind(&reminder.privacy_status)
            .bind(now)
            .fetch_one(&self.db)
            .await?;
        Ok(row)
    }

    pub async fn find_by_id(&self, id: i64, user_id: i64) -> Result<ReminderRow, RepositoryError> {
        let row = sqlx::query_as::<_, ReminderRow>(FIND_BY_ID)
            .bind(id)
            .bind(user_id)
            .fetch_optional(&self.db)
            .await?;
        row.ok_or(RepositoryError::NotFound)
    }

    pub async fn find_by_user_id(&self, user_id: i64) -> Result<Vec<ReminderRow>, RepositoryError> {
        let rows = sqlx::query_as::<_, ReminderRow>(FIND_BY_USER)
            .bind(user_id)
            .fetch_all(&self.db)
            .await?;
        Ok(rows)
    }

    pub async fn update(&self, id: i64, updates: &ReminderUpdates) -> Result<(), RepositoryError> {
        let (set_completed, completed_at) = match updates.completed_at {
            Some(value) => (true, value),
            None => (false, None),
        };
        sqlx::query(UPDATE)
            .bind(id)
            .bind(updates.title.as_deref())
            .bind(updates.description.as_deref())
            .bind(updates.due_at)
            .bind(updates.active_from)
            .bind(updates.privacy_status.as_deref())
            .bind(set_completed)
            .bind(completed_at)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    pub async fn delete(&self, id: i64, user_id: i64) -> Result<(), RepositoryError> {
        let result = sqlx::query(DELETE)
            .bind(user_id)
            .bind(id)
            .execute(&self.db)
            .await?;
        if result.rows_affected() == 0 {
            return Err(RepositoryError::NotFound);
        }
        Ok(())
    }
}
