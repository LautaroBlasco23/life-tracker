//! Public-route rate-limit guard extractors.
//!
//! Go applies its rate-limit middleware before handlers bind bodies. To keep
//! that ordering in axum, the guard is a `FromRequestParts<AppState>`
//! extractor placed *before* the body extractor in handler signatures. Parts
//! extractors run first, so an over-limit request is rejected without reading
//! or binding the body (the 429 body and `Retry-After` header are identical to
//! the Go middleware).
//!
//! The limiter instances are the shared `AppState.rate_limits` ones; no
//! per-domain limiter is created.

use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::middleware::RateLimiter;
use crate::middleware::context::RequestContext;
use crate::server::AppState;

fn client_ip(parts: &Parts) -> String {
    parts
        .extensions
        .get::<Arc<RequestContext>>()
        .map(|context| context.client_ip.clone())
        .unwrap_or_default()
}

fn too_many_requests(limiter: &RateLimiter) -> Response {
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        axum::Json(serde_json::json!({
            "error": "too many requests, please try again later"
        })),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&limiter.window().as_secs().to_string()) {
        response.headers_mut().insert("retry-after", value);
    }
    response
}

/// Shared auth limiter (`AUTH_RATE_LIMIT`, default 10/min per IP). Apply to
/// `POST /auth/register`, `/auth/login` and `/auth/refresh` before the body
/// extractor.
pub struct AuthRateLimit;

impl FromRequestParts<AppState> for AuthRateLimit {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let limiter = &state.rate_limits.auth;
        if limiter.allow(&client_ip(parts)) {
            Ok(Self)
        } else {
            Err(too_many_requests(limiter))
        }
    }
}

/// Shared account-enumeration limiter (`ENUM_RATE_LIMIT`, default 30/min per
/// IP). Apply to the public username/email availability checks before their
/// query extractor.
pub struct EnumRateLimit;

impl FromRequestParts<AppState> for EnumRateLimit {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let limiter = &state.rate_limits.enumeration;
        if limiter.allow(&client_ip(parts)) {
            Ok(Self)
        } else {
            Err(too_many_requests(limiter))
        }
    }
}
