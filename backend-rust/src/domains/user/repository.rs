//! PostgreSQL repository for the `users` table, mirroring
//! `backend/internal/domain/user/repository/user_repository.go` (GORM).
//!
//! GORM's default scope hides soft-deleted rows, so every statement filters
//! `deleted_at IS NULL` explicitly. `Updates` also refreshes `updated_at`.

use sqlx::{PgPool, Postgres, QueryBuilder};
use thiserror::Error;

use super::model::UserRow;

#[derive(Debug, Error)]
pub enum RepositoryError {
    #[error("user not found")]
    NotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Values accepted by [`UserRepository::update`]. GORM receives a
/// `map[string]interface{}`; the enum is the typed equivalent and keeps column
/// names static (values stay bound).
#[derive(Debug, Clone, PartialEq)]
pub enum UserUpdate {
    FirstName(String),
    LastName(String),
    ProfilePicUrl(Option<String>),
    ThumbnailUrl(Option<String>),
    Timezone(Option<String>),
    ProfilePrivacyStatus(String),
    OnboardingCompletedAt(chrono::DateTime<chrono::Utc>),
}

/// Fields accepted when creating a user row (GORM `Create`).
#[derive(Debug, Clone, Default)]
pub struct NewUser {
    pub first_name: String,
    pub last_name: String,
    pub profile_pic_url: Option<String>,
    pub thumbnail_url: Option<String>,
    pub timezone: Option<String>,
    pub profile_privacy_status: Option<String>,
}

const USER_COLUMNS: &str = "id, first_name, last_name, profile_pic_url, thumbnail_url, timezone, \
                           profile_privacy_status, onboarding_completed_at, created_at, updated_at";

#[derive(Debug, Clone)]
pub struct UserRepository {
    pool: PgPool,
}

impl UserRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Insert a user. GORM's `Create` performs no domain validation here.
    pub async fn create(&self, user: &NewUser) -> Result<UserRow, RepositoryError> {
        let privacy_status = user
            .profile_privacy_status
            .clone()
            .unwrap_or_else(|| "public".to_string());

        let row = sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(format!(
            "INSERT INTO users (first_name, last_name, profile_pic_url, thumbnail_url, timezone, \
             profile_privacy_status, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, now(), \
             now()) RETURNING {USER_COLUMNS}"
        )))
        .bind(&user.first_name)
        .bind(&user.last_name)
        .bind(&user.profile_pic_url)
        .bind(&user.thumbnail_url)
        .bind(&user.timezone)
        .bind(&privacy_status)
        .fetch_one(&self.pool)
        .await?;

        Ok(row)
    }

    /// `FirstByID` with GORM's soft-delete default scope.
    pub async fn find_by_id(&self, id: i64) -> Result<UserRow, RepositoryError> {
        let row = sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(format!(
            "SELECT {USER_COLUMNS} FROM users WHERE id = $1 AND deleted_at IS NULL ORDER BY id LIMIT 1"
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;

        row.ok_or(RepositoryError::NotFound)
    }

    /// `Model(user).Updates(updates)`: always refreshes `updated_at`; an empty
    /// update set is a no-op.
    pub async fn update(&self, id: i64, updates: &[UserUpdate]) -> Result<(), RepositoryError> {
        if updates.is_empty() {
            return Ok(());
        }

        let mut query = QueryBuilder::<Postgres>::new("UPDATE users SET ");
        let mut separated = query.separated(", ");
        for update in updates {
            match update {
                UserUpdate::FirstName(value) => {
                    separated.push("first_name = ").push_bind_unseparated(value);
                }
                UserUpdate::LastName(value) => {
                    separated.push("last_name = ").push_bind_unseparated(value);
                }
                UserUpdate::ProfilePicUrl(value) => {
                    separated
                        .push("profile_pic_url = ")
                        .push_bind_unseparated(value);
                }
                UserUpdate::ThumbnailUrl(value) => {
                    separated
                        .push("thumbnail_url = ")
                        .push_bind_unseparated(value);
                }
                UserUpdate::Timezone(value) => {
                    separated.push("timezone = ").push_bind_unseparated(value);
                }
                UserUpdate::ProfilePrivacyStatus(value) => {
                    separated
                        .push("profile_privacy_status = ")
                        .push_bind_unseparated(value);
                }
                UserUpdate::OnboardingCompletedAt(value) => {
                    separated
                        .push("onboarding_completed_at = ")
                        .push_bind_unseparated(value);
                }
            }
        }
        separated.push_unseparated(", updated_at = now()");
        separated.push_unseparated(" WHERE id = ");
        separated.push_bind_unseparated(id);
        separated.push_unseparated(" AND deleted_at IS NULL");

        query.build().execute(&self.pool).await?;
        Ok(())
    }

    /// GORM soft delete: sets `deleted_at`; a second delete reports not found.
    pub async fn delete(&self, id: i64) -> Result<(), RepositoryError> {
        let result =
            sqlx::query("UPDATE users SET deleted_at = now() WHERE id = $1 AND deleted_at IS NULL")
                .bind(id)
                .execute(&self.pool)
                .await?;

        if result.rows_affected() == 0 {
            return Err(RepositoryError::NotFound);
        }
        Ok(())
    }

    /// `FindAll` explicitly filters soft-deleted rows, like the Go repository.
    pub async fn find_all(&self) -> Result<Vec<UserRow>, RepositoryError> {
        let rows = sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(format!(
            "SELECT {USER_COLUMNS} FROM users WHERE deleted_at IS NULL ORDER BY id"
        )))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    /// Social follow status used to enrich search results. This is the only
    /// cross-domain read the user service needs; the interface stays inside the
    /// assigned domain modules.
    pub async fn find_follow_status(
        &self,
        follower_id: i64,
        followee_id: i64,
    ) -> Result<Option<String>, RepositoryError> {
        let status = sqlx::query_scalar::<_, String>(
            "SELECT status FROM follows WHERE follower_id = $1 AND followee_id = $2",
        )
        .bind(follower_id)
        .bind(followee_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(status)
    }
}
