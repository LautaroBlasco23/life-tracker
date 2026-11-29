//! CORS middleware, mirroring `backend/internal/middleware/cors.go`, plus the
//! explicit catch-all OPTIONS behavior from the Go router.
//!
//! Wildcard mode sends `Access-Control-Allow-Origin: *` and
//! `Access-Control-Allow-Credentials: false` (browsers reject credentials with
//! a wildcard origin). Explicit-origin mode echoes the matching origin with
//! credentials allowed and adds `Vary: Origin`. Every OPTIONS request reaches
//! this layer and is answered with 204 after the headers are set, so browser
//! preflights never short-circuit on axum's automatic method handling.

use std::collections::HashSet;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ORIGIN, VARY,
};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::Response;

use crate::config::parse_cors_origins;

const ALLOW_HEADERS: &str = "Content-Type, Content-Length, Accept-Encoding, X-CSRF-Token, Authorization, Accept, Origin, Cache-Control, X-Requested-With, X-Timezone";
const ALLOW_METHODS: &str = "POST, OPTIONS, GET, PUT, PATCH, DELETE";

/// Parsed CORS policy shared by every request.
#[derive(Debug, Clone)]
pub struct CorsPolicy {
    allow_all: bool,
    origins: HashSet<String>,
}

impl CorsPolicy {
    pub fn from_config(allowed: &str) -> Arc<Self> {
        let (allow_all, origins) = parse_cors_origins(allowed);
        Arc::new(Self { allow_all, origins })
    }

    pub fn allow_all(&self) -> bool {
        self.allow_all
    }

    pub fn allows(&self, origin: &str) -> bool {
        self.allow_all || self.origins.contains(origin)
    }
}

pub async fn cors_middleware(
    State(policy): State<Arc<CorsPolicy>>,
    req: Request,
    next: Next,
) -> Response {
    let origin = req
        .headers()
        .get(ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);

    if req.method() == axum::http::Method::OPTIONS {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NO_CONTENT;
        apply_cors_headers(response.headers_mut(), &policy, origin.as_deref());
        return response;
    }

    let mut response = next.run(req).await;
    apply_cors_headers(response.headers_mut(), &policy, origin.as_deref());
    response
}

fn apply_cors_headers(
    headers: &mut axum::http::HeaderMap,
    policy: &CorsPolicy,
    origin: Option<&str>,
) {
    if policy.allow_all() {
        headers.insert(
            axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("*"),
        );
        headers.insert(
            axum::http::header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
            HeaderValue::from_static("false"),
        );
    } else {
        if let Some(origin) = origin
            && policy.allows(origin)
            && let Ok(value) = HeaderValue::from_str(origin)
        {
            headers.insert(axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
            headers.insert(
                axum::http::header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                HeaderValue::from_static("true"),
            );
        }
        headers.insert(VARY, HeaderValue::from_static("Origin"));
    }

    headers.insert(
        ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static(ALLOW_HEADERS),
    );
    headers.insert(
        ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static(ALLOW_METHODS),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_allows_everything_without_credentials() {
        let policy = CorsPolicy::from_config("*");
        let mut headers = axum::http::HeaderMap::new();
        apply_cors_headers(&mut headers, &policy, Some("https://a.test"));
        assert_eq!(
            headers
                .get(axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .unwrap(),
            "*"
        );
        assert_eq!(
            headers
                .get(axum::http::header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
                .unwrap(),
            "false"
        );
        assert!(headers.get(VARY).is_none());
    }

    #[test]
    fn explicit_origins_echo_match_and_vary() {
        let policy = CorsPolicy::from_config("https://a.test, https://b.test");
        let mut headers = axum::http::HeaderMap::new();
        apply_cors_headers(&mut headers, &policy, Some("https://a.test"));
        assert_eq!(
            headers
                .get(axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .unwrap(),
            "https://a.test"
        );
        assert_eq!(
            headers
                .get(axum::http::header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
                .unwrap(),
            "true"
        );
        assert_eq!(headers.get(VARY).unwrap(), "Origin");

        let mut headers = axum::http::HeaderMap::new();
        apply_cors_headers(&mut headers, &policy, Some("https://evil.test"));
        assert!(
            headers
                .get(axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none()
        );
        assert_eq!(headers.get(VARY).unwrap(), "Origin");
    }
}
