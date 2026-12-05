//! Reminder domain tests adapted from the Go suite.
//!
//! DB-backed tests use `TEST_POSTGRES_DSN` and skip when it is unset; they
//! serialize on a process-wide lock because they share `reminders`.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::middleware::Next;
use chrono::{DateTime, TimeDelta, Utc};
use http_body_util::BodyExt;
use life_tracker_backend::auth::AuthenticatedUser;
use life_tracker_backend::config::Config;
use life_tracker_backend::database::{Connections, migrations};
use life_tracker_backend::infrastructure::metrics::AppMetrics;
use life_tracker_backend::infrastructure::s3::ImageStore;
use life_tracker_backend::middleware::timezone_middleware;
use life_tracker_backend::server::AppState;
use life_tracker_backend::testing;
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tokio::sync::{Mutex, OnceCell};
use tower::ServiceExt;

static POOL: OnceCell<Option<PgPool>> = OnceCell::const_new();
static DB_LOCK: Mutex<()> = Mutex::const_new(());

async fn pool() -> Option<&'static PgPool> {
    POOL.get_or_init(|| async {
        let dsn = testing::test_postgres_dsn()?;
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .connect(&dsn)
            .await
            .ok()?;
        migrations::run(&pool).await.ok()?;
        Some(pool)
    })
    .await
    .as_ref()
}

async fn reset(pool: &PgPool) {
    sqlx::query("TRUNCATE TABLE reminders RESTART IDENTITY CASCADE")
        .execute(pool)
        .await
        .expect("truncate reminders");
}

async fn test_app(pool: PgPool, user_id: i64) -> Router {
    let cfg = Config {
        environment: "test".to_string(),
        ..Config::default()
    };
    let mongo_client = mongodb::Client::with_uri_str("mongodb://localhost:27017")
        .await
        .expect("parse mongo uri");
    let mongo = mongo_client.database("life_tracker_test");

    let s3_config = aws_sdk_s3::Config::builder()
        .behavior_version(aws_sdk_s3::config::BehaviorVersion::latest())
        .region(aws_sdk_s3::config::Region::new("us-east-1"))
        .credentials_provider(aws_sdk_s3::config::Credentials::new(
            "test", "test", None, None, "test",
        ))
        .build();
    let images = Arc::new(ImageStore::from_client(
        aws_sdk_s3::Client::from_conf(s3_config),
        "bucket",
        "http://localhost:9000",
        false,
    ));

    let state = AppState::new(
        cfg,
        Connections {
            postgres: pool,
            mongo,
        },
        images,
        AppMetrics::new(),
        life_tracker_backend::auth::AuthConfig::new("test-secret-that-is-long-enough"),
    );

    let protected = life_tracker_backend::domains::reminder::routes().protected;
    let auth = axum::middleware::from_fn(
        move |mut req: axum::extract::Request, next: Next| async move {
            req.extensions_mut().insert(AuthenticatedUser {
                user_id,
                email: "test@example.com".to_string(),
            });
            next.run(req).await
        },
    );

    Router::new()
        .merge(protected)
        .layer(auth)
        .layer(axum::middleware::from_fn(timezone_middleware))
        .with_state(state)
}

async fn call(app: &Router, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let payload = match body {
        Some(value) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(&value).unwrap())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(builder.body(payload).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, value)
}

async fn call_raw(app: &Router, method: Method, uri: &str, raw: &'static [u8]) -> StatusCode {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(raw))
        .unwrap();
    app.clone().oneshot(request).await.unwrap().status()
}

fn reminder_body(title: &str, due_at: DateTime<Utc>) -> Value {
    json!({
        "title": title,
        "description": "task description",
        "dueAt": due_at.to_rfc3339()
    })
}

async fn create_reminder(app: &Router, title: &str, due_at: DateTime<Utc>) -> i64 {
    let (status, body) = call(
        app,
        Method::POST,
        "/reminders",
        Some(reminder_body(title, due_at)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    body["data"]["id"].as_i64().unwrap()
}

// --- Create ----------------------------------------------------------------

#[tokio::test]
async fn create_sets_defaults_and_accepts_explicit_fields() {
    let Some(pool) = pool().await else {
        eprintln!("skipping reminder test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    let due_at = Utc::now() + TimeDelta::hours(48);
    let (status, body) = call(
        &app,
        Method::POST,
        "/reminders",
        Some(reminder_body("Buy groceries", due_at)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["message"], "Reminder created successfully");
    let data = &body["data"];
    assert_eq!(data["title"], "Buy groceries");
    assert_eq!(data["privacyStatus"], "private");
    assert!(data["activeFrom"].is_string());
    assert!(data["completedAt"].is_null());

    let active_from = Utc::now() + TimeDelta::hours(24);
    let (status, body) = call(
        &app,
        Method::POST,
        "/reminders",
        Some(json!({
            "title": "Go to supermarket",
            "dueAt": due_at.to_rfc3339(),
            "activeFrom": active_from.to_rfc3339(),
            "privacyStatus": "public"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["data"]["privacyStatus"], "public");
    let stored = DateTime::parse_from_rfc3339(body["data"]["activeFrom"].as_str().unwrap())
        .unwrap()
        .with_timezone(&Utc);
    // Postgres timestamptz keeps microseconds; compare within 1ms like Go.
    assert!((stored - active_from).abs() < TimeDelta::milliseconds(1));
}

#[tokio::test]
async fn create_validation_and_window_rules() {
    let Some(pool) = pool().await else {
        eprintln!("skipping reminder test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    assert_eq!(
        call_raw(&app, Method::POST, "/reminders", b"invalid json").await,
        StatusCode::BAD_REQUEST
    );

    let due_at = Utc::now() + TimeDelta::hours(48);
    for body in [
        json!({ "dueAt": due_at.to_rfc3339() }),
        json!({ "title": "No deadline" }),
        json!({ "title": "", "dueAt": due_at.to_rfc3339() }),
        json!({
            "title": "Too long",
            "description": "x".repeat(1001),
            "dueAt": due_at.to_rfc3339()
        }),
        json!({
            "title": "Bad privacy",
            "dueAt": due_at.to_rfc3339(),
            "privacyStatus": "secret"
        }),
    ] {
        let (status, error) = call(&app, Method::POST, "/reminders", Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error["error"], "Invalid request");
    }

    // Window must open strictly before the deadline.
    let (status, error) = call(
        &app,
        Method::POST,
        "/reminders",
        Some(json!({
            "title": "Invalid window",
            "dueAt": due_at.to_rfc3339(),
            "activeFrom": (due_at + TimeDelta::hours(24)).to_rfc3339()
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .contains("before the deadline")
    );

    let (status, _) = call(
        &app,
        Method::POST,
        "/reminders",
        Some(json!({
            "title": "Equal window",
            "dueAt": due_at.to_rfc3339(),
            "activeFrom": due_at.to_rfc3339()
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn list_and_fetch_enforce_ownership() {
    let Some(pool) = pool().await else {
        eprintln!("skipping reminder test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;

    let owner = test_app(pool.clone(), 1).await;
    let foreign = test_app(pool.clone(), 2).await;
    let due_at = Utc::now() + TimeDelta::hours(48);
    let id = create_reminder(&owner, "mine", due_at).await;

    let (status, listed) = call(&owner, Method::GET, "/reminders", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["data"][0]["title"], "mine");

    let (status, listed) = call(&foreign, Method::GET, "/reminders", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], 0);

    let (status, _) = call(&foreign, Method::GET, &format!("/reminders/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = call(
        &foreign,
        Method::PUT,
        &format!("/reminders/{id}"),
        Some(json!({ "title": "hijacked" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = call(&owner, Method::GET, &format!("/reminders/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
}

// --- Update / delete -------------------------------------------------------

#[tokio::test]
async fn update_applies_partial_fields_and_validates_window() {
    let Some(pool) = pool().await else {
        eprintln!("skipping reminder test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    let due_at = Utc::now() + TimeDelta::hours(48);
    let id = create_reminder(&app, "original", due_at).await;

    let new_due = Utc::now() + TimeDelta::hours(96);
    let (status, body) = call(
        &app,
        Method::PUT,
        &format!("/reminders/{id}"),
        Some(json!({ "title": "renamed", "dueAt": new_due.to_rfc3339() })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["message"], "Reminder updated successfully");
    assert_eq!(body["data"]["title"], "renamed");
    let stored = DateTime::parse_from_rfc3339(body["data"]["dueAt"].as_str().unwrap())
        .unwrap()
        .with_timezone(&Utc);
    // Postgres timestamptz keeps microseconds; compare within 1ms like Go.
    assert!((stored - new_due).abs() < TimeDelta::milliseconds(1));

    // Empty update returns the unchanged reminder.
    let (status, body) = call(
        &app,
        Method::PUT,
        &format!("/reminders/{id}"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["title"], "renamed");

    // Window after the deadline is rejected.
    let (status, error) = call(
        &app,
        Method::PUT,
        &format!("/reminders/{id}"),
        Some(json!({ "activeFrom": (new_due + TimeDelta::hours(200)).to_rfc3339() })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .contains("before the deadline")
    );

    // Unknown and malformed ids.
    let (status, error) = call(
        &app,
        Method::PUT,
        "/reminders/999",
        Some(json!({ "title": "ghost" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "reminder not found");

    let (status, error) = call(&app, Method::PUT, "/reminders/abc", Some(json!({}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "Invalid reminder ID");
}

#[tokio::test]
async fn delete_removes_the_reminder() {
    let Some(pool) = pool().await else {
        eprintln!("skipping reminder test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    let id = create_reminder(&app, "doomed", Utc::now() + TimeDelta::hours(48)).await;

    let (status, body) = call(&app, Method::DELETE, &format!("/reminders/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["message"], "Reminder deleted successfully");

    let (status, _) = call(&app, Method::GET, &format!("/reminders/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, error) = call(&app, Method::DELETE, "/reminders/999", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "reminder not found");

    let (status, error) = call(&app, Method::DELETE, "/reminders/abc", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "Invalid reminder ID");
}

// --- Completion ------------------------------------------------------------

#[tokio::test]
async fn complete_and_revert_round_trip() {
    let Some(pool) = pool().await else {
        eprintln!("skipping reminder test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    let id = create_reminder(&app, "task", Utc::now() + TimeDelta::hours(48)).await;

    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/reminders/{id}/complete"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["message"], "Reminder completed successfully");
    assert!(body["data"]["completedAt"].is_string());

    // Double completion is rejected.
    let (status, error) = call(
        &app,
        Method::POST,
        &format!("/reminders/{id}/complete"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "reminder already completed");

    let (status, body) = call(
        &app,
        Method::DELETE,
        &format!("/reminders/{id}/complete"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["message"], "Reminder completion reverted successfully");

    let (status, body) = call(&app, Method::GET, &format!("/reminders/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["data"]["completedAt"].is_null());

    // Nothing left to revert.
    let (status, error) = call(
        &app,
        Method::DELETE,
        &format!("/reminders/{id}/complete"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "no completion to revert");
}

#[tokio::test]
async fn locked_reminder_cannot_be_completed() {
    let Some(pool) = pool().await else {
        eprintln!("skipping reminder test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    let due_at = Utc::now() + TimeDelta::hours(48);
    let (status, body) = call(
        &app,
        Method::POST,
        "/reminders",
        Some(json!({
            "title": "Locked task",
            "dueAt": due_at.to_rfc3339(),
            "activeFrom": (Utc::now() + TimeDelta::hours(24)).to_rfc3339()
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = body["data"]["id"].as_i64().unwrap();

    let (status, error) = call(
        &app,
        Method::POST,
        &format!("/reminders/{id}/complete"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "reminder is not active yet");
}

#[tokio::test]
async fn completion_endpoints_validate_ids() {
    let Some(pool) = pool().await else {
        eprintln!("skipping reminder test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    for (method, uri) in [
        (Method::POST, "/reminders/abc/complete"),
        (Method::DELETE, "/reminders/abc/complete"),
    ] {
        let (status, error) = call(&app, method, uri, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error["error"], "Invalid reminder ID");
    }

    let (status, error) = call(&app, Method::POST, "/reminders/999/complete", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "reminder not found");
}
