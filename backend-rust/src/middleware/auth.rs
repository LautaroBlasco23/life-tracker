//! JWT authentication middleware, mirroring
//! `backend/internal/middleware/auth_middleware.go`.
//!
//! Applied by the central server only to the merged protected routers. Error
//! statuses and JSON bodies match Go exactly.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::http::header::AUTHORIZATION;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::auth::{AuthConfig, AuthenticatedUser, decode_claims};
use crate::middleware::context::RequestContext;

fn unauthorized(message: &'static str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        axum::Json(serde_json::json!({ "error": message })),
    )
        .into_response()
}

pub async fn jwt_auth_middleware(
    State(auth): State<AuthConfig>,
    mut req: Request,
    next: Next,
) -> Response {
    let header = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();

    if header.is_empty() {
        return unauthorized("Authorization header required");
    }

    let mut parts = header.split(' ');
    let (scheme, token, extra) = (parts.next(), parts.next(), parts.next());
    if extra.is_some() || scheme != Some("Bearer") || token.is_none() {
        return unauthorized("Invalid authorization header format");
    }
    let token = token.unwrap_or_default();

    let claims = match decode_claims(&auth, token) {
        Ok(claims) => claims,
        Err(_) => return unauthorized("Invalid token"),
    };

    // Decoding succeeded, so the claims are structurally valid; the only
    // remaining semantic check is the token type (Go returns a distinct
    // message for it).
    if !claims.is_access() {
        return unauthorized("Invalid token type");
    }

    if let Some(context) = req.extensions().get::<Arc<RequestContext>>() {
        context.set_user_id(claims.user_id);
    }
    req.extensions_mut().insert(AuthenticatedUser {
        user_id: claims.user_id,
        email: claims.email,
    });

    next.run(req).await
}
