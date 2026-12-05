//! Integration tests for the data export/import endpoints.
//!
//! They run only when `TEST_POSTGRES_DSN` and `TEST_MONGO_URI` are set (the
//! same `TEST_*` helpers the foundation suite uses) and serialise themselves
//! because the databases are shared between tests.

use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use chrono::{DateTime, Utc};
use http_body_util::BodyExt;
use life_tracker_backend::auth::AuthConfig;
use life_tracker_backend::config::Config;
use life_tracker_backend::database::Connections;
use life_tracker_backend::domains::data;
use life_tracker_backend::infrastructure::metrics::AppMetrics;
use life_tracker_backend::infrastructure::s3::ImageStore;
use life_tracker_backend::server::{self, AppState};
use life_tracker_backend::testing::{self, TestDatabases};
use mongodb::bson::{Document, doc, oid::ObjectId};
use rust_xlsxwriter::Workbook as XlsxWriter;
use serde_json::Value;
use sqlx::PgPool;
use tokio::sync::{Mutex, MutexGuard};
use tower::ServiceExt;

const USER_A: i64 = 9_400_001;
const USER_B: i64 = 9_400_002;
const USER_C: i64 = 9_400_003;

const MATHERS: &[&str] = &[
    "_meta",
    "activities",
    "time_records",
    "calendar_events",
    "notes",
    "routines",
    "routine_activities",
    "activity_records",
    "transactions",
    "payments",
];

const HEADERS: &[(&str, &[&str])] = &[
    (
        "activities",
        &[
            "id",
            "user_id",
            "title",
            "description",
            "frequency",
            "day_frequency",
            "day_time",
            "privacy_status",
            "completion_amount",
            "is_active",
            "created_at",
            "updated_at",
            "deleted_at",
        ],
    ),
    (
        "time_records",
        &[
            "id",
            "user_id",
            "category",
            "description",
            "duration_minutes",
            "created_at",
            "updated_at",
            "deleted_at",
        ],
    ),
    (
        "calendar_events",
        &[
            "created_at",
            "updated_at",
            "deleted_at",
            "title",
            "description",
            "category",
            "id",
            "user_id",
            "start_at",
            "end_at",
            "series_id",
            "occurrence_index",
            "recurrence_rule",
            "recurrence_until",
            "recurrence_interval",
            "recurrence_weekdays",
        ],
    ),
    (
        "notes",
        &[
            "id",
            "user_id",
            "title",
            "content",
            "created_at",
            "updated_at",
            "deleted_at",
        ],
    ),
    (
        "routines",
        &[
            "id",
            "user_id",
            "title",
            "description",
            "privacy_status",
            "created_at",
            "updated_at",
            "deleted_at",
        ],
    ),
    (
        "routine_activities",
        &["routine_id", "activity_id", "position"],
    ),
    (
        "activity_records",
        &[
            "id",
            "user_id",
            "activity_id",
            "completion_date",
            "notes",
            "created_at",
        ],
    ),
    (
        "transactions",
        &[
            "id",
            "user_id",
            "type",
            "frequency",
            "payment_frequency",
            "amount",
            "category",
            "description",
            "date",
            "created_at",
            "updated_at",
        ],
    ),
    (
        "payments",
        &[
            "id",
            "user_id",
            "transaction_id",
            "amount",
            "date",
            "created_at",
        ],
    ),
];

static DB_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

async fn db_lock() -> MutexGuard<'static, ()> {
    DB_LOCK.get_or_init(|| Mutex::new(())).lock().await
}

fn at(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .unwrap()
        .with_timezone(&Utc)
}

fn bson_dt(value: &str) -> mongodb::bson::DateTime {
    mongodb::bson::DateTime::from_millis(at(value).timestamp_millis())
}

async fn test_app(dbs: &TestDatabases) -> (Router, AuthConfig) {
    let cfg = Config {
        environment: "test".to_string(),
        ..Config::default()
    };
    let images = Arc::new(ImageStore::new(&cfg).await.expect("image store"));
    let auth = AuthConfig::new("integration-test-secret-that-is-long-enough");
    let state = AppState::new(
        cfg,
        Connections {
            postgres: dbs.postgres.clone(),
            mongo: dbs.mongo.clone(),
        },
        images,
        AppMetrics::new(),
        auth.clone(),
    );
    (server::build_router(state, vec![data::routes()]), auth)
}

fn access_token(auth: &AuthConfig, user_id: i64) -> String {
    life_tracker_backend::auth::issue_token(
        auth,
        user_id,
        "user@example.test",
        "access",
        Duration::from_secs(3600),
    )
    .unwrap()
}

async fn reset_users(dbs: &TestDatabases, users: &[i64]) {
    for user in users {
        sqlx::query(
            "DELETE FROM routine_activities WHERE routine_id IN \
             (SELECT id FROM routines WHERE user_id = $1)",
        )
        .bind(user)
        .execute(&dbs.postgres)
        .await
        .unwrap();
        for table in [
            "routines",
            "activities",
            "time_records",
            "calendar_events",
            "notes",
        ] {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "DELETE FROM {table} WHERE user_id = $1"
            )))
            .bind(user)
            .execute(&dbs.postgres)
            .await
            .unwrap();
        }
        for collection in ["activity_records", "transactions", "payments"] {
            dbs.mongo
                .collection::<Document>(collection)
                .delete_many(doc! { "userId": user })
                .await
                .unwrap();
        }
        sqlx::query(
            "INSERT INTO users (id, first_name, last_name) VALUES ($1, 'Test', 'User') \
             ON CONFLICT (id) DO NOTHING",
        )
        .bind(user)
        .execute(&dbs.postgres)
        .await
        .unwrap();
    }
}

async fn wipe_user(dbs: &TestDatabases, user: i64) {
    sqlx::query(
        "DELETE FROM routine_activities WHERE routine_id IN \
         (SELECT id FROM routines WHERE user_id = $1)",
    )
    .bind(user)
    .execute(&dbs.postgres)
    .await
    .unwrap();
    for table in [
        "routines",
        "activities",
        "time_records",
        "calendar_events",
        "notes",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {table} WHERE user_id = $1"
        )))
        .bind(user)
        .execute(&dbs.postgres)
        .await
        .unwrap();
    }
    for collection in ["activity_records", "transactions", "payments"] {
        dbs.mongo
            .collection::<Document>(collection)
            .delete_many(doc! { "userId": user })
            .await
            .unwrap();
    }
}

struct Seeded {
    activity_ids: [i64; 3],
    routine_id: i64,
    event_ids: [i64; 2],
    note_id: i64,
    transaction_id: ObjectId,
}

async fn seed_full_user(dbs: &TestDatabases, user: i64) -> Seeded {
    let base = user * 10;
    let activity_ids = [base + 1, base + 2, base + 3];
    let routine_id = base + 11;
    let event_ids = [base + 21, base + 22];
    let note_id = base + 31;
    let transaction_id = ObjectId::new();
    let payment_id = ObjectId::new();
    let record_ids = [ObjectId::new(), ObjectId::new()];

    let created = at("2026-09-01T10:00:00Z");
    let updated = at("2026-09-01T11:00:00Z");

    for (index, id) in activity_ids.iter().enumerate() {
        let deleted = if index == 2 { Some(updated) } else { None };
        sqlx::query(
            "INSERT INTO activities (id, user_id, title, description, frequency, day_frequency, \
             day_time, privacy_status, completion_amount, is_active, created_at, updated_at, deleted_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
        )
        .bind(id)
        .bind(user)
        .bind(format!("Activity {index}"))
        .bind(format!("description {index}"))
        .bind(if index == 0 { "daily" } else { "weekly" })
        .bind(if index == 1 { "monday,friday" } else { "" })
        .bind(if index == 0 { "morning" } else { "notSpecified" })
        .bind(if index == 1 { "public" } else { "private" })
        .bind(if index == 0 { 2_i64 } else { 1_i64 })
        .bind(index == 0)
        .bind(created)
        .bind(updated)
        .bind(deleted)
        .execute(&dbs.postgres)
        .await
        .unwrap();
    }

    sqlx::query(
        "INSERT INTO time_records (id, user_id, category, description, duration_minutes, \
         created_at, updated_at, deleted_at) VALUES ($1, $2, 'study', 'go', 90, $3, $4, NULL)",
    )
    .bind(base + 4)
    .bind(user)
    .bind(created)
    .bind(updated)
    .execute(&dbs.postgres)
    .await
    .unwrap();

    for (index, id) in event_ids.iter().enumerate() {
        sqlx::query(
            "INSERT INTO calendar_events (id, user_id, title, description, category, start_at, \
             end_at, created_at, updated_at, deleted_at) VALUES ($1, $2, $3, $4, 'Study', $5, $6, $7, $8, $9)",
        )
        .bind(id)
        .bind(user)
        .bind(format!("Event {index}"))
        .bind(format!("event description {index}"))
        .bind(at("2026-10-19T10:00:00Z"))
        .bind(at("2026-10-19T12:00:00Z"))
        .bind(created)
        .bind(updated)
        .bind(if index == 1 { Some(updated) } else { None })
        .execute(&dbs.postgres)
        .await
        .unwrap();
    }

    sqlx::query(
        "INSERT INTO notes (id, user_id, title, content, created_at, updated_at, deleted_at) \
         VALUES ($1, $2, 'Ideas', '## heading', $3, $4, NULL)",
    )
    .bind(note_id)
    .bind(user)
    .bind(created)
    .bind(updated)
    .execute(&dbs.postgres)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO routines (id, user_id, title, description, privacy_status, created_at, \
         updated_at, deleted_at) VALUES ($1, $2, 'Morning', 'sunrise', 'private', $3, $4, NULL)",
    )
    .bind(routine_id)
    .bind(user)
    .bind(created)
    .bind(updated)
    .execute(&dbs.postgres)
    .await
    .unwrap();

    for (position, activity_id) in [activity_ids[0], activity_ids[1]].iter().enumerate() {
        sqlx::query(
            "INSERT INTO routine_activities (routine_id, activity_id, position) VALUES ($1, $2, $3)",
        )
        .bind(routine_id)
        .bind(activity_id)
        .bind(position as i32)
        .execute(&dbs.postgres)
        .await
        .unwrap();
    }

    let activity_records = vec![
        doc! {
            "_id": record_ids[0],
            "userId": user,
            "activityId": activity_ids[0],
            "completionDate": bson_dt("2026-09-01T10:00:00Z"),
            "notes": "leg day",
            "createdAt": bson_dt("2026-09-01T10:00:00Z"),
        },
        doc! {
            "_id": record_ids[1],
            "userId": user,
            "activityId": activity_ids[1],
            "completionDate": bson_dt("2026-09-02T08:00:00Z"),
            "createdAt": bson_dt("2026-09-01T10:00:00Z"),
        },
    ];
    dbs.mongo
        .collection::<Document>("activity_records")
        .insert_many(activity_records)
        .await
        .unwrap();

    dbs.mongo
        .collection::<Document>("transactions")
        .insert_one(doc! {
            "_id": transaction_id,
            "userId": user,
            "type": "outcome",
            "frequency": "fixed",
            "paymentFrequency": "monthly",
            "amount": 19.99,
            "category": "subs",
            "description": "netflix",
            "date": bson_dt("2026-01-15T00:00:00Z"),
            "createdAt": bson_dt("2026-09-01T10:00:00Z"),
            "updatedAt": bson_dt("2026-09-01T11:00:00Z"),
        })
        .await
        .unwrap();

    dbs.mongo
        .collection::<Document>("payments")
        .insert_one(doc! {
            "_id": payment_id,
            "transactionId": transaction_id,
            "userId": user,
            "amount": 19.99,
            "date": bson_dt("2026-01-20T00:00:00Z"),
            "createdAt": bson_dt("2026-09-01T10:00:00Z"),
        })
        .await
        .unwrap();

    Seeded {
        activity_ids,
        routine_id,
        event_ids,
        note_id,
        transaction_id,
    }
}

async fn seed_other_user(dbs: &TestDatabases, user: i64) {
    let activity_id = user * 10 + 1;
    sqlx::query(
        "INSERT INTO activities (id, user_id, title, frequency, day_time, privacy_status, \
         completion_amount, is_active) VALUES ($1, $2, 'Other activity', 'daily', 'notSpecified', \
         'private', 1, true)",
    )
    .bind(activity_id)
    .bind(user)
    .execute(&dbs.postgres)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO calendar_events (id, user_id, title, category, start_at, end_at) \
         VALUES ($1, $2, 'Other event', 'Study', $3, $4)",
    )
    .bind(user * 10 + 2)
    .bind(user)
    .bind(at("2026-10-19T08:00:00Z"))
    .bind(at("2026-10-19T09:00:00Z"))
    .execute(&dbs.postgres)
    .await
    .unwrap();
    dbs.mongo
        .collection::<Document>("activity_records")
        .insert_one(doc! {
            "_id": ObjectId::new(),
            "userId": user,
            "activityId": activity_id,
            "completionDate": bson_dt("2026-09-01T10:00:00Z"),
            "createdAt": bson_dt("2026-09-01T10:00:00Z"),
        })
        .await
        .unwrap();
}

fn multipart_body(bytes: &[u8]) -> (Vec<u8>, String) {
    const BOUNDARY: &str = "----life-tracker-test-boundary";
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"backup.xlsx\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    (body, format!("multipart/form-data; boundary={BOUNDARY}"))
}

async fn export(app: &Router, token: &str) -> axum::response::Response {
    app.clone()
        .oneshot(
            Request::builder()
                .uri("/api/users/me/data/export")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn export_bytes(app: &Router, token: &str) -> Vec<u8> {
    let response = export(app, token).await;
    assert_eq!(response.status(), StatusCode::OK);
    response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec()
}

async fn import(app: &Router, token: &str, bytes: &[u8]) -> axum::response::Response {
    let (body, content_type) = multipart_body(bytes);
    app.clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/users/me/data/import")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn count_postgres(db: &PgPool, table: &str, user: i64) -> i64 {
    sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM {table} WHERE user_id = $1"
    )))
    .bind(user)
    .fetch_one(db)
    .await
    .unwrap()
}

async fn count_mongo(dbs: &TestDatabases, collection: &str, user: i64) -> i64 {
    dbs.mongo
        .collection::<Document>(collection)
        .count_documents(doc! { "userId": user })
        .await
        .unwrap() as i64
}

fn workbook(version: &str, skip_sheet: Option<&str>, bad_activity_id: bool) -> Vec<u8> {
    let mut workbook = XlsxWriter::new();
    let meta = workbook.add_worksheet();
    meta.set_name("_meta").unwrap();
    meta.write_string(0, 0, "key").unwrap();
    meta.write_string(0, 1, "value").unwrap();
    meta.write_string(1, 0, "schema_version").unwrap();
    meta.write_string(1, 1, version).unwrap();

    for sheet_name in MATHERS.iter().skip(1) {
        if Some(*sheet_name) == skip_sheet {
            continue;
        }
        let headers = HEADERS
            .iter()
            .find(|(name, _)| name == sheet_name)
            .map(|(_, headers)| *headers)
            .unwrap();
        let sheet = workbook.add_worksheet();
        sheet.set_name(*sheet_name).unwrap();
        for (index, header) in headers.iter().enumerate() {
            sheet.write_string(0, index as u16, *header).unwrap();
        }
        if bad_activity_id && *sheet_name == "activities" {
            sheet.write_string(1, 0, "not-a-number").unwrap();
        }
    }
    workbook.save_to_buffer().unwrap()
}

#[tokio::test]
async fn round_trip_restores_data_and_preserves_other_users() {
    let Some(dbs) = testing::init().await else {
        eprintln!("skipping integration test: TEST_* database variables are not set");
        return;
    };
    let _guard = db_lock().await;
    reset_users(&dbs, &[USER_A, USER_B, USER_C]).await;

    let (app, auth) = test_app(&dbs).await;
    let token_a = access_token(&auth, USER_A);
    let token_b = access_token(&auth, USER_B);

    let seeded = seed_full_user(&dbs, USER_A).await;
    seed_other_user(&dbs, USER_B).await;

    let export_response = export(&app, &token_a).await;
    assert_eq!(export_response.status(), StatusCode::OK);
    assert_eq!(
        export_response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    );
    let disposition = export_response
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .and_then(|value| value.to_str().ok())
        .unwrap()
        .to_string();
    assert!(disposition.starts_with("attachment; filename=\"life-tracker-backup-"));
    assert!(disposition.ends_with(".xlsx\""));
    let backup = export_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    assert_eq!(&backup[..2], b"PK");

    // Simulate data loss, then restore.
    wipe_user(&dbs, USER_A).await;
    assert_eq!(count_postgres(&dbs.postgres, "activities", USER_A).await, 0);

    let response = import(&app, &token_a, &backup).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["message"], "Data restored successfully");
    assert_eq!(
        json["data"],
        serde_json::json!({
            "activities": 3,
            "timeRecords": 1,
            "calendarEvents": 2,
            "notes": 1,
            "routines": 1,
            "routineActivities": 2,
            "activityRecords": 2,
            "transactions": 1,
            "payments": 1,
        })
    );

    // Postgres contents, including the soft-deleted activity.
    assert_eq!(count_postgres(&dbs.postgres, "activities", USER_A).await, 3);
    let titles: Vec<String> =
        sqlx::query_scalar("SELECT title FROM activities WHERE user_id = $1 ORDER BY id")
            .bind(USER_A)
            .fetch_all(&dbs.postgres)
            .await
            .unwrap();
    assert_eq!(titles, vec!["Activity 0", "Activity 1", "Activity 2"]);
    let deleted: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT deleted_at FROM activities WHERE id = $1")
            .bind(seeded.activity_ids[2])
            .fetch_one(&dbs.postgres)
            .await
            .unwrap();
    assert!(deleted.is_some(), "soft delete survives the round trip");

    let links: Vec<(i64, i64, i32)> = sqlx::query_as(
        "SELECT routine_id, activity_id, position FROM routine_activities \
         WHERE routine_id = $1 ORDER BY position",
    )
    .bind(seeded.routine_id)
    .fetch_all(&dbs.postgres)
    .await
    .unwrap();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].0, seeded.routine_id);

    let events: Vec<(i64, i64, String, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT id, user_id, title, deleted_at FROM calendar_events WHERE user_id = $1 ORDER BY id",
    )
    .bind(USER_A)
    .fetch_all(&dbs.postgres)
    .await
    .unwrap();
    assert_eq!(events.len(), 2);
    for event in &events {
        assert_eq!(event.1, USER_A);
        assert!(
            !seeded.event_ids.contains(&event.0),
            "restored calendar events get fresh ids"
        );
    }
    assert_eq!(events[0].2, "Event 0");
    assert!(events[0].3.is_none());
    assert_eq!(events[1].2, "Event 1");
    assert!(events[1].3.is_some());

    assert_eq!(count_mongo(&dbs, "activity_records", USER_A).await, 2);
    assert_eq!(count_mongo(&dbs, "transactions", USER_A).await, 1);
    assert_eq!(count_mongo(&dbs, "payments", USER_A).await, 1);
    let transaction = dbs
        .mongo
        .collection::<Document>("transactions")
        .find_one(doc! { "userId": USER_A, "category": "subs" })
        .await
        .unwrap()
        .expect("transaction restored");
    assert_eq!(transaction.get_f64("amount").unwrap(), 19.99);
    assert_eq!(transaction.get_str("type").unwrap(), "outcome");
    assert_eq!(transaction.get_str("paymentFrequency").unwrap(), "monthly");
    assert_eq!(
        transaction.get_object_id("_id").unwrap(),
        seeded.transaction_id
    );

    // The other user's data is untouched.
    assert_eq!(count_postgres(&dbs.postgres, "activities", USER_B).await, 1);
    assert_eq!(
        count_postgres(&dbs.postgres, "calendar_events", USER_B).await,
        1
    );
    assert_eq!(count_mongo(&dbs, "activity_records", USER_B).await, 1);

    // Restoring into a different account re-owns every row. Activities and
    // the other PostgreSQL entities keep their archived explicit ids (exactly
    // like Go), so the source account's rows must be gone first or the ids
    // would collide.
    wipe_user(&dbs, USER_A).await;
    let response = import(&app, &token_b, &backup).await;
    let status = response.status();
    let json = body_json(response).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(count_postgres(&dbs.postgres, "activities", USER_B).await, 3);
    assert_eq!(count_postgres(&dbs.postgres, "activities", USER_A).await, 0);
    assert_eq!(count_mongo(&dbs, "activity_records", USER_B).await, 2);

    reset_users(&dbs, &[USER_A, USER_B, USER_C]).await;
}

#[tokio::test]
async fn import_rejects_invalid_files_without_touching_data() {
    let Some(dbs) = testing::init().await else {
        eprintln!("skipping integration test: TEST_* database variables are not set");
        return;
    };
    let _guard = db_lock().await;
    reset_users(&dbs, &[USER_A]).await;

    let (app, auth) = test_app(&dbs).await;
    let token = access_token(&auth, USER_A);
    seed_full_user(&dbs, USER_A).await;

    let activities_before = count_postgres(&dbs.postgres, "activities", USER_A).await;
    let events_before = count_postgres(&dbs.postgres, "calendar_events", USER_A).await;
    let records_before = count_mongo(&dbs, "activity_records", USER_A).await;

    let response = import(&app, &token, b"this is not an xlsx file").await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_json(response).await;
    assert!(
        json["error"]
            .as_str()
            .unwrap()
            .contains("could not read file")
    );

    // Missing multipart file.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/users/me/data/import")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(body_json(response).await["error"], "File is required");

    for (name, bytes) in [
        ("unsupported version", workbook("999", None, false)),
        ("missing sheet", workbook("2", Some("notes"), false)),
        ("malformed row", workbook("2", None, true)),
    ] {
        let response = import(&app, &token, &bytes).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{name}");
        let json = body_json(response).await;
        assert!(
            json["error"]
                .as_str()
                .is_some_and(|error| !error.is_empty()),
            "{name}: {json}"
        );
    }

    assert_eq!(
        count_postgres(&dbs.postgres, "activities", USER_A).await,
        activities_before
    );
    assert_eq!(
        count_postgres(&dbs.postgres, "calendar_events", USER_A).await,
        events_before
    );
    assert_eq!(
        count_mongo(&dbs, "activity_records", USER_A).await,
        records_before
    );

    reset_users(&dbs, &[USER_A]).await;
}

#[tokio::test]
async fn import_repairs_sequences_and_handles_empty_backups() {
    let Some(dbs) = testing::init().await else {
        eprintln!("skipping integration test: TEST_* database variables are not set");
        return;
    };
    let _guard = db_lock().await;
    reset_users(&dbs, &[USER_A, USER_C]).await;

    let (app, auth) = test_app(&dbs).await;
    let token_a = access_token(&auth, USER_A);
    let token_c = access_token(&auth, USER_C);
    let seeded = seed_full_user(&dbs, USER_A).await;

    let backup = export_bytes(&app, &token_a).await;
    wipe_user(&dbs, USER_A).await;
    assert_eq!(
        import(&app, &token_a, &backup).await.status(),
        StatusCode::OK
    );

    // A fresh insert must not collide with restored explicit ids.
    let new_id: i64 = sqlx::query_scalar(
        "INSERT INTO activities (user_id, title, frequency) VALUES ($1, 'New', 'daily') RETURNING id",
    )
    .bind(USER_A)
    .fetch_one(&dbs.postgres)
    .await
    .unwrap();
    assert!(new_id > *seeded.activity_ids.iter().max().unwrap());

    let new_note: i64 = sqlx::query_scalar(
        "INSERT INTO notes (user_id, title) VALUES ($1, 'New note') RETURNING id",
    )
    .bind(USER_A)
    .fetch_one(&dbs.postgres)
    .await
    .unwrap();
    assert!(new_note > seeded.note_id);

    // Importing an empty backup clears the caller's data and restores nothing.
    wipe_user(&dbs, USER_C).await;
    let empty_backup = export_bytes(&app, &token_c).await;
    let response = import(&app, &token_a, &empty_backup).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["data"]["activities"], 0);
    assert_eq!(json["data"]["transactions"], 0);
    assert_eq!(count_postgres(&dbs.postgres, "activities", USER_A).await, 0);
    assert_eq!(count_mongo(&dbs, "activity_records", USER_A).await, 0);

    reset_users(&dbs, &[USER_A, USER_C]).await;
}

#[tokio::test]
async fn import_zero_completion_amount_stores_go_default() {
    let Some(dbs) = testing::init().await else {
        eprintln!("skipping integration test: TEST_* database variables are not set");
        return;
    };
    let _guard = db_lock().await;
    reset_users(&dbs, &[USER_A]).await;

    let (app, auth) = test_app(&dbs).await;
    let token = access_token(&auth, USER_A);
    let created = at("2026-09-01T10:00:00Z");

    for (id, title, amount) in [
        (USER_A * 10 + 1, "Zero completion", 0_i64),
        (USER_A * 10 + 2, "Nonzero completion", 5_i64),
    ] {
        sqlx::query(
            "INSERT INTO activities (id, user_id, title, frequency, day_time, privacy_status, \
             completion_amount, is_active, created_at, updated_at) \
             VALUES ($1, $2, $3, 'daily', 'notSpecified', 'private', $4, true, $5, $5)",
        )
        .bind(id)
        .bind(USER_A)
        .bind(title)
        .bind(amount)
        .bind(created)
        .execute(&dbs.postgres)
        .await
        .unwrap();
    }

    let backup = export_bytes(&app, &token).await;
    wipe_user(&dbs, USER_A).await;

    let response = import(&app, &token, &backup).await;
    let status = response.status();
    let json = body_json(response).await;
    assert_eq!(status, StatusCode::OK, "{json}");

    // Go's GORM omits a zero value for a field tagged `default:1`, so the
    // imported row receives the database default; nonzero values are kept.
    let zero: i64 = sqlx::query_scalar(
        "SELECT completion_amount FROM activities WHERE user_id = $1 AND title = 'Zero completion'",
    )
    .bind(USER_A)
    .fetch_one(&dbs.postgres)
    .await
    .unwrap();
    let nonzero: i64 = sqlx::query_scalar(
        "SELECT completion_amount FROM activities WHERE user_id = $1 AND title = 'Nonzero completion'",
    )
    .bind(USER_A)
    .fetch_one(&dbs.postgres)
    .await
    .unwrap();
    assert_eq!(zero, 1);
    assert_eq!(nonzero, 5);

    reset_users(&dbs, &[USER_A]).await;
}

#[tokio::test]
async fn export_and_import_require_authentication() {
    let Some(dbs) = testing::init().await else {
        eprintln!("skipping integration test: TEST_* database variables are not set");
        return;
    };
    let _guard = db_lock().await;
    let (app, _) = test_app(&dbs).await;

    for request in [
        Request::builder()
            .uri("/api/users/me/data/export")
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .method("POST")
            .uri("/api/users/me/data/import")
            .body(Body::empty())
            .unwrap(),
    ] {
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            body_json(response).await,
            serde_json::json!({"error": "Authorization header required"})
        );
    }
}
