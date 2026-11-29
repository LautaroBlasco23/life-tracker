//! HTTP metrics middleware, mirroring
//! `backend/internal/middleware/metrics_middleware.go`.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;

use crate::infrastructure::AppMetrics;

use super::request_logger::gin_style_path;

pub async fn prometheus_middleware(
    State(metrics): State<Arc<AppMetrics>>,
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().to_string();
    let endpoint = req
        .extensions()
        .get::<MatchedPath>()
        .map(|matched| gin_style_path(matched.as_str()))
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| {
            if req.method() == axum::http::Method::OPTIONS {
                "/*path".to_string()
            } else {
                "unknown".to_string()
            }
        });

    let start = Instant::now();
    let response = next.run(req).await;
    metrics.observe_request(
        &method,
        &endpoint,
        response.status().as_u16(),
        start.elapsed().as_secs_f64(),
    );
    response
}
