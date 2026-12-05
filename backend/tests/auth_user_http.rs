//! HTTP contract tests for the auth + user domains that need no databases.
//!
//! The lazy PostgreSQL pool is never acquired by the paths under test (binding
//! and rate-limit failures short-circuit before any query), so these tests run
//! hermetically.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt;
use life_tracker_backend::auth::{AuthConfig, issue_token};
use life_tracker_backend::config::Config;
use life_tracker_backend::database::Connections;
use life_tracker_backend::infrastructure::AppMetrics;
use life_tracker_backend::infrastructure::s3::ImageStore;
use life_tracker_backend::server::{self, AppState};
use serde_json::Value;
use tower::ServiceExt;

fn auth_config() -> AuthConfig {
    AuthConfig::new("auth-user-http-secret-that-is-long-enough")
}

async fn test_state(auth_limit: u32, enum_limit: u32) -> AppState {
    let config = Config {
        environment: "test".into(),
        jwt_secret: auth_config().secret().to_string(),
        auth_rate_limit: auth_limit,
        enum_rate_limit: enum_limit,
        ..Config::default()
    };

    let postgres = sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(std::time::Duration::from_millis(50))
        .connect_lazy("postgres://user:pass@127.0.0.1:1/test")
        .expect("lazy pool");
    let mongo = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .expect("mongo client")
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
        auth_config(),
    )
}

async fn app(auth_limit: u32, enum_limit: u32) -> Router {
    let state = test_state(auth_limit, enum_limit).await;
    server::build_router(
        state,
        vec![
            life_tracker_backend::domains::auth::routes(),
            life_tracker_backend::domains::user::routes(),
        ],
    )
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let response = app.clone().oneshot(request).await.expect("request");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, headers, json)
}

fn json_request(method: &str, uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn public_auth_binding_errors_match_go() {
    let app = app(100, 100).await;

    let (status, _, body) = send(&app, json_request("POST", "/api/auth/register", "{}")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body, serde_json::json!({"error": "Invalid request"}));

    let (status, _, body) =
        send(&app, json_request("POST", "/api/auth/register", "not json")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body, serde_json::json!({"error": "Invalid request"}));

    let (status, _, body) = send(
        &app,
        json_request(
            "POST",
            "/api/auth/login",
            r#"{"identifier":"ab","password":"x"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body, serde_json::json!({"error": "Invalid request"}));

    let (status, _, body) = send(&app, json_request("POST", "/api/auth/refresh", "{}")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body, serde_json::json!({"error": "Invalid request"}));
}

#[tokio::test]
async fn public_user_routes_are_reachable_and_validate_queries() {
    let app = app(100, 100).await;

    let (status, _, body) = send(
        &app,
        Request::builder()
            .uri("/api/users/check-username")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body,
        serde_json::json!({"error": "username query parameter is required"})
    );

    let (status, _, body) = send(
        &app,
        Request::builder()
            .uri("/api/users/check-email")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body,
        serde_json::json!({"error": "email query parameter is required"})
    );
}

#[tokio::test]
async fn protected_routes_require_a_token_and_public_static_routes_win() {
    let app = app(100, 100).await;

    for uri in [
        "/api/users/me",
        "/api/users/search?q=ali",
        "/api/users",
        "/api/users/someone",
    ] {
        let (status, _, body) = send(
            &app,
            Request::builder().uri(uri).body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(
            body,
            serde_json::json!({"error": "Authorization header required"})
        );
    }

    for (method, uri) in [
        ("PUT", "/api/auth/password"),
        ("PUT", "/api/auth/email"),
        ("POST", "/api/auth/logout"),
        ("PUT", "/api/users/me"),
        ("PUT", "/api/users/me/onboarding"),
        ("POST", "/api/users/me/image"),
        ("DELETE", "/api/users/me/image"),
    ] {
        let (status, _, _) = send(
            &app,
            Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }

    // `/users/check-username` must resolve to the public static route, not the
    // protected `/{username}` dynamic one.
    let (status, _, _) = send(
        &app,
        Request::builder()
            .uri("/api/users/check-username?username=someone")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_ne!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn auth_rate_limit_is_shared_per_ip() {
    let app = app(2, 100).await;

    // Binding failures still consume the limiter, so this exercises the guard
    // without touching the (lazy) database.
    for _ in 0..2 {
        let (status, _, _) = send(&app, json_request("POST", "/api/auth/login", "{}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    let (status, headers, body) =
        send(&app, json_request("POST", "/api/auth/login", "not json")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(headers.get("retry-after").unwrap(), "60");
    assert_eq!(
        body,
        serde_json::json!({"error": "too many requests, please try again later"})
    );
}

#[tokio::test]
async fn rate_limit_precedes_oversized_body_binding() {
    let app = app(2, 100).await;

    for _ in 0..2 {
        let (status, _, _) = send(&app, json_request("POST", "/api/auth/refresh", "{}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    // 3 MB of malformed JSON would be a binding error (or an extractor limit
    // failure) if the body were read; the guard must reject first.
    let oversized = Body::from(vec![b'{'; 3 * 1024 * 1024]);
    let (status, headers, body) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/refresh")
            .header(header::CONTENT_TYPE, "application/json")
            .body(oversized)
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(headers.get("retry-after").unwrap(), "60");
    assert_eq!(
        body,
        serde_json::json!({"error": "too many requests, please try again later"})
    );
}

#[tokio::test]
async fn enum_rate_limit_is_shared_per_ip() {
    let app = app(100, 2).await;

    for _ in 0..2 {
        let (status, _, _) = send(
            &app,
            Request::builder()
                .uri("/api/users/check-username")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    let (status, headers, body) = send(
        &app,
        Request::builder()
            .uri("/api/users/check-username?username=a&username=b")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(headers.get("retry-after").unwrap(), "60");
    assert_eq!(
        body,
        serde_json::json!({"error": "too many requests, please try again later"})
    );
}

#[tokio::test]
async fn protected_binding_errors_match_go_without_touching_the_db() {
    let app = app(100, 100).await;
    let token = issue_token(
        &auth_config(),
        1,
        "user@example.com",
        "access",
        std::time::Duration::from_secs(60),
    )
    .unwrap();

    // UpdateUserRequest binding: name too short / invalid timezone / privacy.
    for payload in [
        r#"{"firstName":"J"}"#,
        r#"{"timezone":"Not/AZone"}"#,
        r#"{"profilePrivacyStatus":"friends"}"#,
        r#"{"username":"ab"}"#,
    ] {
        let (status, _, body) = send(
            &app,
            Request::builder()
                .method("PUT")
                .uri("/api/users/me")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(payload))
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{payload}");
        assert_eq!(body, serde_json::json!({"error": "Invalid request"}));
    }

    // Search query validation.
    for uri in [
        "/api/users/search",
        "/api/users/search?q=",
        "/api/users/search?q=abcdefghijklmnopqrstuvwxyz12345",
        "/api/users/search?q=alice&limit=51",
        "/api/users/search?q=alice&limit=abc",
    ] {
        let (status, _, body) = send(
            &app,
            Request::builder()
                .uri(uri)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
        assert_eq!(
            body,
            serde_json::json!({"error": "Invalid query parameters"})
        );
    }

    // UpdatePassword / UpdateEmail binding.
    let (status, _, body) = send(
        &app,
        Request::builder()
            .method("PUT")
            .uri("/api/auth/password")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"currentPassword":"old","newPassword":"short"}"#,
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body, serde_json::json!({"error": "Invalid request"}));

    let (status, _, body) = send(
        &app,
        Request::builder()
            .method("PUT")
            .uri("/api/auth/email")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"password":"p","newEmail":"bad"}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body, serde_json::json!({"error": "Invalid request"}));

    // Go accepts the special timezone name "Local"; binding must not reject it
    // (the lazy DB then reports the fetch failure, not "Invalid request").
    let (status, _, body) = send(
        &app,
        Request::builder()
            .method("PUT")
            .uri("/api/users/me")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"timezone":"Local"}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_ne!(body, serde_json::json!({"error": "Invalid request"}));
}

#[tokio::test]
async fn image_upload_without_a_file_returns_go_error() {
    let app = app(100, 100).await;
    let token = issue_token(
        &auth_config(),
        1,
        "user@example.com",
        "access",
        std::time::Duration::from_secs(60),
    )
    .unwrap();

    let (status, _, body) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/users/me/image")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body, serde_json::json!({"error": "No image file provided"}));
}

#[tokio::test]
async fn upload_rejects_oversized_image_with_go_message() {
    let app = app(100, 100).await;
    let token = issue_token(
        &auth_config(),
        1,
        "user@example.com",
        "access",
        std::time::Duration::from_secs(60),
    )
    .unwrap();

    // 11 MB > the 10 MB image cap but < the 40 MB global body cap. This also
    // proves axum's 2 MB extractor default is disabled on the avatar route.
    let boundary = "auth-user-boundary";
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"big.png\"\r\nContent-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend(std::iter::repeat_n(0u8, 11 * 1024 * 1024));
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let (status, _, json) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/users/me/image")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(body))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        json,
        serde_json::json!({"error": "file size exceeds 10MB limit"})
    );
}

#[tokio::test]
async fn logout_treats_an_absent_body_as_revoke_all() {
    let app = app(100, 100).await;
    let token = issue_token(
        &auth_config(),
        1,
        "user@example.com",
        "access",
        std::time::Duration::from_secs(60),
    )
    .unwrap();

    let (status, _, body) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/logout")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    // The lazy DB cannot revoke sessions, so the handler reaches the DB and
    // reports Go's generic 500 rather than a binding error.
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        body,
        serde_json::json!({"error": "failed to revoke session"})
    );
}

#[tokio::test]
async fn openapi_documents_all_sixteen_routes() {
    let document = life_tracker_backend::server::openapi::build_openapi(&[
        life_tracker_backend::domains::auth::routes(),
        life_tracker_backend::domains::user::routes(),
    ]);
    let json = serde_json::to_value(&document).unwrap();

    for path in [
        "/api/auth/register",
        "/api/auth/login",
        "/api/auth/refresh",
        "/api/auth/password",
        "/api/auth/email",
        "/api/auth/logout",
        "/api/users/me",
        "/api/users/me/onboarding",
        "/api/users/me/image",
        "/api/users",
        "/api/users/search",
        "/api/users/{username}",
        "/api/users/check-username",
        "/api/users/check-email",
    ] {
        assert!(
            json["paths"][path].is_object(),
            "missing OpenAPI path {path}"
        );
    }

    let paths = json["paths"].as_object().unwrap();
    // 14 domain path objects (16 operations) + the foundation `/health`.
    assert_eq!(paths.len(), 15, "expected 14 domain paths + /health");
    assert!(json["paths"]["/api/users/me"]["get"].is_object());
    assert!(json["paths"]["/api/users/me"]["put"].is_object());
    assert!(json["paths"]["/api/users/me/image"]["post"].is_object());
    assert!(json["paths"]["/api/users/me/image"]["delete"].is_object());

    // Protected operations document bearer auth; public ones do not.
    assert!(json["paths"]["/api/auth/password"]["put"]["security"].is_array());
    assert!(json["paths"]["/api/users/me"]["get"]["security"].is_array());
    assert!(
        json["paths"]["/api/auth/login"]["post"]
            .get("security")
            .is_none()
    );

    // Request bodies are documented (JSON, and multipart for the avatar).
    assert!(json["paths"]["/api/auth/login"]["post"]["requestBody"].is_object());
    assert!(
        json["paths"]["/api/users/me/image"]["post"]["requestBody"]["content"]
            ["multipart/form-data"]
            .is_object()
    );
}
