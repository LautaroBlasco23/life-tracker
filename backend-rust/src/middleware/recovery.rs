//! Panic recovery, mirroring `backend/internal/middleware/recovery_middleware.go`.
//!
//! Catches panics from handlers and inner middleware, logs method, route,
//! request ID and a forced backtrace, and answers the same JSON 500 body as
//! Go.

use std::any::Any;
use std::backtrace::Backtrace;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use axum::extract::{MatchedPath, Request};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use futures::FutureExt;
use tracing::error;

use super::context::RequestContext;
use super::request_logger::gin_style_path;

fn panic_message(payload: Box<dyn Any + Send>) -> String {
    match payload.downcast::<String>() {
        Ok(message) => *message,
        Err(payload) => match payload.downcast::<&'static str>() {
            Ok(message) => (*message).to_string(),
            Err(_) => "unknown panic payload".to_string(),
        },
    }
}

pub async fn recovery_middleware(req: Request, next: Next) -> Response {
    let method = req.method().to_string();
    let path = req
        .extensions()
        .get::<MatchedPath>()
        .map(|matched| gin_style_path(matched.as_str()))
        .unwrap_or_default();
    let request_id = req
        .extensions()
        .get::<Arc<RequestContext>>()
        .map(|ctx| ctx.request_id.clone())
        .unwrap_or_default();

    match AssertUnwindSafe(next.run(req)).catch_unwind().await {
        Ok(response) => response,
        Err(payload) => {
            let message = panic_message(payload);
            let stack = Backtrace::force_capture().to_string();
            error!(
                error = %message,
                method = %method,
                path = %path,
                request_id = %request_id,
                stack = %stack,
                "panic recovered"
            );
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(serde_json::json!({ "error": "Internal Server Error" })),
            )
                .into_response()
        }
    }
}
