//! Foundation behavior tests that need no external services.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::middleware::{self, from_fn};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use http_body_util::BodyExt;
use life_tracker_backend::auth::{
    AuthConfig, AuthenticatedUser, Claims, issue_token, issue_token_pair,
};
use life_tracker_backend::infrastructure::AppMetrics;
use life_tracker_backend::infrastructure::pagination::{Page, Pagination};
use life_tracker_backend::middleware::context::RequestContext;
use life_tracker_backend::middleware::timezone::Timezone;
use life_tracker_backend::middleware::{
    CorsPolicy, cors_middleware, jwt_auth_middleware, prometheus_middleware, recovery_middleware,
    request_id_middleware, request_logger_middleware, security_headers_middleware,
};
use tower::ServiceExt;

fn auth() -> AuthConfig {
    AuthConfig::new("integration-test-secret-that-is-long-enough")
}

async fn body_json(response: axum::response::Response) -> serde_json::Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn whoami(user: AuthenticatedUser) -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "userId": user.user_id,
        "email": user.email,
    }))
}

fn protected_app() -> Router {
    Router::new()
        .route("/protected", get(whoami))
        .route_layer(middleware::from_fn_with_state(auth(), jwt_auth_middleware))
}

#[tokio::test]
async fn jwt_middleware_matches_go_error_messages() {
    let app = protected_app();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/protected")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        body_json(response).await,
        serde_json::json!({"error": "Authorization header required"})
    );

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/protected")
                .header(header::AUTHORIZATION, "Token abc")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        body_json(response).await,
        serde_json::json!({"error": "Invalid authorization header format"})
    );

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/protected")
                .header(header::AUTHORIZATION, "Bearer not-a-jwt")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        body_json(response).await,
        serde_json::json!({"error": "Invalid token"})
    );

    // Go treats an empty token as a parse failure, not a malformed header.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/protected")
                .header(header::AUTHORIZATION, "Bearer ")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        body_json(response).await,
        serde_json::json!({"error": "Invalid token"})
    );

    let refresh = issue_token(&auth(), 3, "a@b.c", "refresh", Duration::from_secs(60)).unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/protected")
                .header(header::AUTHORIZATION, format!("Bearer {refresh}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        body_json(response).await,
        serde_json::json!({"error": "Invalid token type"})
    );
}

#[tokio::test]
async fn jwt_middleware_authenticates_access_tokens() {
    let token = issue_token(
        &auth(),
        99,
        "user@example.com",
        "access",
        Duration::from_secs(60),
    )
    .unwrap();
    let response = protected_app()
        .oneshot(
            Request::builder()
                .uri("/protected")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await,
        serde_json::json!({"userId": 99, "email": "user@example.com"})
    );
}

#[tokio::test]
async fn jwt_pair_claims_are_wire_compatible() {
    let pair = issue_token_pair(
        &auth(),
        5,
        "pair@example.com",
        Duration::from_secs(60),
        Duration::from_secs(120),
    )
    .unwrap();
    let response = protected_app()
        .oneshot(
            Request::builder()
                .uri("/protected")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", pair.access_token),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let claims: Claims =
        life_tracker_backend::auth::decode_claims(&auth(), &pair.access_token).unwrap();
    assert_eq!(claims.user_id, 5);
}

#[tokio::test]
async fn cors_wildcard_and_preflight() {
    let policy = CorsPolicy::from_config("*");
    let app = Router::new()
        .route("/", get(|| async { "ok" }))
        .layer(middleware::from_fn_with_state(policy, cors_middleware));

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri("/anything")
                .header(header::ORIGIN, "https://a.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .unwrap(),
        "*"
    );
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .unwrap(),
        "false"
    );
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_METHODS)
            .unwrap(),
        "POST, OPTIONS, GET, PUT, PATCH, DELETE"
    );

    let response = app
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::ORIGIN, "https://a.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .unwrap(),
        "*"
    );
}

#[tokio::test]
async fn cors_explicit_origins_echo_and_vary() {
    let policy = CorsPolicy::from_config("https://a.test");
    let app = Router::new()
        .route("/", get(|| async { "ok" }))
        .layer(middleware::from_fn_with_state(policy, cors_middleware));

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::ORIGIN, "https://a.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .unwrap(),
        "https://a.test"
    );
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .unwrap(),
        "true"
    );
    assert_eq!(response.headers().get(header::VARY).unwrap(), "Origin");

    let response = app
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::ORIGIN, "https://evil.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none()
    );
    assert_eq!(response.headers().get(header::VARY).unwrap(), "Origin");
}

#[tokio::test]
async fn request_id_is_generated_and_forwarded() {
    let app = Router::new()
        .route("/", get(|| async { "ok" }))
        .layer(from_fn(request_id_middleware));

    let response = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let generated = response
        .headers()
        .get("x-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(generated.len(), 32);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/")
                .header("x-request-id", "caller-supplied-id")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.headers().get("x-request-id").unwrap(),
        "caller-supplied-id"
    );
}

#[tokio::test]
async fn security_headers_are_present() {
    let app = Router::new()
        .route("/", get(|| async { "ok" }))
        .layer(from_fn(security_headers_middleware));

    let response = app
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let headers = response.headers();
    assert_eq!(headers.get("x-content-type-options").unwrap(), "nosniff");
    assert_eq!(headers.get("x-frame-options").unwrap(), "DENY");
    assert_eq!(
        headers.get("referrer-policy").unwrap(),
        "strict-origin-when-cross-origin"
    );
    assert_eq!(
        headers.get("cross-origin-opener-policy").unwrap(),
        "same-origin"
    );
    assert_eq!(
        headers.get("content-security-policy").unwrap(),
        "frame-ancestors 'none'; default-src 'none'"
    );
}

// Named fn with an explicit return type: an async block cannot carry one, and
// on rustc 1.94 the never-type fallback does not satisfy axum's Handler bound.
async fn boom() -> &'static str {
    panic!("boom")
}

#[tokio::test]
async fn recovery_returns_json_500() {
    let app = Router::new()
        .route("/boom", get(boom))
        .layer(from_fn(recovery_middleware));

    let response = app
        .oneshot(Request::builder().uri("/boom").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        body_json(response).await,
        serde_json::json!({"error": "Internal Server Error"})
    );
}

#[tokio::test]
async fn request_logger_does_not_break_responses() {
    let app = Router::new()
        .route("/hello", get(|| async { "ok" }))
        .layer(from_fn(request_logger_middleware));

    let response = app
        .oneshot(
            Request::builder()
                .uri("/hello")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn prometheus_middleware_records_requests() {
    let metrics = AppMetrics::new();
    let app = Router::new().route("/hello", get(|| async { "ok" })).layer(
        middleware::from_fn_with_state(Arc::clone(&metrics), prometheus_middleware),
    );

    let response = app
        .oneshot(
            Request::builder()
                .uri("/hello")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let text = metrics.render().unwrap();
    assert!(text.contains("endpoint=\"/hello\""));
    assert!(text.contains("status=\"200\""));
}

#[tokio::test]
async fn body_limit_rejects_oversized_payloads() {
    use tower_http::limit::RequestBodyLimitLayer;

    let app = Router::new()
        .route("/", post(|_body: String| async { "ok" }))
        .layer(RequestBodyLimitLayer::new(8));

    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/")
                .body(Body::from("this body is definitely too large"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn pagination_extractor_defaults_and_parses() {
    async fn list(pagination: Pagination) -> impl IntoResponse {
        let page = Page::new(Some(vec![1, 2, 3]), 3, pagination);
        axum::Json(page)
    }

    let app = Router::new().route("/list", get(list));

    let response = app
        .clone()
        .oneshot(Request::builder().uri("/list").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let json = body_json(response).await;
    assert_eq!(json["limit"], 25);
    assert_eq!(json["offset"], 0);
    assert_eq!(json["pages"], 1);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/list?limit=2&offset=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let json = body_json(response).await;
    assert_eq!(json["limit"], 2);
    assert_eq!(json["offset"], 1);
    assert_eq!(json["pages"], 2);
}

#[tokio::test]
async fn timezone_extractor_resolves_header() {
    async fn tz(timezone: Timezone) -> impl IntoResponse {
        timezone.tz().name().to_string()
    }

    let app = Router::new().route("/tz", get(tz)).layer(from_fn(
        life_tracker_backend::middleware::timezone::timezone_middleware,
    ));

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/tz")
                .header("x-timezone", "America/New_York")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(std::str::from_utf8(&body).unwrap(), "America/New_York");

    let response = app
        .oneshot(
            Request::builder()
                .uri("/tz")
                .header("x-timezone", "Not/AZone")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(std::str::from_utf8(&body).unwrap(), "UTC");
}

#[tokio::test]
async fn rate_limit_helpers_are_shared_per_ip() {
    use life_tracker_backend::middleware::RateLimiter;

    let limiter = RateLimiter::new(2, Duration::from_secs(60));
    assert!(limiter.allow("ip-a"));
    assert!(limiter.allow("ip-a"));
    assert!(!limiter.allow("ip-a"));
    assert!(limiter.allow("ip-b"));
}

#[tokio::test]
async fn request_context_tracks_user_id() {
    let context = RequestContext::new("id".into(), "1.2.3.4".into());
    assert_eq!(context.user_id(), None);
    context.set_user_id(12);
    assert_eq!(context.user_id(), Some(12));
}

async fn router_test_state(auth: &AuthConfig) -> life_tracker_backend::server::AppState {
    use life_tracker_backend::config::Config;
    use life_tracker_backend::database::Connections;
    use life_tracker_backend::infrastructure::s3::ImageStore;
    use life_tracker_backend::server::AppState;

    let config = Config {
        environment: "test".to_string(),
        jwt_secret: auth.secret().to_string(),
        ..Config::default()
    };
    let postgres = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://user:pass@127.0.0.1:1/test")
        .unwrap();
    let mongo = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .unwrap()
        .database("test");
    let s3_client = aws_sdk_s3::Client::from_conf(
        aws_sdk_s3::Config::builder()
            .behavior_version(aws_sdk_s3::config::BehaviorVersion::latest())
            .region(aws_sdk_s3::config::Region::new("us-east-1"))
            .credentials_provider(aws_sdk_s3::config::Credentials::new(
                "t", "s", None, None, "test",
            ))
            .build(),
    );
    let images = Arc::new(ImageStore::from_client(
        s3_client,
        "bucket",
        "http://127.0.0.1:3000",
        false,
    ));
    AppState::new(
        config,
        Connections { postgres, mongo },
        images,
        AppMetrics::new(),
        auth.clone(),
    )
}

#[tokio::test]
async fn empty_domain_registry_builds_and_serves_404() {
    use life_tracker_backend::server::build_router;

    let auth = AuthConfig::new("empty-registry-secret-long-enough");
    let state = router_test_state(&auth).await;
    let app = build_router(state, Vec::new());

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/anything")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn full_router_merges_domains_and_applies_jwt_once() {
    use life_tracker_backend::server::{DomainRoutes, build_router};

    let auth = AuthConfig::new("full-router-secret-that-is-long-enough");
    let state = router_test_state(&auth).await;
    let metrics = Arc::clone(&state.metrics);

    let public = Router::new().route("/ping", get(|| async { "pong" }));
    let protected = Router::new().route("/me", get(whoami));
    let app = build_router(state, vec![DomainRoutes::new(public, protected)]);

    // Public route needs no auth.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ping")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // Protected route is rejected and accepted with the same middleware Go uses.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/me")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let token = issue_token(
        &auth,
        7,
        "router@example.com",
        "access",
        Duration::from_secs(60),
    )
    .unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/me")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // Catch-all OPTIONS preflight reaches the CORS middleware for any path.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri("/api/anything")
                .header(header::ORIGIN, "https://web.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .unwrap(),
        "*"
    );

    // Security headers and request ID are applied globally.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ping")
                .header("x-request-id", "known-id")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers().get("x-request-id").unwrap(), "known-id");
    assert_eq!(
        response.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );

    // Gin-compatible fallback body.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/missing")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(std::str::from_utf8(&body).unwrap(), "404 page not found");

    // Gin answers unsupported methods with its 404 fallback, not 405.
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/ping")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // The domain's protected route produced an HTTP metric sample.
    let text = metrics.render().unwrap();
    assert!(text.contains("endpoint=\"/api/me\""));
    assert!(text.contains("status=\"401\""));
}
