//! App-state-bound rate-limit middleware helpers.
//!
//! Domains apply these to their public routers with axum's
//! `middleware::from_fn`:
//!
//! ```ignore
//! use axum::middleware::from_fn;
//! use life_tracker_backend::server::rate_limit::{auth_rate_limit, enum_rate_limit};
//!
//! // `route_layer` wraps every route added before it, so keep each limited
//! // group in its own router and merge them afterwards.
//! let auth_public = Router::new()
//!     .route("/auth/login", post(login))
//!     .route_layer(from_fn(auth_rate_limit));
//! let enum_public = Router::new()
//!     .route("/users/check-username", get(check_username))
//!     .route_layer(from_fn(enum_rate_limit));
//! let public = auth_public.merge(enum_public);
//! ```
//!
//! The limiter instances live in [`AppState::rate_limits`], so every domain
//! shares the same per-IP windows (matching Go's package-level limiters).

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::HeaderValue;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::middleware::context::RequestContext;
use crate::middleware::rate_limit::{RateLimitDecision, RateLimiter};

use super::domain::AppState;

fn client_key(req: &Request) -> String {
    req.extensions()
        .get::<Arc<RequestContext>>()
        .map(|ctx| ctx.client_ip.clone())
        .unwrap_or_default()
}

async fn enforce(limiter: Arc<RateLimiter>, req: Request, next: Next) -> Response {
    let decision = RateLimitDecision {
        allowed: limiter.allow(&client_key(&req)),
        retry_after_seconds: limiter.window().as_secs(),
    };
    if !decision.allowed {
        let mut response = (
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            axum::Json(serde_json::json!({
                "error": "too many requests, please try again later"
            })),
        )
            .into_response();
        if let Ok(value) = HeaderValue::from_str(&decision.retry_after_seconds.to_string()) {
            response.headers_mut().insert("retry-after", value);
        }
        return response;
    }
    next.run(req).await
}

/// Rate limit for `/auth/register`, `/auth/login`, `/auth/refresh`
/// (`AUTH_RATE_LIMIT`, default 10/min per IP).
pub async fn auth_rate_limit(State(state): State<AppState>, req: Request, next: Next) -> Response {
    enforce(state.rate_limits.auth.clone(), req, next).await
}

/// Rate limit for public username/email availability checks
/// (`ENUM_RATE_LIMIT`, default 30/min per IP).
pub async fn enum_rate_limit(State(state): State<AppState>, req: Request, next: Next) -> Response {
    enforce(state.rate_limits.enumeration.clone(), req, next).await
}
