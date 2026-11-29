//! `auth` request/response DTOs and Gin-binding-equivalent validation.
//!
//! Mirrors `backend/internal/domain/auth/dto/auth_dto.go` plus the
//! `binding:"..."` rules enforced by Gin's validator (the controller returns
//! `{"error":"Invalid request"}` when they fail).

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::TokenPair;
use crate::domains::user::model::UserResponse;

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct RegisterRequest {
    pub email: String,
    pub password: String,
    #[serde(rename = "firstName")]
    pub first_name: String,
    #[serde(rename = "lastName")]
    pub last_name: String,
    pub username: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct LoginRequest {
    pub identifier: String,
    pub password: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct RefreshRequest {
    #[serde(rename = "refreshToken")]
    pub refresh_token: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct UpdatePasswordRequest {
    #[serde(rename = "currentPassword")]
    pub current_password: String,
    #[serde(rename = "newPassword")]
    pub new_password: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct UpdateEmailRequest {
    pub password: String,
    #[serde(rename = "newEmail")]
    pub new_email: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, ToSchema)]
pub struct LogoutRequest {
    #[serde(
        rename = "refreshToken",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub refresh_token: Option<String>,
}

/// `dto.TokenResponse`; identical JSON to [`TokenPair`].
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
pub struct TokenResponse {
    #[serde(rename = "accessToken")]
    pub access_token: String,
    #[serde(rename = "refreshToken")]
    pub refresh_token: String,
    #[serde(rename = "tokenType")]
    pub token_type: String,
    #[serde(rename = "expiresIn")]
    pub expires_in: i64,
}

impl From<TokenPair> for TokenResponse {
    fn from(pair: TokenPair) -> Self {
        Self {
            access_token: pair.access_token,
            refresh_token: pair.refresh_token,
            token_type: pair.token_type,
            expires_in: pair.expires_in,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AuthSessionData {
    pub tokens: TokenResponse,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<UserResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AuthSessionResponse {
    pub message: String,
    pub data: AuthSessionData,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TokenEnvelope {
    pub message: String,
    pub data: TokenResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AuthMessageResponse {
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AuthErrorResponse {
    pub error: String,
}

/// Gin's `required`: a zero-length string is rejected.
fn required(value: &str) -> bool {
    !value.is_empty()
}

fn rune_len(value: &str) -> usize {
    value.chars().count()
}

/// Approximation of go-playground/validator's `email` rule: no whitespace,
/// exactly one `@`, non-empty local part and a dotted/non-dotted domain of
/// valid labels. Covers the addresses the API accepts in practice.
pub fn is_valid_email(value: &str) -> bool {
    if value.is_empty() || value.chars().any(char::is_whitespace) {
        return false;
    }
    let mut parts = value.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    if local.is_empty() || domain.is_empty() {
        return false;
    }
    if local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return false;
    }
    !domain.split('.').any(|label| {
        label.is_empty()
            || label.starts_with('-')
            || label.ends_with('-')
            || label.chars().any(char::is_whitespace)
    })
}

pub fn validate_register(req: &RegisterRequest) -> bool {
    required(&req.email)
        && is_valid_email(&req.email)
        && required(&req.password)
        && rune_len(&req.password) >= 8
        && rune_len(&req.password) <= 72
        && required(&req.first_name)
        && (2..=50).contains(&rune_len(&req.first_name))
        && required(&req.last_name)
        && (2..=50).contains(&rune_len(&req.last_name))
        && required(&req.username)
        && (3..=30).contains(&rune_len(&req.username))
}

pub fn validate_login(req: &LoginRequest) -> bool {
    required(&req.identifier)
        && (3..=255).contains(&rune_len(&req.identifier))
        && required(&req.password)
}

pub fn validate_refresh(req: &RefreshRequest) -> bool {
    required(&req.refresh_token)
}

pub fn validate_update_password(req: &UpdatePasswordRequest) -> bool {
    required(&req.current_password)
        && required(&req.new_password)
        && (8..=72).contains(&rune_len(&req.new_password))
}

pub fn validate_update_email(req: &UpdateEmailRequest) -> bool {
    required(&req.password) && required(&req.new_email) && is_valid_email(&req.new_email)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn register() -> RegisterRequest {
        RegisterRequest {
            email: "test@example.com".into(),
            password: "password123".into(),
            first_name: "John".into(),
            last_name: "Doe".into(),
            username: "johndoe".into(),
        }
    }

    #[test]
    fn register_binding_matches_go_rules() {
        assert!(validate_register(&register()));

        let mut too_short = register();
        too_short.password = "short".into();
        assert!(!validate_register(&too_short));

        let mut too_long = register();
        too_long.password = "x".repeat(73);
        assert!(!validate_register(&too_long));

        let mut bad_email = register();
        bad_email.email = "not-an-email".into();
        assert!(!validate_register(&bad_email));

        let mut bad_name = register();
        bad_name.first_name = "J".into();
        assert!(!validate_register(&bad_name));

        let mut bad_username = register();
        bad_username.username = "ab".into();
        assert!(!validate_register(&bad_username));
    }

    #[test]
    fn login_binding_matches_go_rules() {
        assert!(validate_login(&LoginRequest {
            identifier: "abc".into(),
            password: "p".into(),
        }));
        assert!(!validate_login(&LoginRequest {
            identifier: "ab".into(),
            password: "p".into(),
        }));
        assert!(!validate_login(&LoginRequest {
            identifier: "abc".into(),
            password: String::new(),
        }));
    }

    #[test]
    fn update_binding_matches_go_rules() {
        assert!(validate_update_password(&UpdatePasswordRequest {
            current_password: "old".into(),
            new_password: "newpassword".into(),
        }));
        assert!(!validate_update_password(&UpdatePasswordRequest {
            current_password: "old".into(),
            new_password: "short".into(),
        }));
        assert!(validate_update_email(&UpdateEmailRequest {
            password: "p".into(),
            new_email: "new@example.com".into(),
        }));
        assert!(!validate_update_email(&UpdateEmailRequest {
            password: "p".into(),
            new_email: "bad".into(),
        }));
    }

    #[test]
    fn token_response_serializes_go_names() {
        let body = TokenResponse {
            access_token: "a".into(),
            refresh_token: "r".into(),
            token_type: "Bearer".into(),
            expires_in: 86_400,
        };
        let json = serde_json::to_value(&body).unwrap();
        assert_eq!(json["accessToken"], "a");
        assert_eq!(json["refreshToken"], "r");
        assert_eq!(json["tokenType"], "Bearer");
        assert_eq!(json["expiresIn"], 86_400);
    }

    #[test]
    fn email_validation_accepts_common_addresses() {
        assert!(is_valid_email("a@b.c"));
        assert!(is_valid_email("first.last+tag@sub.example.com"));
        assert!(!is_valid_email("a@"));
        assert!(!is_valid_email("@b.c"));
        assert!(!is_valid_email("a b@c.d"));
    }
}
