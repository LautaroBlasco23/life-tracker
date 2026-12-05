//! Time domain tests adapted from the Go suite.
//!
//! DB-backed tests use `TEST_POSTGRES_DSN` and skip when it is unset; they
//! serialize on a process-wide lock because they share `time_records`.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::middleware::Next;
use chrono::{DateTime, TimeDelta, Utc};
use http_body_util::BodyExt;
use life_tracker_backend::auth::AuthenticatedUser;
use life_tracker_backend::config::Config;
use life_tracker_backend::database::{Connections, migrations};
use life_tracker_backend::domains::time::model::TimeRecordRange;
use life_tracker_backend::domains::time::repository::TimeRecordRepository;
use life_tracker_backend::infrastructure::metrics::AppMetrics;
use life_tracker_backend::infrastructure::s3::ImageStore;
use life_tracker_backend::middleware::timezone_middleware;
use life_tracker_backend::server::AppState;
use life_tracker_backend::testing;
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tokio::sync::Mutex;
use tower::ServiceExt;

static DB_LOCK: Mutex<()> = Mutex::const_new(());

async fn test_pool() -> Option<PgPool> {
    let dsn = testing::test_postgres_dsn()?;
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&dsn)
        .await
        .ok()?;
    migrations::run(&pool).await.ok()?;
    Some(pool)
}

async fn reset(pool: &PgPool) {
    sqlx::query("TRUNCATE TABLE time_records RESTART IDENTITY CASCADE")
        .execute(pool)
        .await
        .expect("truncate time_records");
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

    let protected = life_tracker_backend::domains::time::routes().protected;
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

async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    timezone: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let payload = match body {
        Some(value) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(&value).unwrap())
        }
        None => Body::empty(),
    };
    if let Some(tz) = timezone {
        builder = builder.header("x-timezone", tz);
    }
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

fn record_body(category: &str, description: &str, minutes: i64) -> Value {
    json!({
        "category": category,
        "description": description,
        "durationMinutes": minutes
    })
}

async fn seed(
    pool: &PgPool,
    user_id: i64,
    category: &str,
    description: &str,
    minutes: i64,
    created_at: DateTime<Utc>,
) {
    sqlx::query(
        "INSERT INTO time_records (user_id, category, description, duration_minutes, created_at, updated_at) \
         VALUES ($1,$2,$3,$4,$5,$5)",
    )
    .bind(user_id)
    .bind(category)
    .bind(description)
    .bind(minutes)
    .bind(created_at)
    .execute(pool)
    .await
    .expect("seed time record");
}

// --- HTTP CRUD -------------------------------------------------------------

#[tokio::test]
async fn http_crud_matches_go_contract() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping time test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(&pool).await;
    let app = test_app(pool.clone(), 1).await;

    let (status, created) = call(
        &app,
        Method::POST,
        "/time-records",
        Some(record_body("Work", "Completed docs", 120)),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["message"], "Time record created successfully");
    assert_eq!(created["data"]["category"], "Work");
    assert_eq!(created["data"]["durationMinutes"], 120);
    let id = created["data"]["id"].as_i64().unwrap();

    let (status, listed) = call(&app, Method::GET, "/time-records", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["message"], "Time records retrieved successfully");
    assert_eq!(listed["count"], 1);

    let (status, fetched) = call(
        &app,
        Method::GET,
        &format!("/time-records/{id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched["data"]["description"], "Completed docs");

    let (status, updated) = call(
        &app,
        Method::PUT,
        &format!("/time-records/{id}"),
        Some(json!({ "category": "Study", "durationMinutes": 90 })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["data"]["category"], "Study");
    assert_eq!(updated["data"]["durationMinutes"], 90);
    assert_eq!(updated["data"]["description"], "Completed docs");

    let (status, deleted) = call(
        &app,
        Method::DELETE,
        &format!("/time-records/{id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(deleted["message"], "Time record deleted successfully");

    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/time-records/{id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn http_validation_errors() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping time test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(&pool).await;
    let app = test_app(pool.clone(), 1).await;

    assert_eq!(
        call_raw(&app, Method::POST, "/time-records", b"invalid json").await,
        StatusCode::BAD_REQUEST
    );

    for body in [
        json!({ "description": "desc", "durationMinutes": 60 }),
        json!({ "category": "Work", "durationMinutes": 60 }),
        json!({ "category": "Work", "description": "desc" }),
        record_body("Work", "desc", 0),
        record_body("Work", "desc", -10),
        record_body("", "desc", 60),
        record_body("Work", "", 60),
        record_body(&"x".repeat(101), "desc", 60),
    ] {
        let (status, error) = call(&app, Method::POST, "/time-records", Some(body), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error["error"], "Invalid request");
    }

    let (status, error) = call(&app, Method::GET, "/time-records/abc", None, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "Invalid record ID");

    let (status, error) = call(
        &app,
        Method::PUT,
        "/time-records/9999",
        Some(json!({})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "time record not found");

    let (status, error) = call(&app, Method::DELETE, "/time-records/9999", None, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "time record not found");
}

#[tokio::test]
async fn ownership_isolation() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping time test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(&pool).await;

    let owner = test_app(pool.clone(), 1).await;
    let foreign = test_app(pool.clone(), 2).await;

    let (_, created) = call(
        &owner,
        Method::POST,
        "/time-records",
        Some(record_body("Secret", "private", 60)),
        None,
    )
    .await;
    let id = created["data"]["id"].as_i64().unwrap();

    let (status, _) = call(
        &foreign,
        Method::GET,
        &format!("/time-records/{id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = call(
        &foreign,
        Method::DELETE,
        &format!("/time-records/{id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, listed) = call(&foreign, Method::GET, "/time-records", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], 0);

    let (status, _) = call(
        &owner,
        Method::GET,
        &format!("/time-records/{id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

// --- Filters ---------------------------------------------------------------

#[tokio::test]
async fn list_is_ordered_newest_first_and_supports_category_filter() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping time test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(&pool).await;

    let now = Utc::now();
    seed(&pool, 1, "Work", "old work", 60, now - TimeDelta::hours(2)).await;
    seed(
        &pool,
        1,
        "Study",
        "new study",
        30,
        now - TimeDelta::hours(1),
    )
    .await;
    seed(&pool, 1, "Work", "newest work", 90, now).await;
    seed(&pool, 2, "Work", "foreign", 90, now).await;

    let app = test_app(pool.clone(), 1).await;

    let (status, listed) = call(&app, Method::GET, "/time-records", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], 3);
    let categories: Vec<&str> = listed["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["category"].as_str().unwrap())
        .collect();
    assert_eq!(categories, vec!["Work", "Study", "Work"]);
    assert_eq!(listed["data"][0]["description"], "newest work");

    let (status, filtered) =
        call(&app, Method::GET, "/time-records?category=Work", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(filtered["count"], 2);
    for record in filtered["data"].as_array().unwrap() {
        assert_eq!(record["category"], "Work");
    }
}

#[tokio::test]
async fn month_and_year_filter_uses_the_request_timezone() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping time test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(&pool).await;

    let at = |value: &str| {
        DateTime::parse_from_rfc3339(value)
            .unwrap()
            .with_timezone(&Utc)
    };
    // New York: Jan 1 2024 starts at 05:00Z and Feb 1 2024 starts at 05:00Z.
    seed(
        &pool,
        1,
        "A",
        "before January",
        1,
        at("2024-01-01T03:00:00Z"),
    )
    .await;
    seed(
        &pool,
        1,
        "B",
        "early January",
        1,
        at("2024-01-01T06:00:00Z"),
    )
    .await;
    seed(&pool, 1, "C", "late January", 1, at("2024-02-01T03:00:00Z")).await;
    seed(&pool, 1, "D", "February", 1, at("2024-02-01T06:00:00Z")).await;

    let app = test_app(pool.clone(), 1).await;
    let (status, listed) = call(
        &app,
        Method::GET,
        "/time-records?month=1&year=2024",
        None,
        Some("America/New_York"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], 2);
    let categories: Vec<&str> = listed["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["category"].as_str().unwrap())
        .collect();
    assert_eq!(categories, vec!["C", "B"]);
}

#[tokio::test]
async fn explicit_date_range_covers_whole_local_days_across_dst() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping time test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(&pool).await;

    let at = |value: &str| {
        DateTime::parse_from_rfc3339(value)
            .unwrap()
            .with_timezone(&Utc)
    };
    // 2024-03-10 is the US spring-forward day: local midnight is 05:00Z and
    // local end of day is 2024-03-11T03:59:59.999Z.
    seed(&pool, 1, "A", "before", 1, at("2024-03-10T04:30:00Z")).await;
    seed(&pool, 1, "B", "start", 1, at("2024-03-10T05:30:00Z")).await;
    seed(&pool, 1, "C", "end", 1, at("2024-03-11T03:30:00Z")).await;
    seed(&pool, 1, "D", "after", 1, at("2024-03-11T04:30:00Z")).await;

    let app = test_app(pool.clone(), 1).await;
    let (status, listed) = call(
        &app,
        Method::GET,
        "/time-records?start_date=2024-03-10&end_date=2024-03-10",
        None,
        Some("America/New_York"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], 2);
    let categories: Vec<&str> = listed["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["category"].as_str().unwrap())
        .collect();
    assert_eq!(categories, vec!["C", "B"]);
}

#[tokio::test]
async fn invalid_month_year_and_dates_are_ignored() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping time test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(&pool).await;
    seed(&pool, 1, "Work", "recent", 60, Utc::now()).await;

    let app = test_app(pool.clone(), 1).await;
    for query in [
        "?month=13",
        "?year=1800",
        "?start_date=not-a-date",
        "?end_date=2024-02-30",
    ] {
        let (status, listed) = call(
            &app,
            Method::GET,
            &format!("/time-records{query}"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed["count"], 1, "query {query}");
    }
}

#[tokio::test]
async fn empty_list_serializes_as_an_array() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping time test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(&pool).await;
    let app = test_app(pool.clone(), 1).await;

    let (status, listed) = call(&app, Method::GET, "/time-records", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], 0);
    assert_eq!(listed["data"], json!([]));
}

// --- Statistics ------------------------------------------------------------

#[tokio::test]
async fn stats_aggregate_per_user() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping time test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(&pool).await;

    let now = Utc::now();
    seed(&pool, 104, "study", "Books", 120, now).await;
    seed(&pool, 104, "study", "Courses", 60, now).await;
    seed(&pool, 104, "gym", "Lifting", 45, now).await;
    seed(&pool, 999, "study", "Other user", 999, now).await;

    let app = test_app(pool.clone(), 104).await;
    let (status, body) = call(&app, Method::GET, "/time-records/stats", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["message"], "Time stats retrieved successfully");
    let data = &body["data"];
    assert_eq!(data["totalMinutes"], 225);
    assert_eq!(data["recordCount"], 3);
    assert_eq!(data["topCategory"], "study");
    assert_eq!(data["topCategoryMinutes"], 180);
    assert_eq!(data["categoryTotals"]["study"], 180);
    assert_eq!(data["categoryTotals"]["gym"], 45);
}

#[tokio::test]
async fn stats_without_records_are_zeroed() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping time test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(&pool).await;
    let app = test_app(pool.clone(), 888).await;

    let (status, body) = call(&app, Method::GET, "/time-records/stats", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["totalMinutes"], 0);
    assert_eq!(body["data"]["recordCount"], 0);
    assert_eq!(body["data"]["topCategory"], "");
    assert_eq!(body["data"]["categoryTotals"], json!({}));
}

// --- Repository queries ----------------------------------------------------

#[tokio::test]
async fn repository_filtering_respects_user_category_and_range() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping time test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(&pool).await;

    let at = |value: &str| {
        DateTime::parse_from_rfc3339(value)
            .unwrap()
            .with_timezone(&Utc)
    };
    seed(&pool, 1, "Work", "old work", 60, at("2024-03-10T12:00:00Z")).await;
    seed(&pool, 1, "Work", "new work", 90, at("2024-03-15T10:00:00Z")).await;
    seed(&pool, 1, "Study", "study", 30, at("2024-03-15T11:00:00Z")).await;
    seed(&pool, 2, "Work", "foreign", 999, at("2024-03-15T10:00:00Z")).await;

    let repo = TimeRecordRepository::new(pool.clone());
    let range = TimeRecordRange {
        start: Some(at("2024-03-11T00:00:00Z")),
        end: Some(at("2024-03-16T00:00:00Z")),
    };

    let rows = repo.find_by_user_id(1, "Work", &range).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].description.as_deref(), Some("new work"));

    let rows = repo
        .find_by_user_id(1, "", &TimeRecordRange::default())
        .await
        .unwrap();
    assert_eq!(rows.len(), 3);

    let all = repo.find_all_by_user_id(1).await.unwrap();
    assert_eq!(all.len(), 3);
}
