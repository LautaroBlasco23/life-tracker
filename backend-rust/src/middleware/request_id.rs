//! Request ID middleware (outermost), mirroring
//! `backend/internal/middleware/request_id.go`.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request};
use axum::http::HeaderValue;
use axum::middleware::Next;
use axum::response::Response;

use super::context::{REQUEST_ID_HEADER, RequestContext, new_request_id, resolve_client_ip};

/// Generate or forward `X-Request-ID`, expose it to every layer through
/// [`RequestContext`], and echo it on the response.
pub async fn request_id_middleware(mut req: Request, next: Next) -> Response {
    let incoming = req
        .headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let request_id = incoming.unwrap_or_else(new_request_id);

    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0);
    let client_ip = resolve_client_ip(req.headers(), peer);

    let context = Arc::new(RequestContext::new(request_id.clone(), client_ip));
    req.extensions_mut().insert(context);

    let mut response = next.run(req).await;
    if let Ok(value) = HeaderValue::from_str(&request_id) {
        response.headers_mut().insert(REQUEST_ID_HEADER, value);
    }
    response
}
