//! Structured access logging, mirroring
//! `backend/internal/middleware/request_logger.go`.
//!
//! One JSON line per request after the handler completes. Bodies and emails
//! are never logged (passwords / PII).

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{MatchedPath, Request};
use axum::middleware::Next;
use axum::response::Response;
use tracing::{Level, event};

use super::context::RequestContext;

/// Convert axum's `{param}` route syntax to Gin's `:param` so logs and metric
/// labels stay stable during the port.
pub fn gin_style_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut chars = path.chars();
    while let Some(ch) = chars.next() {
        if ch == '{' {
            let mut inner = String::new();
            for next in chars.by_ref() {
                if next == '}' {
                    break;
                }
                inner.push(next);
            }
            out.push(':');
            out.push_str(inner.trim_start_matches('*'));
        } else {
            out.push(ch);
        }
    }
    out
}

pub async fn request_logger_middleware(req: Request, next: Next) -> Response {
    let method = req.method().to_string();
    let user_agent = req
        .headers()
        .get(axum::http::header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let path = req
        .extensions()
        .get::<MatchedPath>()
        .map(|matched| gin_style_path(matched.as_str()))
        .or_else(|| (req.method() == axum::http::Method::OPTIONS).then(|| "/*path".to_string()))
        .unwrap_or_default();
    let context = req
        .extensions()
        .get::<Arc<RequestContext>>()
        .map(Arc::clone);

    let start = Instant::now();
    let response = next.run(req).await;

    // The Prometheus scrape endpoint is polled frequently and carries no
    // request semantics; the Go logger skips it.
    if path == "/metrics" {
        return response;
    }

    let status = response.status().as_u16();
    let duration_ms = start.elapsed().as_millis() as u64;

    let (request_id, client_ip, user_id) = match context {
        Some(ctx) => (ctx.request_id.clone(), ctx.client_ip.clone(), ctx.user_id()),
        None => (String::new(), String::new(), None),
    };

    if status >= 500 {
        emit_error(
            &method,
            &path,
            status,
            duration_ms,
            &client_ip,
            &user_agent,
            &request_id,
            user_id,
        );
    } else if status >= 400 {
        emit_warn(
            &method,
            &path,
            status,
            duration_ms,
            &client_ip,
            &user_agent,
            &request_id,
            user_id,
        );
    } else {
        emit_info(
            &method,
            &path,
            status,
            duration_ms,
            &client_ip,
            &user_agent,
            &request_id,
            user_id,
        );
    }

    response
}

#[allow(clippy::too_many_arguments)]
fn emit_info(
    method: &str,
    path: &str,
    status: u16,
    duration_ms: u64,
    client_ip: &str,
    user_agent: &str,
    request_id: &str,
    user_id: Option<i64>,
) {
    if let Some(user_id) = user_id {
        event!(Level::INFO, method = %method, path = %path, status, duration_ms, client_ip = %client_ip, user_agent = %user_agent, request_id = %request_id, user_id, "http_request");
    } else {
        event!(Level::INFO, method = %method, path = %path, status, duration_ms, client_ip = %client_ip, user_agent = %user_agent, request_id = %request_id, "http_request");
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_warn(
    method: &str,
    path: &str,
    status: u16,
    duration_ms: u64,
    client_ip: &str,
    user_agent: &str,
    request_id: &str,
    user_id: Option<i64>,
) {
    if let Some(user_id) = user_id {
        event!(Level::WARN, method = %method, path = %path, status, duration_ms, client_ip = %client_ip, user_agent = %user_agent, request_id = %request_id, user_id, "http_request");
    } else {
        event!(Level::WARN, method = %method, path = %path, status, duration_ms, client_ip = %client_ip, user_agent = %user_agent, request_id = %request_id, "http_request");
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_error(
    method: &str,
    path: &str,
    status: u16,
    duration_ms: u64,
    client_ip: &str,
    user_agent: &str,
    request_id: &str,
    user_id: Option<i64>,
) {
    if let Some(user_id) = user_id {
        event!(Level::ERROR, method = %method, path = %path, status, duration_ms, client_ip = %client_ip, user_agent = %user_agent, request_id = %request_id, user_id, "http_request");
    } else {
        event!(Level::ERROR, method = %method, path = %path, status, duration_ms, client_ip = %client_ip, user_agent = %user_agent, request_id = %request_id, "http_request");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_axum_paths_to_gin_style() {
        assert_eq!(
            gin_style_path("/api/users/{username}"),
            "/api/users/:username"
        );
        assert_eq!(
            gin_style_path("/api/activities/{id}/stats"),
            "/api/activities/:id/stats"
        );
        assert_eq!(gin_style_path("/api/files/{*rest}"), "/api/files/:rest");
        assert_eq!(gin_style_path("/health"), "/health");
    }
}
