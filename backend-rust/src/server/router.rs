//! Production router construction.
//!
//! Mirrors `backend/internal/server/router.go`: the same middleware order,
//! `/health`, public and JWT-protected `/api` routers, catch-all OPTIONS (via
//! the CORS layer), and a separate metrics router for port 9091.

use std::sync::Arc;

use axum::Router;
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tower_http::limit::RequestBodyLimitLayer;
use tracing::info;
use utoipa_swagger_ui::SwaggerUi;

use crate::infrastructure::AppMetrics;
use crate::middleware::{
    CorsPolicy, cors_middleware, jwt_auth_middleware, prometheus_middleware, recovery_middleware,
    request_id_middleware, request_logger_middleware, security_headers_middleware,
    timezone_middleware,
};

use super::domain::{AppState, DomainRoutes};
use super::health::health;
use super::openapi;

/// Build the full API router. Domains are merged before the JWT layer is
/// applied, so `protected` routers from every domain share one auth pass and
/// `public` routers stay unauthenticated.
pub fn build_router(state: AppState, domains: Vec<DomainRoutes>) -> Router {
    let openapi_document = openapi::build_openapi(&domains);

    let mut public_api: Router<AppState> = Router::new();
    let mut protected_api: Router<AppState> = Router::new();
    for domain in &domains {
        public_api = public_api.merge(domain.public.clone());
        protected_api = protected_api.merge(domain.protected.clone());
    }

    // JWT applies once to the merged protected routers. `route_layer` must be
    // applied after merging (it only wraps routes present at call time) and
    // panics on a router with no routes, so skip it for an empty registry.
    let protected_api = if protected_api.has_routes() {
        protected_api.route_layer(middleware::from_fn_with_state(
            state.auth.clone(),
            jwt_auth_middleware,
        ))
    } else {
        protected_api
    };
    let api = public_api.merge(protected_api);

    let docs: Router<AppState> = SwaggerUi::new("/swagger-ui")
        .url("/openapi.json", openapi_document)
        .into();

    let metrics = state.metrics.clone();
    let cors = CorsPolicy::from_config(&state.config.cors_allowed_origins);
    info!(
        origins = %state.config.cors_allowed_origins,
        "CORS origins configured"
    );
    let max_body_bytes = usize::try_from(state.config.max_body_bytes).unwrap_or(usize::MAX);

    let router = Router::new()
        .route("/health", get(health))
        .nest("/api", api)
        .merge(docs)
        .fallback(not_found)
        .method_not_allowed_fallback(not_found)
        .with_state(state);

    // `Router::layer` wraps the previous service, so add layers from the
    // innermost to the outermost. The resulting request order is RequestID →
    // RequestLogger → Recovery → SecurityHeaders → CORS → BodySizeLimit →
    // Timezone → Prometheus.
    //
    // CORS is intentionally outside the body-limit layer: tower-http rejects
    // oversized bodies before calling inner middleware, while Go's
    // MaxBytesReader only fails a handler read, so Go still emits CORS headers
    // on that response.
    router
        .layer(middleware::from_fn_with_state(
            metrics,
            prometheus_middleware,
        ))
        .layer(middleware::from_fn(timezone_middleware))
        .layer(RequestBodyLimitLayer::new(max_body_bytes))
        .layer(middleware::from_fn_with_state(cors, cors_middleware))
        .layer(middleware::from_fn(security_headers_middleware))
        .layer(middleware::from_fn(recovery_middleware))
        .layer(middleware::from_fn(request_logger_middleware))
        .layer(middleware::from_fn(request_id_middleware))
}

/// Metrics-only router served on the internal port. Domain latency and
/// auth-failure metrics must never be exposed on the public API surface.
pub fn metrics_router(metrics: Arc<AppMetrics>) -> Router {
    Router::new()
        .route("/metrics", get(metrics_handler))
        .with_state(metrics)
}

async fn metrics_handler(
    axum::extract::State(metrics): axum::extract::State<Arc<AppMetrics>>,
) -> Response {
    match metrics.render() {
        Ok(body) => (
            [(
                axum::http::header::CONTENT_TYPE,
                "text/plain; version=0.0.4; charset=utf-8",
            )],
            body,
        )
            .into_response(),
        Err(err) => {
            tracing::error!(error = %err, "failed to render metrics");
            (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "failed to render metrics",
            )
                .into_response()
        }
    }
}

async fn not_found() -> Response {
    // Gin's default 404 body for both unknown paths and unsupported methods.
    (axum::http::StatusCode::NOT_FOUND, "404 page not found").into_response()
}
