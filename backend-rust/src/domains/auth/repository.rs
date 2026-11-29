//! PostgreSQL repositories for `auths`, `refresh_tokens` and the minimal
//! user-operations the auth service needs.
//!
//! Mirrors `backend/internal/domain/auth/repository/auth_repository.go`.
//! GORM's soft-delete default scope is applied explicitly in every query.

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use thiserror::Error;

use crate::domains::user::model::UserRow;

use super::model::{AuthRow, RefreshTokenRow};

#[derive(Debug, Error)]
pub enum RepositoryError {
    #[error("auth not found")]
    AuthNotFound,
    #[error("user not found")]
    UserNotFound,
    #[error("{0}")]
    Validation(&'static str),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

const AUTH_COLUMNS: &str = "id, user_id, email, username, password_hash, created_at, updated_at";

#[derive(Debug, Clone)]
pub struct AuthRepository {
    pool: PgPool,
}

impl AuthRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn find_by_email(&self, email: &str) -> Result<AuthRow, RepositoryError> {
        let row = sqlx::query_as::<_, AuthRow>(sqlx::AssertSqlSafe(format!(
            "SELECT {AUTH_COLUMNS} FROM auths WHERE email = $1 AND deleted_at IS NULL ORDER BY id LIMIT 1"
        )))
        .bind(email)
        .fetch_optional(&self.pool)
        .await?;
        row.ok_or(RepositoryError::AuthNotFound)
    }

    pub async fn find_by_username(&self, username: &str) -> Result<AuthRow, RepositoryError> {
        let row = sqlx::query_as::<_, AuthRow>(sqlx::AssertSqlSafe(format!(
            "SELECT {AUTH_COLUMNS} FROM auths WHERE LOWER(username) = LOWER($1) AND deleted_at IS NULL \
             ORDER BY id LIMIT 1"
        )))
        .bind(username)
        .fetch_optional(&self.pool)
        .await?;
        row.ok_or(RepositoryError::AuthNotFound)
    }

    pub async fn find_by_user_id(&self, user_id: i64) -> Result<AuthRow, RepositoryError> {
        let row = sqlx::query_as::<_, AuthRow>(sqlx::AssertSqlSafe(format!(
            "SELECT {AUTH_COLUMNS} FROM auths WHERE user_id = $1 AND deleted_at IS NULL ORDER BY id LIMIT 1"
        )))
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        row.ok_or(RepositoryError::AuthNotFound)
    }

    pub async fn create(&self, auth: &NewAuth) -> Result<AuthRow, RepositoryError> {
        let row = sqlx::query_as::<_, AuthRow>(sqlx::AssertSqlSafe(format!(
            "INSERT INTO auths (user_id, email, username, password_hash, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, now(), now()) RETURNING {AUTH_COLUMNS}"
        )))
        .bind(auth.user_id)
        .bind(&auth.email)
        .bind(&auth.username)
        .bind(&auth.password_hash)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn email_exists(&self, email: &str) -> Result<bool, RepositoryError> {
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM auths WHERE email = $1 AND deleted_at IS NULL)",
        )
        .bind(email)
        .fetch_one(&self.pool)
        .await?;
        Ok(exists)
    }

    pub async fn username_exists(&self, username: &str) -> Result<bool, RepositoryError> {
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM auths WHERE LOWER(username) = LOWER($1) AND deleted_at IS NULL)",
        )
        .bind(username)
        .fetch_one(&self.pool)
        .await?;
        Ok(exists)
    }

    /// `username ILIKE prefix%`, excluding the viewer when non-zero.
    pub async fn search_by_username_prefix(
        &self,
        prefix: &str,
        exclude_user_id: i64,
        limit: i64,
    ) -> Result<Vec<AuthRow>, RepositoryError> {
        let limit = if limit <= 0 { 25 } else { limit };
        let pattern = format!("{prefix}%");

        let rows = if exclude_user_id != 0 {
            sqlx::query_as::<_, AuthRow>(sqlx::AssertSqlSafe(format!(
                "SELECT {AUTH_COLUMNS} FROM auths WHERE username ILIKE $1 AND user_id <> $2 AND \
                 deleted_at IS NULL ORDER BY id LIMIT $3"
            )))
            .bind(&pattern)
            .bind(exclude_user_id)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, AuthRow>(sqlx::AssertSqlSafe(format!(
                "SELECT {AUTH_COLUMNS} FROM auths WHERE username ILIKE $1 AND deleted_at IS NULL \
                 ORDER BY id LIMIT $2"
            )))
            .bind(&pattern)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        };
        Ok(rows)
    }

    pub async fn update_password(
        &self,
        user_id: i64,
        password_hash: &str,
    ) -> Result<(), RepositoryError> {
        self.update_column(user_id, "password_hash", password_hash)
            .await
    }

    pub async fn update_email(&self, user_id: i64, email: &str) -> Result<(), RepositoryError> {
        self.update_column(user_id, "email", email).await
    }

    pub async fn update_username(
        &self,
        user_id: i64,
        username: &str,
    ) -> Result<(), RepositoryError> {
        self.update_column(user_id, "username", username).await
    }

    async fn update_column(
        &self,
        user_id: i64,
        column: &'static str,
        value: &str,
    ) -> Result<(), RepositoryError> {
        // `column` is a static identifier from this module; the value is bound.
        let result = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE auths SET {column} = $1, updated_at = now() WHERE user_id = $2 AND deleted_at IS NULL"
        )))
        .bind(value)
        .bind(user_id)
        .execute(&self.pool)
        .await?;

        if result.rows_affected() == 0 {
            return Err(RepositoryError::AuthNotFound);
        }
        Ok(())
    }

    pub async fn create_refresh_token(
        &self,
        user_id: i64,
        token_hash: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<RefreshTokenRow, RepositoryError> {
        let row = sqlx::query_as::<_, RefreshTokenRow>(
            "INSERT INTO refresh_tokens (user_id, token_hash, expires_at, created_at) \
             VALUES ($1, $2, $3, now()) RETURNING id, user_id, token_hash, expires_at, revoked_at, created_at",
        )
        .bind(user_id)
        .bind(token_hash)
        .bind(expires_at)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    /// Valid while unrevoked and not expired; otherwise `AuthNotFound`.
    pub async fn find_valid_refresh_token(
        &self,
        token_hash: &str,
    ) -> Result<RefreshTokenRow, RepositoryError> {
        let row = sqlx::query_as::<_, RefreshTokenRow>(
            "SELECT id, user_id, token_hash, expires_at, revoked_at, created_at FROM refresh_tokens \
             WHERE token_hash = $1 AND revoked_at IS NULL AND expires_at > now() ORDER BY id LIMIT 1",
        )
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await?;
        row.ok_or(RepositoryError::AuthNotFound)
    }

    pub async fn revoke_refresh_token(&self, token_hash: &str) -> Result<(), RepositoryError> {
        let result = sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = now() WHERE token_hash = $1 AND revoked_at IS NULL",
        )
        .bind(token_hash)
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 0 {
            return Err(RepositoryError::AuthNotFound);
        }
        Ok(())
    }

    pub async fn revoke_all_refresh_tokens(&self, user_id: i64) -> Result<(), RepositoryError> {
        sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL",
        )
        .bind(user_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

/// Input for [`AuthRepository::create`].
#[derive(Debug, Clone)]
pub struct NewAuth {
    pub user_id: i64,
    pub email: String,
    pub username: String,
    pub password_hash: String,
}

const USER_COLUMNS: &str = "id, first_name, last_name, profile_pic_url, thumbnail_url, timezone, \
                           profile_privacy_status, onboarding_completed_at, created_at, updated_at";

/// Minimal user repository used by registration (`auth` owns its own
/// interface, exactly like the Go auth repository package).
#[derive(Debug, Clone)]
pub struct AuthUserRepository {
    pool: PgPool,
}

impl AuthUserRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Mirrors the Go repository validation: first and last name are required.
    pub async fn create(
        &self,
        first_name: &str,
        last_name: &str,
    ) -> Result<UserRow, RepositoryError> {
        if first_name.is_empty() {
            return Err(RepositoryError::Validation("first name is required"));
        }
        if last_name.is_empty() {
            return Err(RepositoryError::Validation("last name is required"));
        }

        let row = sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(format!(
            "INSERT INTO users (first_name, last_name, profile_privacy_status, created_at, updated_at) \
             VALUES ($1, $2, 'public', now(), now()) RETURNING {USER_COLUMNS}"
        )))
        .bind(first_name)
        .bind(last_name)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn find_by_id(&self, id: i64) -> Result<UserRow, RepositoryError> {
        let row = sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(format!(
            "SELECT {USER_COLUMNS} FROM users WHERE id = $1 AND deleted_at IS NULL ORDER BY id LIMIT 1"
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        row.ok_or(RepositoryError::UserNotFound)
    }
}
