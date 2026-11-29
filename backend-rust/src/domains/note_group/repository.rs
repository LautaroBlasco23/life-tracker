//! Note-group SQL repository.
//!
//! Mirrors `backend/internal/domain/note-group/repository/note_group_repository.go`.
//! Deleting a group soft-deletes it and unassigns its notes in one transaction;
//! reordering silently ignores rows the user does not own.

use sqlx::{PgPool, Postgres, Transaction};

use super::dto::NoteGroupPositionItem;
use super::model::NoteGroup;

const GROUP_COLUMNS: &str = "id, user_id, name, position, created_at, updated_at";

#[derive(Clone)]
pub struct NoteGroupRepository {
    pool: PgPool,
}

impl NoteGroupRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn create(&self, user_id: i64, name: &str) -> Result<NoteGroup, sqlx::Error> {
        let sql = format!(
            "INSERT INTO note_groups (user_id, name, created_at, updated_at) \
             VALUES ($1, $2, NOW(), NOW()) RETURNING {GROUP_COLUMNS}"
        );
        sqlx::query_as::<_, NoteGroup>(sqlx::AssertSqlSafe(sql))
            .bind(user_id)
            .bind(name)
            .fetch_one(&self.pool)
            .await
    }

    pub async fn find_by_id(
        &self,
        id: i64,
        user_id: i64,
    ) -> Result<Option<NoteGroup>, sqlx::Error> {
        let sql = format!(
            "SELECT {GROUP_COLUMNS} FROM note_groups \
             WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL"
        );
        sqlx::query_as::<_, NoteGroup>(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
    }

    /// `position ASC, created_at DESC, id DESC` — the explicit position wins,
    /// with the newest group first inside a position.
    pub async fn find_by_user_id(&self, user_id: i64) -> Result<Vec<NoteGroup>, sqlx::Error> {
        let sql = format!(
            "SELECT {GROUP_COLUMNS} FROM note_groups \
             WHERE user_id = $1 AND deleted_at IS NULL \
             ORDER BY position ASC, created_at DESC, id DESC"
        );
        sqlx::query_as::<_, NoteGroup>(sqlx::AssertSqlSafe(sql))
            .bind(user_id)
            .fetch_all(&self.pool)
            .await
    }

    pub async fn update(
        &self,
        id: i64,
        user_id: i64,
        name: &str,
    ) -> Result<Option<NoteGroup>, sqlx::Error> {
        let sql = format!(
            "UPDATE note_groups SET name = $3, updated_at = NOW() \
             WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL RETURNING {GROUP_COLUMNS}"
        );
        sqlx::query_as::<_, NoteGroup>(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .bind(user_id)
            .bind(name)
            .fetch_optional(&self.pool)
            .await
    }

    /// Soft-delete the group and unassign its notes in the same transaction.
    /// Like GORM's raw `Table("notes")` update, this intentionally has no
    /// `deleted_at` filter and does not refresh `notes.updated_at`.
    pub async fn delete(&self, id: i64, user_id: i64) -> Result<u64, sqlx::Error> {
        let mut tx: Transaction<'_, Postgres> = self.pool.begin().await?;
        sqlx::query("UPDATE notes SET group_id = NULL WHERE group_id = $1 AND user_id = $2")
            .bind(id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        let result = sqlx::query(
            "UPDATE note_groups SET deleted_at = NOW() \
             WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL",
        )
        .bind(id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(result.rows_affected())
    }

    /// Apply position changes in a single transaction. Foreign rows are
    /// silently ignored (zero rows updated); GORM also refreshes `updated_at`.
    pub async fn reorder(
        &self,
        user_id: i64,
        items: &[NoteGroupPositionItem],
    ) -> Result<(), sqlx::Error> {
        let mut tx: Transaction<'_, Postgres> = self.pool.begin().await?;
        for item in items {
            sqlx::query(
                "UPDATE note_groups SET position = $3, updated_at = NOW() \
                 WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL",
            )
            .bind(item.id)
            .bind(user_id)
            .bind(item.position)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }
}
