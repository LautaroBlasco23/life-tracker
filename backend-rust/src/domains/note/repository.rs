//! Note SQL repository.
//!
//! Mirrors `backend/internal/domain/note/repository/note_repository.go`.
//! Ownership is always part of the `WHERE` clause, soft-deleted rows are
//! invisible everywhere, and the list ordering is
//! `position ASC, updated_at DESC, id DESC`.

use sqlx::{PgPool, Postgres, Transaction};

use super::dto::NotePositionItem;
use super::model::Note;

const NOTE_COLUMNS: &str = "id, user_id, title, COALESCE(content, '') AS content, group_id, position, created_at, updated_at";

#[derive(Clone)]
pub struct NoteRepository {
    pool: PgPool,
}

impl NoteRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Insert a note, letting the database default `group_id`/`position` and
    /// refreshing the timestamps exactly like GORM's create callback.
    pub async fn create(
        &self,
        user_id: i64,
        title: &str,
        content: &str,
    ) -> Result<Note, sqlx::Error> {
        let sql = format!(
            "INSERT INTO notes (user_id, title, content, created_at, updated_at) \
             VALUES ($1, $2, $3, NOW(), NOW()) RETURNING {NOTE_COLUMNS}"
        );
        sqlx::query_as::<_, Note>(sqlx::AssertSqlSafe(sql))
            .bind(user_id)
            .bind(title)
            .bind(content)
            .fetch_one(&self.pool)
            .await
    }

    pub async fn find_by_id(&self, id: i64, user_id: i64) -> Result<Option<Note>, sqlx::Error> {
        let sql = format!(
            "SELECT {NOTE_COLUMNS} FROM notes \
             WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL"
        );
        sqlx::query_as::<_, Note>(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
    }

    /// List a user's notes, optionally filtered by a case-insensitive `ILIKE`
    /// match on title **or** content (PostgreSQL semantics, wildcards in the
    /// query are not escaped — same as Go).
    pub async fn find_by_user_id(
        &self,
        user_id: i64,
        query: Option<&str>,
    ) -> Result<Vec<Note>, sqlx::Error> {
        let mut sql =
            format!("SELECT {NOTE_COLUMNS} FROM notes WHERE user_id = $1 AND deleted_at IS NULL");
        let has_filter = query.is_some_and(|q| !q.is_empty());
        if has_filter {
            sql.push_str(" AND (title ILIKE $2 OR COALESCE(content, '') ILIKE $2)");
        }
        sql.push_str(" ORDER BY position ASC, updated_at DESC, id DESC");

        let mut request = sqlx::query_as::<_, Note>(sqlx::AssertSqlSafe(sql)).bind(user_id);
        if let Some(q) = query.filter(|q| !q.is_empty()) {
            request = request.bind(format!("%{q}%"));
        }
        request.fetch_all(&self.pool).await
    }

    /// Persist a full row, refreshing `updated_at` (GORM `Save`).
    pub async fn update(
        &self,
        id: i64,
        user_id: i64,
        title: &str,
        content: &str,
    ) -> Result<Option<Note>, sqlx::Error> {
        let sql = format!(
            "UPDATE notes SET title = $3, content = $4, updated_at = NOW() \
             WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL RETURNING {NOTE_COLUMNS}"
        );
        sqlx::query_as::<_, Note>(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .bind(user_id)
            .bind(title)
            .bind(content)
            .fetch_optional(&self.pool)
            .await
    }

    /// Soft delete (`gorm.DeletedAt`), returning the number of rows affected.
    pub async fn delete(&self, id: i64, user_id: i64) -> Result<u64, sqlx::Error> {
        let result = sqlx::query(
            "UPDATE notes SET deleted_at = NOW() \
             WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL",
        )
        .bind(id)
        .bind(user_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }

    /// Deduplicated group IDs owned by `user_id` that exist (and are not
    /// soft-deleted). Mirrors `ValidateGroupIDs`, including the duplicate
    /// tolerance required by the reindex-a-whole-section reorder payload.
    pub async fn validate_group_ids(
        &self,
        user_id: i64,
        group_ids: &[i64],
    ) -> Result<bool, sqlx::Error> {
        let unique = dedupe(group_ids);
        if unique.is_empty() {
            return Ok(true);
        }

        let found: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM note_groups \
             WHERE user_id = $1 AND id = ANY($2::bigint[]) AND deleted_at IS NULL",
        )
        .bind(user_id)
        .bind(&unique)
        .fetch_all(&self.pool)
        .await?;

        Ok(found.len() == unique.len())
    }

    /// Apply position + group assignment changes in a single transaction.
    /// Rows not owned by `user_id` are silently ignored, matching GORM's
    /// zero-rows-updated behavior. GORM also refreshes `updated_at` for map
    /// updates, so the SQL does too.
    pub async fn reorder(
        &self,
        user_id: i64,
        items: &[NotePositionItem],
    ) -> Result<(), sqlx::Error> {
        let mut tx: Transaction<'_, Postgres> = self.pool.begin().await?;
        for item in items {
            sqlx::query(
                "UPDATE notes SET position = $3, group_id = $4, updated_at = NOW() \
                 WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL",
            )
            .bind(item.id)
            .bind(user_id)
            .bind(item.position)
            .bind(item.group_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }
}

fn dedupe(values: &[i64]) -> Vec<i64> {
    let mut unique = Vec::with_capacity(values.len());
    for &value in values {
        if !unique.contains(&value) {
            unique.push(value);
        }
    }
    unique
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedupe_preserves_first_seen_order() {
        assert_eq!(dedupe(&[3, 1, 3, 2, 1]), vec![3, 1, 2]);
        assert_eq!(dedupe(&[]), Vec::<i64>::new());
    }
}
