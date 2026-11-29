//! SQLx repository for `time_records`, mirroring
//! `backend/internal/domain/time/repository`.

use sqlx::PgPool;

use super::model::{NewTimeRecord, TimeRecordRange, TimeRecordRow, TimeRecordUpdates};

const INSERT: &str = "INSERT INTO time_records \
     (user_id, category, description, duration_minutes, created_at, updated_at) \
     VALUES ($1,$2,$3,$4,$5,$5) \
     RETURNING id, user_id, category, description, duration_minutes, created_at, updated_at";

const FIND_BY_ID: &str = "SELECT id, user_id, category, description, duration_minutes, \
     created_at, updated_at FROM time_records \
     WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL";

const FIND_BY_USER: &str = "SELECT id, user_id, category, description, duration_minutes, \
     created_at, updated_at FROM time_records \
     WHERE user_id = $1 AND deleted_at IS NULL \
     AND ($2::text IS NULL OR category = $2) \
     AND ($3::timestamptz IS NULL OR created_at >= $3) \
     AND ($4::timestamptz IS NULL OR created_at <= $4) \
     ORDER BY created_at DESC, id DESC";

const FIND_ALL_BY_USER: &str = "SELECT id, user_id, category, description, duration_minutes, \
     created_at, updated_at FROM time_records \
     WHERE user_id = $1 AND deleted_at IS NULL";

const UPDATE: &str = "UPDATE time_records SET \
     category = COALESCE($2::text, category), \
     description = COALESCE($3::text, description), \
     duration_minutes = COALESCE($4::bigint, duration_minutes), \
     updated_at = now() \
     WHERE id = $1 AND deleted_at IS NULL";

const DELETE: &str = "UPDATE time_records SET deleted_at = now() \
     WHERE user_id = $1 AND id = $2 AND deleted_at IS NULL";

#[derive(Debug, thiserror::Error)]
pub enum RepositoryError {
    #[error("time record not found")]
    NotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

#[derive(Clone)]
pub struct TimeRecordRepository {
    db: PgPool,
}

impl TimeRecordRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    pub async fn create(&self, record: &NewTimeRecord) -> Result<TimeRecordRow, RepositoryError> {
        let now = chrono::Utc::now();
        let row = sqlx::query_as::<_, TimeRecordRow>(INSERT)
            .bind(record.user_id)
            .bind(&record.category)
            .bind(&record.description)
            .bind(record.duration_minutes)
            .bind(now)
            .fetch_one(&self.db)
            .await?;
        Ok(row)
    }

    pub async fn find_by_id(
        &self,
        id: i64,
        user_id: i64,
    ) -> Result<TimeRecordRow, RepositoryError> {
        let row = sqlx::query_as::<_, TimeRecordRow>(FIND_BY_ID)
            .bind(id)
            .bind(user_id)
            .fetch_optional(&self.db)
            .await?;
        row.ok_or(RepositoryError::NotFound)
    }

    pub async fn find_by_user_id(
        &self,
        user_id: i64,
        category: &str,
        range: &TimeRecordRange,
    ) -> Result<Vec<TimeRecordRow>, RepositoryError> {
        let category = if category.is_empty() {
            None
        } else {
            Some(category)
        };
        let rows = sqlx::query_as::<_, TimeRecordRow>(FIND_BY_USER)
            .bind(user_id)
            .bind(category)
            .bind(range.start)
            .bind(range.end)
            .fetch_all(&self.db)
            .await?;
        Ok(rows)
    }

    pub async fn update(
        &self,
        id: i64,
        updates: &TimeRecordUpdates,
    ) -> Result<(), RepositoryError> {
        sqlx::query(UPDATE)
            .bind(id)
            .bind(updates.category.as_deref())
            .bind(updates.description.as_deref())
            .bind(updates.duration_minutes)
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

    pub async fn find_all_by_user_id(
        &self,
        user_id: i64,
    ) -> Result<Vec<TimeRecordRow>, RepositoryError> {
        let rows = sqlx::query_as::<_, TimeRecordRow>(FIND_ALL_BY_USER)
            .bind(user_id)
            .fetch_all(&self.db)
            .await?;
        Ok(rows)
    }
}
