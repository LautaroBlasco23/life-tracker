//! Calendar domain tests adapted from the Go suite.
//!
//! DB-backed tests use `TEST_POSTGRES_DSN` and skip when it is unset; they
//! serialize on a process-wide lock because they share `calendar_events`.
//! Pure recurrence tests run everywhere.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::middleware::Next;
use chrono::{DateTime, TimeDelta, Timelike, Utc};
use chrono_tz::Tz;
use http_body_util::BodyExt;
use life_tracker_backend::auth::AuthenticatedUser;
use life_tracker_backend::config::Config;
use life_tracker_backend::database::{Connections, migrations};
use life_tracker_backend::domains::calendar::dto::{
    CalendarRecurrenceRequest, CreateCalendarEventRequest, RECURRENCE_RULE_WEEKLY,
};
use life_tracker_backend::domains::calendar::recurrence::build_occurrences;
use life_tracker_backend::domains::calendar::repository::CalendarEventRepository;
use life_tracker_backend::domains::calendar::service::CalendarService;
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
    sqlx::query("TRUNCATE TABLE calendar_events RESTART IDENTITY CASCADE")
        .execute(pool)
        .await
        .expect("truncate calendar_events");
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

    let protected = life_tracker_backend::domains::calendar::routes().protected;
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

fn event_body(title: &str, start: &str, end: &str) -> Value {
    json!({
        "title": title,
        "description": "B2 conversation",
        "category": "Study",
        "startAt": start,
        "endAt": end
    })
}

fn recurrence_body(until: &str) -> Value {
    json!({
        "title": "English class",
        "category": "Study",
        "startAt": "2026-10-19T10:00:00Z",
        "endAt": "2026-10-19T12:00:00Z",
        "recurrence": { "rule": "weekly", "until": until }
    })
}

fn monday() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-10-19T10:00:00Z")
        .unwrap()
        .with_timezone(&Utc)
}

fn service(pool: &PgPool) -> CalendarService {
    CalendarService::new(CalendarEventRepository::new(pool.clone()))
}

fn weekly_request(start: DateTime<Utc>, until: DateTime<Utc>) -> CreateCalendarEventRequest {
    CreateCalendarEventRequest {
        title: "English class".into(),
        description: String::new(),
        category: "Study".into(),
        start_at: start,
        end_at: start + TimeDelta::hours(2),
        recurrence: Some(CalendarRecurrenceRequest {
            rule: RECURRENCE_RULE_WEEKLY.into(),
            interval: Some(1),
            until: Some(until),
            weekdays: None,
        }),
    }
}

// --- HTTP CRUD -------------------------------------------------------------

#[tokio::test]
async fn http_crud_and_envelopes() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;

    let app = test_app(pool.clone(), 1).await;

    let (status, created) = call(
        &app,
        Method::POST,
        "/calendar-events",
        Some(event_body(
            "English class",
            "2026-10-19T10:00:00Z",
            "2026-10-19T12:00:00Z",
        )),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["message"], "Calendar event created successfully");
    assert_eq!(created["data"]["title"], "English class");
    let event_id = created["data"]["id"].as_i64().unwrap();
    assert!(event_id > 0);

    let (status, listed) = call(&app, Method::GET, "/calendar-events", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["message"], "Calendar events retrieved successfully");
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["data"][0]["id"], event_id);

    let (status, fetched) = call(
        &app,
        Method::GET,
        &format!("/calendar-events/{event_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched["data"]["category"], "Study");

    let (status, updated) = call(
        &app,
        Method::PUT,
        &format!("/calendar-events/{event_id}"),
        Some(json!({ "title": "renamed" })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["data"]["title"], "renamed");

    let (status, deleted) = call(
        &app,
        Method::DELETE,
        &format!("/calendar-events/{event_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(deleted["message"], "Calendar event deleted successfully");

    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/calendar-events/{event_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn http_validation_and_errors() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    // Malformed JSON.
    assert_eq!(
        call_raw(&app, Method::POST, "/calendar-events", b"invalid json").await,
        StatusCode::BAD_REQUEST
    );

    // Missing title.
    let (status, _) = call(
        &app,
        Method::POST,
        "/calendar-events",
        Some(json!({
            "category": "Study",
            "startAt": "2026-10-19T10:00:00Z",
            "endAt": "2026-10-19T12:00:00Z"
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Zero-length interval.
    let (status, body) = call(
        &app,
        Method::POST,
        "/calendar-events",
        Some(event_body(
            "English class",
            "2026-10-19T10:00:00Z",
            "2026-10-19T10:00:00Z",
        )),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "end must be after start");

    // Half range and invalid bounds.
    let (status, body) = call(
        &app,
        Method::GET,
        "/calendar-events?from=2026-10-19T00:00:00Z",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "from and to must be provided together");

    let (status, body) = call(
        &app,
        Method::GET,
        "/calendar-events?from=not-a-date&to=2026-10-26T00:00:00Z",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "Invalid from");

    // Invalid and unknown ids.
    let (status, body) = call(&app, Method::GET, "/calendar-events/abc", None, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "Invalid event ID");
    let (status, _) = call(&app, Method::GET, "/calendar-events/999", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn http_range_returns_only_overlapping_events() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    for (title, start, end) in [
        ("inside", "2026-10-19T10:00:00Z", "2026-10-19T12:00:00Z"),
        ("outside", "2026-10-27T10:00:00Z", "2026-10-27T12:00:00Z"),
        // Crosses the start boundary (end after from, start before from).
        ("crossing", "2026-10-18T23:00:00Z", "2026-10-19T01:00:00Z"),
        // Touches the range boundary exactly and must be excluded.
        ("touching", "2026-10-26T00:00:00Z", "2026-10-26T02:00:00Z"),
    ] {
        let (status, _) = call(
            &app,
            Method::POST,
            "/calendar-events",
            Some(event_body(title, start, end)),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }

    let (status, body) = call(
        &app,
        Method::GET,
        "/calendar-events?from=2026-10-19T00:00:00Z&to=2026-10-26T00:00:00Z",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["count"], 2);
    let titles: Vec<&str> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, vec!["crossing", "inside"]);
}

#[tokio::test]
async fn ownership_is_enforced() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;

    let owner = test_app(pool.clone(), 10).await;
    let foreign = test_app(pool.clone(), 11).await;

    let (status, created) = call(
        &owner,
        Method::POST,
        "/calendar-events",
        Some(event_body(
            "mine",
            "2026-10-19T10:00:00Z",
            "2026-10-19T12:00:00Z",
        )),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = created["data"]["id"].as_i64().unwrap();

    let (status, _) = call(
        &foreign,
        Method::GET,
        &format!("/calendar-events/{id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = call(
        &foreign,
        Method::PUT,
        &format!("/calendar-events/{id}"),
        Some(json!({ "title": "hijacked" })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "calendar event not found");

    let (status, body) = call(
        &foreign,
        Method::DELETE,
        &format!("/calendar-events/{id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "calendar event not found");

    let (status, listed) = call(&foreign, Method::GET, "/calendar-events", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], 0);

    let (status, _) = call(
        &owner,
        Method::GET,
        &format!("/calendar-events/{id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

// --- Weekly recurrence -----------------------------------------------------

#[tokio::test]
async fn weekly_recurrence_materializes_every_occurrence() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    let (status, created) = call(
        &app,
        Method::POST,
        "/calendar-events",
        Some(recurrence_body("2026-11-09T10:00:00Z")),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let series_id = created["data"]["seriesId"].as_str().unwrap().to_string();
    assert_eq!(series_id.len(), 32);
    assert_eq!(created["data"]["recurrenceRule"], "weekly");
    assert_eq!(created["data"]["occurrenceIndex"], 0);
    assert_eq!(created["data"]["recurrenceInterval"], 1);
    assert_eq!(created["data"]["recurrenceWeekdays"], "monday");

    let (status, listed) = call(&app, Method::GET, "/calendar-events", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], 4);
    let events = listed["data"].as_array().unwrap();
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event["seriesId"], series_id);
        assert_eq!(event["occurrenceIndex"], index as i64);
        let expected = monday() + TimeDelta::days(7 * index as i64);
        let actual = DateTime::parse_from_rfc3339(event["startAt"].as_str().unwrap())
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(actual, expected);
    }
}

#[tokio::test]
async fn recurrence_until_boundary_is_inclusive() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;

    let start = monday();
    let third = start + TimeDelta::days(14);

    let svc = service(pool);
    let inclusive = weekly_request(start, third);
    let created = svc.create_event(81, &inclusive, Tz::UTC).await.unwrap();
    assert!(created.series_id.is_some());
    let events = svc.get_events(81, &Default::default()).await.unwrap();
    assert_eq!(events.len(), 3);

    let exclusive = weekly_request(start, third - TimeDelta::seconds(1));
    svc.create_event(82, &exclusive, Tz::UTC).await.unwrap();
    let events = svc.get_events(82, &Default::default()).await.unwrap();
    assert_eq!(events.len(), 2);
}

#[tokio::test]
async fn recurrence_cap_rejects_the_whole_series() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    // 100 occurrences fit in the cap.
    let start = monday();
    let hundred = start + TimeDelta::days(99 * 7);
    let (status, _) = call(
        &app,
        Method::POST,
        "/calendar-events",
        Some(recurrence_body(&hundred.to_rfc3339())),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // The 101st occurrence rejects the whole series, leaving no partial rows.
    let (status, body) = call(
        &app,
        Method::POST,
        "/calendar-events",
        Some(recurrence_body("2028-10-16T10:00:00Z")),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("maximum of 100 occurrences")
    );

    let (status, listed) = call(&app, Method::GET, "/calendar-events", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], 100);
}

#[tokio::test]
async fn recurrence_validation_messages() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let svc = service(pool);
    let start = monday();

    let cases = [
        (
            CalendarRecurrenceRequest {
                rule: RECURRENCE_RULE_WEEKLY.into(),
                interval: None,
                until: None,
                weekdays: None,
            },
            "until is required",
        ),
        (
            CalendarRecurrenceRequest {
                rule: "daily".into(),
                interval: None,
                until: Some(start),
                weekdays: None,
            },
            "unsupported recurrence rule",
        ),
        (
            CalendarRecurrenceRequest {
                rule: RECURRENCE_RULE_WEEKLY.into(),
                interval: None,
                until: Some(start - TimeDelta::hours(1)),
                weekdays: None,
            },
            "until must not be before",
        ),
        (
            CalendarRecurrenceRequest {
                rule: RECURRENCE_RULE_WEEKLY.into(),
                interval: Some(0),
                until: Some(start),
                weekdays: None,
            },
            "interval must be between 1 and 52 weeks",
        ),
        (
            CalendarRecurrenceRequest {
                rule: RECURRENCE_RULE_WEEKLY.into(),
                interval: Some(53),
                until: Some(start),
                weekdays: None,
            },
            "interval must be between 1 and 52 weeks",
        ),
        (
            CalendarRecurrenceRequest {
                rule: RECURRENCE_RULE_WEEKLY.into(),
                interval: None,
                until: Some(start),
                weekdays: Some(vec!["funday".into()]),
            },
            "unsupported recurrence weekday",
        ),
    ];

    for (index, (recurrence, expected)) in cases.into_iter().enumerate() {
        let mut req = weekly_request(start, start);
        req.recurrence = Some(recurrence);
        let error = svc.create_event(82, &req, Tz::UTC).await.unwrap_err();
        assert!(
            error.contains(expected),
            "case {index}: expected {expected:?} in {error:?}"
        );
    }

    let events = svc.get_events(82, &Default::default()).await.unwrap();
    assert!(events.is_empty());
}

#[tokio::test]
async fn multi_weekday_series_echoes_normalized_days() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let svc = service(pool);

    let start = monday();
    let until = start + TimeDelta::days(27);
    let mut req = weekly_request(start, until);
    req.recurrence.as_mut().unwrap().weekdays = Some(vec![
        "friday".into(),
        "wednesday".into(),
        "monday".into(),
        "monday".into(),
    ]);

    let created = svc.create_event(88, &req, Tz::UTC).await.unwrap();
    assert_eq!(
        created.recurrence_weekdays.as_deref(),
        Some("monday,wednesday,friday")
    );

    let events = svc.get_events(88, &Default::default()).await.unwrap();
    assert_eq!(events.len(), 12);
    let offsets = [0, 2, 4];
    for (index, event) in events.iter().enumerate() {
        let expected = start + TimeDelta::days(((index / 3) * 7 + offsets[index % 3]) as i64);
        assert_eq!(event.start_at, expected);
    }
}

#[tokio::test]
async fn series_update_and_delete_scopes() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    let (status, created) = call(
        &app,
        Method::POST,
        "/calendar-events",
        Some(recurrence_body("2026-11-09T10:00:00Z")),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = created["data"]["id"].as_i64().unwrap();

    // Occurrence scope touches a single row.
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/calendar-events/{id}"),
        Some(json!({ "title": "Only this one", "scope": "occurrence" })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, listed) = call(&app, Method::GET, "/calendar-events", None, None).await;
    assert_eq!(listed["data"][0]["title"], "Only this one");
    assert_eq!(listed["data"][1]["title"], "English class");

    // Series scope touches every occurrence.
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/calendar-events/{id}"),
        Some(json!({ "title": "Whole series", "scope": "series" })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, listed) = call(&app, Method::GET, "/calendar-events", None, None).await;
    assert_eq!(listed["count"], 4);
    for event in listed["data"].as_array().unwrap() {
        assert_eq!(event["title"], "Whole series");
    }

    // A new start shifts the whole series and applies the new duration.
    let new_start = monday() + TimeDelta::hours(1);
    let new_end = new_start + TimeDelta::hours(2);
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/calendar-events/{id}"),
        Some(json!({
            "startAt": new_start.to_rfc3339(),
            "endAt": new_end.to_rfc3339(),
            "scope": "series"
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, listed) = call(&app, Method::GET, "/calendar-events", None, None).await;
    for (index, event) in listed["data"].as_array().unwrap().iter().enumerate() {
        let expected = new_start + TimeDelta::days(7 * index as i64);
        let actual = DateTime::parse_from_rfc3339(event["startAt"].as_str().unwrap())
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(actual, expected);
        let end = DateTime::parse_from_rfc3339(event["endAt"].as_str().unwrap())
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(end, expected + TimeDelta::hours(2));
    }

    // Delete with scope=series removes every occurrence.
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/calendar-events/{id}?scope=series"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, listed) = call(&app, Method::GET, "/calendar-events", None, None).await;
    assert_eq!(listed["count"], 0);
}

#[tokio::test]
async fn invalid_delete_scope_is_rejected() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;

    let (_, created) = call(
        &app,
        Method::POST,
        "/calendar-events",
        Some(event_body(
            "to delete",
            "2026-10-19T10:00:00Z",
            "2026-10-19T12:00:00Z",
        )),
        None,
    )
    .await;
    let id = created["data"]["id"].as_i64().unwrap();

    let (status, body) = call(
        &app,
        Method::DELETE,
        &format!("/calendar-events/{id}?scope=everything"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "Invalid scope");

    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/calendar-events/{id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn series_scope_on_a_single_event_behaves_like_an_occurrence() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let svc = service(pool);

    let req = CreateCalendarEventRequest {
        title: "single".into(),
        description: String::new(),
        category: "Study".into(),
        start_at: monday(),
        end_at: monday() + TimeDelta::hours(2),
        recurrence: None,
    };
    let created = svc.create_event(90, &req, Tz::UTC).await.unwrap();
    assert!(created.series_id.is_none());

    let update = life_tracker_backend::domains::calendar::dto::UpdateCalendarEventRequest {
        title: Some("Renamed".into()),
        scope: "series".into(),
        ..Default::default()
    };
    let updated = svc.update_event(90, created.id, &update).await.unwrap();
    assert_eq!(updated.title, "Renamed");

    svc.delete_event(90, created.id, "series").await.unwrap();
    assert!(svc.get_event(90, created.id).await.is_err());
}

// --- Timezone / DST --------------------------------------------------------

#[tokio::test]
async fn recurrence_keeps_local_time_across_dst() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;
    let app = test_app(pool.clone(), 1).await;
    let tz: Tz = "America/New_York".parse().unwrap();

    let start = DateTime::parse_from_rfc3339("2026-03-02T15:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let until = start + TimeDelta::days(21);
    let body = json!({
        "title": "English class",
        "category": "Study",
        "startAt": start.to_rfc3339(),
        "endAt": (start + TimeDelta::hours(2)).to_rfc3339(),
        "recurrence": { "rule": "weekly", "until": until.to_rfc3339() }
    });

    let (status, created) = call(
        &app,
        Method::POST,
        "/calendar-events",
        Some(body),
        Some("America/New_York"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(created["data"]["seriesId"].is_string());

    let (status, listed) = call(&app, Method::GET, "/calendar-events", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let events = listed["data"].as_array().unwrap();
    assert_eq!(events.len(), 4);
    for event in events {
        let instant = DateTime::parse_from_rfc3339(event["startAt"].as_str().unwrap())
            .unwrap()
            .with_timezone(&Utc);
        let local = instant.with_timezone(&tz);
        assert_eq!(local.hour(), 10);
        assert_eq!(local.minute(), 0);
    }
    let first = DateTime::parse_from_rfc3339(events[0]["startAt"].as_str().unwrap())
        .unwrap()
        .with_timezone(&Utc);
    let second = DateTime::parse_from_rfc3339(events[1]["startAt"].as_str().unwrap())
        .unwrap()
        .with_timezone(&Utc);
    assert_eq!(first.hour(), 15);
    assert_eq!(second.hour(), 14);
}

#[tokio::test]
async fn pure_recurrence_rejects_empty_explicit_weekday_window() {
    let start = monday();
    let mut req = weekly_request(start, start);
    req.recurrence.as_mut().unwrap().weekdays = Some(vec!["friday".into()]);
    let (occurrences, weekdays) = build_occurrences(&req, Tz::UTC).unwrap();
    assert!(occurrences.is_empty());
    assert_eq!(weekdays, vec!["friday"]);
}

// --- Repository queries ----------------------------------------------------

#[tokio::test]
async fn repository_series_queries_are_ordered_and_scoped() {
    let Some(pool) = pool().await else {
        eprintln!("skipping calendar test: TEST_POSTGRES_DSN is not set");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    reset(pool).await;

    let start = monday();
    let svc = service(pool);
    let created = svc
        .create_event(
            40,
            &weekly_request(start, start + TimeDelta::days(21)),
            Tz::UTC,
        )
        .await
        .unwrap();
    let series_id = created.series_id.clone().unwrap();

    let repo = CalendarEventRepository::new(pool.clone());
    let occurrences = repo.find_by_series(40, &series_id).await.unwrap();
    assert_eq!(occurrences.len(), 4);
    for (index, occurrence) in occurrences.iter().enumerate() {
        assert_eq!(occurrence.occurrence_index, Some(index as i32));
        assert_eq!(
            occurrence.start_at,
            start + TimeDelta::days(7 * index as i64)
        );
    }

    // Another user cannot soft-delete the series.
    assert_eq!(repo.delete_series(41, &series_id).await.unwrap(), 0);
    assert_eq!(repo.delete_series(40, &series_id).await.unwrap(), 4);
    assert!(
        repo.find_by_series(40, &series_id)
            .await
            .unwrap()
            .is_empty()
    );
}

// --- OpenAPI ---------------------------------------------------------------

#[test]
fn openapi_documents_every_calendar_time_and_reminder_operation() {
    let document = life_tracker_backend::server::openapi::build_openapi(&[
        life_tracker_backend::domains::calendar::routes(),
        life_tracker_backend::domains::time::routes(),
        life_tracker_backend::domains::reminder::routes(),
    ]);
    let json = serde_json::to_value(&document).unwrap();

    let expected: [(&str, &[&str]); 8] = [
        ("/api/calendar-events", &["get", "post"]),
        ("/api/calendar-events/{id}", &["delete", "get", "put"]),
        ("/api/time-records", &["get", "post"]),
        ("/api/time-records/stats", &["get"]),
        ("/api/time-records/{id}", &["delete", "get", "put"]),
        ("/api/reminders", &["get", "post"]),
        ("/api/reminders/{id}", &["delete", "get", "put"]),
        ("/api/reminders/{id}/complete", &["delete", "post"]),
    ];

    let paths = json["paths"].as_object().unwrap();
    // The foundation document contributes /health; the three domains add 8.
    assert_eq!(paths.len(), expected.len() + 1);
    assert!(json["paths"]["/health"].is_object());
    let mut operations = 0;
    for (path, methods) in expected {
        for method in methods {
            assert!(
                json["paths"][path][method].is_object(),
                "missing OpenAPI operation {method} {path}"
            );
            assert_eq!(
                json["paths"][path][method]["security"][0]["bearer_auth"],
                json!([]),
                "operation {method} {path} must declare bearer auth"
            );
            operations += 1;
        }
    }
    assert_eq!(
        operations, 18,
        "5 calendar + 6 time + 7 reminder operations"
    );

    for schema in [
        "CalendarEventResponse",
        "CreateCalendarEventRequest",
        "TimeRecordResponse",
        "TimeStatsResponse",
        "CreateReminderRequest",
        "ReminderResponse",
    ] {
        assert!(
            json["components"]["schemas"][schema].is_object(),
            "missing OpenAPI schema {schema}"
        );
    }
}
