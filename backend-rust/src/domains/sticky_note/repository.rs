//! Sticky-note SQL repository.
//!
//! Mirrors `backend/internal/domain/sticky-note/repository/sticky_note_repository.go`.
//! Ownership is part of every query, soft-deleted rows are invisible, and the
//! list order is `created_at DESC, id DESC` (newest first, deterministic ties).

use sqlx::PgPool;

use super::model::StickyNote;

const STICKY_COLUMNS: &str = "id, user_id, title, description, created_at, updated_at";

#[derive(Clone)]
pub struct StickyNoteRepository {
    pool: PgPool,
}

impl StickyNoteRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn create(
        &self,
        user_id: i64,
        title: &str,
        description: &str,
    ) -> Result<StickyNote, sqlx::Error> {
        let sql = format!(
            "INSERT INTO sticky_notes (user_id, title, description, created_at, updated_at) \
             VALUES ($1, $2, $3, NOW(), NOW()) RETURNING {STICKY_COLUMNS}"
        );
        sqlx::query_as::<_, StickyNote>(sqlx::AssertSqlSafe(sql))
            .bind(user_id)
            .bind(title)
            .bind(description)
            .fetch_one(&self.pool)
            .await
    }

    pub async fn find_by_id(
        &self,
        id: i64,
        user_id: i64,
    ) -> Result<Option<StickyNote>, sqlx::Error> {
        let sql = format!(
            "SELECT {STICKY_COLUMNS} FROM sticky_notes \
             WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL"
        );
        sqlx::query_as::<_, StickyNote>(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
    }

    pub async fn find_by_user_id(&self, user_id: i64) -> Result<Vec<StickyNote>, sqlx::Error> {
        let sql = format!(
            "SELECT {STICKY_COLUMNS} FROM sticky_notes \
             WHERE user_id = $1 AND deleted_at IS NULL \
             ORDER BY created_at DESC, id DESC"
        );
        sqlx::query_as::<_, StickyNote>(sqlx::AssertSqlSafe(sql))
            .bind(user_id)
            .fetch_all(&self.pool)
            .await
    }

    /// GORM `Save`: writes every column and refreshes `updated_at`.
    pub async fn update(
        &self,
        id: i64,
        user_id: i64,
        title: &str,
        description: &str,
    ) -> Result<Option<StickyNote>, sqlx::Error> {
        let sql = format!(
            "UPDATE sticky_notes SET title = $3, description = $4, updated_at = NOW() \
             WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL RETURNING {STICKY_COLUMNS}"
        );
        sqlx::query_as::<_, StickyNote>(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .bind(user_id)
            .bind(title)
            .bind(description)
            .fetch_optional(&self.pool)
            .await
    }

    /// Soft delete, returning the number of rows affected.
    pub async fn delete(&self, id: i64, user_id: i64) -> Result<u64, sqlx::Error> {
        let result = sqlx::query(
            "UPDATE sticky_notes SET deleted_at = NOW() \
             WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL",
        )
        .bind(id)
        .bind(user_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }
}
