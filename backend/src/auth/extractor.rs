//! Shared authenticated-user extractor.
//!
//! The JWT middleware inserts [`AuthenticatedUser`] into request extensions;
//! handlers take it as an extractor argument:
//!
//! ```ignore
//! async fn handler(user: AuthenticatedUser) -> impl IntoResponse { ... }
//! ```

use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};

/// Authenticated principal of a protected route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedUser {
    /// `users.id` from the token's `userId` claim.
    pub user_id: i64,
    /// Token email claim. Never log this (PII).
    pub email: String,
}

impl<S> FromRequestParts<S> for AuthenticatedUser
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<AuthenticatedUser>()
            .cloned()
            .ok_or_else(|| {
                (
                    StatusCode::UNAUTHORIZED,
                    axum::Json(serde_json::json!({ "error": "Unauthorized" })),
                )
                    .into_response()
            })
    }
}
