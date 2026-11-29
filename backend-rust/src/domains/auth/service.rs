//! Auth business logic, mirroring
//! `backend/internal/domain/auth/service/auth_service.go`.
//!
//! Behavior preserved from Go: bcrypt cost 12, HS256 access/refresh pairs via
//! the shared foundation helpers, server-side SHA-256 refresh-token store,
//! rotation on refresh, and revoke-all on password/email changes.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bcrypt::{DEFAULT_COST, hash, verify};
use chrono::{Duration as ChronoDuration, Utc};
use regex::Regex;
use sha2::{Digest, Sha256};
use sqlx::PgPool;

use crate::auth::{AuthConfig, TokenPair, decode_claims, issue_token_pair};
use crate::config::Config;
use crate::infrastructure::AppMetrics;

use super::dto::{
    LoginRequest, RegisterRequest, TokenResponse, UpdateEmailRequest, UpdatePasswordRequest,
};
use super::repository::{AuthRepository, AuthUserRepository, NewAuth, RepositoryError};

/// Cost 12 balances login latency (~250ms) against GPU cracking speed.
const BCRYPT_COST: u32 = 12;

fn username_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"^[a-z0-9_]{3,30}$").expect("valid username regex"))
}

/// Register/update username format check (lowercase applied first).
pub fn validate_username_format(username: &str) -> Result<(), String> {
    if username_pattern().is_match(&username.to_lowercase()) {
        Ok(())
    } else {
        Err("username must be 3-30 characters: lowercase letters, digits, underscores only".into())
    }
}

/// SHA-256 hex digest used as the stored refresh-token representation.
pub fn hash_token(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    hex::encode(hasher.finalize())
}

#[derive(Debug, Clone)]
pub struct AuthService {
    auth_repo: AuthRepository,
    user_repo: AuthUserRepository,
    auth: AuthConfig,
    access_ttl: Result<Duration, String>,
    refresh_ttl: Result<Duration, String>,
    metrics: Arc<AppMetrics>,
}

impl AuthService {
    pub fn new(pool: PgPool, auth: AuthConfig, config: &Config, metrics: Arc<AppMetrics>) -> Self {
        Self {
            auth_repo: AuthRepository::new(pool.clone()),
            user_repo: AuthUserRepository::new(pool),
            auth,
            access_ttl: config.access_token_ttl().map_err(|err| err.to_string()),
            refresh_ttl: config.refresh_token_ttl().map_err(|err| err.to_string()),
            metrics,
        }
    }

    /// Register a user and return `(tokens, userId)`.
    pub async fn register(&self, req: &RegisterRequest) -> Result<(TokenResponse, i64), String> {
        validate_username_format(&req.username)?;

        let email_exists = self
            .auth_repo
            .email_exists(&req.email)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "register: email exists check failed");
                self.metrics.record_auth_attempt("failure");
                "registration failed".to_string()
            })?;
        if email_exists {
            self.metrics.record_auth_attempt("failure");
            return Err("user already exists".into());
        }

        let username_exists = self
            .auth_repo
            .username_exists(&req.username)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "register: username exists check failed");
                "registration failed".to_string()
            })?;
        if username_exists {
            return Err("username already taken".into());
        }

        let password_hash = hash(&req.password, BCRYPT_COST).map_err(|err| err.to_string())?;

        let user = self
            .user_repo
            .create(&req.first_name, &req.last_name)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "register: user create failed");
                "registration failed".to_string()
            })?;

        let auth = NewAuth {
            user_id: user.id,
            email: req.email.clone(),
            username: req.username.to_lowercase(),
            password_hash,
        };
        self.auth_repo.create(&auth).await.map_err(|err| {
            tracing::error!(error = %err, "register: auth create failed");
            "registration failed".to_string()
        })?;

        self.metrics.record_user_registration();

        tracing::info!(user_id = user.id, username = %auth.username, "user registered");

        let tokens = self.generate_tokens(user.id, &req.email).await?;
        Ok((tokens, user.id))
    }

    /// Login by email when the identifier contains `@`, otherwise username.
    pub async fn login(&self, req: &LoginRequest) -> Result<(TokenResponse, i64), String> {
        let auth = if req.identifier.contains('@') {
            self.auth_repo.find_by_email(&req.identifier).await
        } else {
            self.auth_repo
                .find_by_username(&req.identifier.to_lowercase())
                .await
        };

        let auth = match auth {
            Ok(auth) => auth,
            Err(RepositoryError::AuthNotFound) => {
                self.metrics.record_auth_attempt("failure");
                return Err("invalid credentials".into());
            }
            Err(err) => {
                tracing::error!(error = %err, "login: lookup failed");
                return Err("login failed".into());
            }
        };

        if !verify(&req.password, &auth.password_hash).unwrap_or(false) {
            self.metrics.record_auth_attempt("failure");
            return Err("invalid credentials".into());
        }

        self.metrics.record_auth_attempt("success");

        let tokens = self.generate_tokens(auth.user_id, &auth.email).await?;
        Ok((tokens, auth.user_id))
    }

    /// Validate, rotate (revoke old, issue new pair) a refresh token.
    pub async fn refresh_token(&self, refresh_token: &str) -> Result<TokenResponse, String> {
        let claims = decode_claims(&self.auth, refresh_token)
            .map_err(|_| "invalid refresh token".to_string())?;

        if claims.token_type != "refresh" {
            return Err("invalid token type".into());
        }

        if self
            .auth_repo
            .find_valid_refresh_token(&hash_token(refresh_token))
            .await
            .is_err()
        {
            return Err("invalid refresh token".into());
        }

        self.metrics.record_token_refresh();

        if self
            .auth_repo
            .revoke_refresh_token(&hash_token(refresh_token))
            .await
            .is_err()
        {
            return Err("invalid refresh token".into());
        }

        self.generate_tokens(claims.user_id, &claims.email).await
    }

    /// Revoke the presented refresh token, or every session when none is
    /// presented (best-effort: a missing token is not an error).
    pub async fn logout(&self, refresh_token: Option<&str>, user_id: i64) -> Result<(), String> {
        if let Some(token) = refresh_token.filter(|value| !value.is_empty()) {
            if let Err(err) = self
                .auth_repo
                .revoke_refresh_token(&hash_token(token))
                .await
            {
                tracing::warn!(error = %err, "logout: could not revoke refresh token");
            }
            return Ok(());
        }
        self.auth_repo
            .revoke_all_refresh_tokens(user_id)
            .await
            .map_err(|err| err.to_string())
    }

    pub async fn update_password(
        &self,
        user_id: i64,
        req: &UpdatePasswordRequest,
    ) -> Result<TokenResponse, String> {
        let auth = self
            .auth_repo
            .find_by_user_id(user_id)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "update password: find user failed");
                "password update failed".to_string()
            })?;

        if !verify(&req.current_password, &auth.password_hash).unwrap_or(false) {
            return Err("current password is incorrect".into());
        }

        let password_hash = hash(&req.new_password, BCRYPT_COST).map_err(|err| {
            tracing::error!(error = %err, "update password: hash failed");
            "password update failed".to_string()
        })?;

        self.auth_repo
            .update_password(user_id, &password_hash)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "update password: update failed");
                "password update failed".to_string()
            })?;

        self.auth_repo
            .revoke_all_refresh_tokens(user_id)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "update password: revoke sessions failed");
                "password update failed".to_string()
            })?;

        self.metrics.record_password_change();

        self.generate_tokens(user_id, &auth.email).await
    }

    pub async fn update_email(
        &self,
        user_id: i64,
        req: &UpdateEmailRequest,
    ) -> Result<TokenResponse, String> {
        let auth = self
            .auth_repo
            .find_by_user_id(user_id)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "update email: find user failed");
                "email update failed".to_string()
            })?;

        if !verify(&req.password, &auth.password_hash).unwrap_or(false) {
            return Err("password is incorrect".into());
        }

        if auth.email == req.new_email {
            return Err("new email is the same as current email".into());
        }

        let exists = self
            .auth_repo
            .email_exists(&req.new_email)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "update email: email exists check failed");
                "email update failed".to_string()
            })?;
        if exists {
            return Err("email already in use".into());
        }

        self.auth_repo
            .update_email(user_id, &req.new_email)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "update email: update failed");
                "email update failed".to_string()
            })?;

        self.auth_repo
            .revoke_all_refresh_tokens(user_id)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "update email: revoke sessions failed");
                "email update failed".to_string()
            })?;

        self.metrics.record_email_change();

        self.generate_tokens(user_id, &req.new_email).await
    }

    async fn generate_tokens(&self, user_id: i64, email: &str) -> Result<TokenResponse, String> {
        let access_ttl = self
            .access_ttl
            .clone()
            .map_err(|err| format!("invalid JWT expiry duration: {err}"))?;
        let refresh_ttl = self
            .refresh_ttl
            .clone()
            .map_err(|err| format!("invalid JWT refresh expiry duration: {err}"))?;

        let pair: TokenPair = issue_token_pair(&self.auth, user_id, email, access_ttl, refresh_ttl)
            .map_err(|err| err.to_string())?;

        let expires_at = Utc::now()
            + ChronoDuration::from_std(refresh_ttl)
                .map_err(|err| format!("invalid JWT refresh expiry duration: {err}"))?;
        self.auth_repo
            .create_refresh_token(user_id, &hash_token(&pair.refresh_token), expires_at)
            .await
            .map_err(|err| format!("failed to store refresh token: {err}"))?;

        Ok(TokenResponse::from(pair))
    }
}

/// Exposed for unit tests and parity with Go's constant.
pub const fn bcrypt_cost() -> u32 {
    BCRYPT_COST
}

/// Kept so a future caller can pin the cost explicitly.
pub const fn default_bcrypt_cost() -> u32 {
    DEFAULT_COST
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_refresh_tokens_with_sha256_hex() {
        // echo -n abc | sha256sum
        assert_eq!(
            hash_token("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(hash_token("abc").len(), 64);
        assert_ne!(hash_token("abc"), hash_token("abd"));
    }

    #[test]
    fn username_format_matches_go() {
        assert!(validate_username_format("johndoe").is_ok());
        assert!(validate_username_format("JohnDoe").is_ok());
        assert!(validate_username_format("user_1").is_ok());
        assert!(validate_username_format("ab").is_err());
        assert!(validate_username_format("Invalid-User!").is_err());
        assert!(validate_username_format("has space").is_err());
        assert!(validate_username_format(&"a".repeat(31)).is_err());
        assert_eq!(bcrypt_cost(), 12);
        assert_eq!(default_bcrypt_cost(), DEFAULT_COST);
    }
}
