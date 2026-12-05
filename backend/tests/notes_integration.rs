//! Database + HTTP integration tests for the note, note-group and sticky-note
//! domains, adapted from the Go suites.
//!
//! The whole suite runs as **one** `#[tokio::test]` so it never executes two
//! statements against the shared test PostgreSQL database concurrently. It
//! skips (printing why) when `TEST_POSTGRES_DSN` is unset, so a plain
//! `cargo test` stays hermetic.
//!
//! Covers: CRUD envelopes/statuses, ownership isolation, soft delete,
//! `ILIKE` search, ordering, group reorder/unassignment, cross-group
//! ownership, and the repository/service layers.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use life_tracker_backend::auth::{AuthConfig, issue_token};
use life_tracker_backend::database::{Connections, migrations};
use life_tracker_backend::domains::{note, note_group, sticky_note};
use life_tracker_backend::infrastructure::AppMetrics;
use life_tracker_backend::infrastructure::s3::ImageStore;
use life_tracker_backend::server::{self, AppState};
use life_tracker_backend::testing;
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

const SECRET: &str = "notes-integration-test-secret-value-123456";

fn token(auth: &AuthConfig, user_id: i64) -> String {
    issue_token(
        auth,
        user_id,
        "notes@example.com",
        "access",
        Duration::from_secs(3_600),
    )
    .expect("issue access token")
}

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let request = match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    read_response(app, request).await
}

async fn send_raw(
    app: &Router,
    method: Method,
    uri: &str,
    token: &str,
    content_type: &str,
    body: Vec<u8>,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(body))
        .unwrap();
    read_response(app, request).await
}

async fn read_response(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.expect("router response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, value)
}

fn data_id(value: &Value) -> i64 {
    value["data"]["id"].as_i64().expect("data.id")
}

async fn build_state(pool: PgPool) -> (AppState, AuthConfig) {
    let cfg = life_tracker_backend::config::Config {
        environment: "test".to_string(),
        ..Default::default()
    };
    // The MongoDB handle is lazy: these tests never touch Mongo.
    let mongo = mongodb::Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .expect("build lazy mongo client")
        .database("life_tracker_test");
    let images = Arc::new(ImageStore::new(&cfg).await.expect("image store"));
    let metrics = AppMetrics::new();
    let auth = AuthConfig::new(SECRET);
    let state = AppState::new(
        cfg,
        Connections {
            postgres: pool,
            mongo,
        },
        images,
        metrics,
        auth.clone(),
    );
    (state, auth)
}

fn build_app(state: AppState) -> Router {
    server::build_router(
        state,
        vec![note::routes(), note_group::routes(), sticky_note::routes()],
    )
}

#[tokio::test]
async fn note_domains_database_and_http_suite() {
    let Some(dsn) = testing::test_postgres_dsn() else {
        eprintln!("skipping note domain integration test: TEST_POSTGRES_DSN is not set");
        return;
    };

    let pool = PgPoolOptions::new()
        // One connection mirrors the Go suites and serializes this suite.
        .max_connections(1)
        .connect(&dsn)
        .await
        .expect("connect test postgres");
    migrations::run(&pool).await.expect("apply migrations");
    sqlx::query("TRUNCATE TABLE notes, note_groups, sticky_notes RESTART IDENTITY CASCADE")
        .execute(&pool)
        .await
        .expect("truncate note tables");

    let (state, auth) = build_state(pool.clone()).await;
    let app = build_app(state);
    let owner = token(&auth, 701);
    let other = token(&auth, 702);

    // ---------------------------------------------------------------- notes
    let (status, body) = send(&app, Method::GET, "/api/notes", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "routes must be protected");
    assert_eq!(body["error"], "Authorization header required");

    let (status, first) = send(
        &app,
        Method::POST,
        "/api/notes",
        Some(&owner),
        Some(json!({"title": "Meeting Notes", "content": "Discuss quarterly goals"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(first["message"], "Note created successfully");
    assert_eq!(first["data"]["title"], "Meeting Notes");
    assert_eq!(first["data"]["content"], "Discuss quarterly goals");
    assert_eq!(first["data"]["userId"], 701);
    assert_eq!(first["data"]["position"], 0);
    assert!(first["data"]["groupId"].is_null());
    assert!(first["data"]["createdAt"].is_string());
    let first_id = data_id(&first);

    let (status, second) = send(
        &app,
        Method::POST,
        "/api/notes",
        Some(&owner),
        Some(json!({"title": "Book List", "content": "Clean Code, SICP"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let second_id = data_id(&second);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/notes",
        Some(&owner),
        Some(json!({"content": "no title"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send_raw(
        &app,
        Method::POST,
        "/api/notes",
        &owner,
        "application/json",
        b"not-valid-json{".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/notes",
        Some(&owner),
        Some(json!({"title": "t".repeat(256)})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, listed) = send(&app, Method::GET, "/api/notes", Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], 2);
    assert_eq!(listed["message"], "Notes retrieved successfully");

    for (query, expected) in [
        ("meeting", 1.0),
        ("Clean%20Code", 1.0),
        ("clean%20code", 1.0),
        ("xyznonexistent", 0.0),
    ] {
        let (status, filtered) = send(
            &app,
            Method::GET,
            &format!("/api/notes?q={query}"),
            Some(&owner),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "query {query}");
        assert_eq!(filtered["count"], expected, "query {query}");
    }

    let (status, fetched) = send(
        &app,
        Method::GET,
        &format!("/api/notes/{first_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched["message"], "Note retrieved successfully");
    assert_eq!(fetched["data"]["title"], "Meeting Notes");

    let (status, not_found) = send(&app, Method::GET, "/api/notes/9999", Some(&owner), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(not_found["message"], "Note not found");

    let (status, invalid) = send(&app, Method::GET, "/api/notes/invalid", Some(&owner), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid["message"], "Invalid note ID");

    let (status, _) = send(
        &app,
        Method::GET,
        &format!("/api/notes/{first_id}"),
        Some(&other),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "foreign notes are invisible");

    // Partial update keeps the untouched field.
    let (status, updated) = send(
        &app,
        Method::PUT,
        &format!("/api/notes/{first_id}"),
        Some(&owner),
        Some(json!({"title": "Updated Title"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["message"], "Note updated successfully");
    assert_eq!(updated["data"]["title"], "Updated Title");
    assert_eq!(updated["data"]["content"], "Discuss quarterly goals");

    // Empty patch succeeds and leaves the note unchanged.
    let (status, unchanged) = send(
        &app,
        Method::PUT,
        &format!("/api/notes/{first_id}"),
        Some(&owner),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unchanged["data"]["title"], "Updated Title");
    assert_eq!(unchanged["data"]["content"], "Discuss quarterly goals");

    let (status, _) = send(
        &app,
        Method::PUT,
        &format!("/api/notes/{first_id}"),
        Some(&owner),
        Some(json!({"title": ""})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send(
        &app,
        Method::PUT,
        &format!("/api/notes/{first_id}"),
        Some(&other),
        Some(json!({"title": "Unauthorized"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send(
        &app,
        Method::PUT,
        "/api/notes/9999",
        Some(&owner),
        Some(json!({"title": "Ghost"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // ------------------------------------------------------- note groups
    let (status, work) = send(
        &app,
        Method::POST,
        "/api/note-groups",
        Some(&owner),
        Some(json!({"name": "Work"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(work["message"], "Note group created successfully");
    assert_eq!(work["data"]["name"], "Work");
    assert_eq!(work["data"]["position"], 0);
    assert_eq!(work["data"]["userId"], 701);
    let work_id = data_id(&work);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/note-groups",
        Some(&owner),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send_raw(
        &app,
        Method::POST,
        "/api/note-groups",
        &owner,
        "application/json",
        b"not-valid-json{".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, foreign_group) = send(
        &app,
        Method::POST,
        "/api/note-groups",
        Some(&other),
        Some(json!({"name": "Foreign"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let foreign_group_id = data_id(&foreign_group);

    // ------------------------------------------------- notes reorder
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/notes/reorder",
        Some(&owner),
        Some(json!({"items": [
            {"id": first_id, "groupId": work_id, "position": 1},
            {"id": second_id, "position": 0}
        ]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (_, reordered_first) = send(
        &app,
        Method::GET,
        &format!("/api/notes/{first_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(reordered_first["data"]["groupId"], work_id);
    assert_eq!(reordered_first["data"]["position"], 1);

    let (_, reordered_second) = send(
        &app,
        Method::GET,
        &format!("/api/notes/{second_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert!(reordered_second["data"]["groupId"].is_null());
    assert_eq!(reordered_second["data"]["position"], 0);

    // List reflects position ASC: second (0) before first (1).
    let (_, ordered) = send(&app, Method::GET, "/api/notes", Some(&owner), None).await;
    assert_eq!(ordered["data"][0]["id"], second_id);
    assert_eq!(ordered["data"][1]["id"], first_id);

    // Duplicate group IDs are validated once (regression for a 400).
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/notes/reorder",
        Some(&owner),
        Some(json!({"items": [
            {"id": first_id, "groupId": work_id, "position": 0},
            {"id": second_id, "groupId": work_id, "position": 1}
        ]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Foreign/nonexistent groups are rejected before any write.
    for bad_group in [foreign_group_id, 999_999] {
        let (status, body) = send(
            &app,
            Method::POST,
            "/api/notes/reorder",
            Some(&owner),
            Some(json!({"items": [{"id": first_id, "groupId": bad_group, "position": 0}]})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["message"], "Note group not found");
    }

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/notes/reorder",
        Some(&owner),
        Some(json!({"items": []})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/notes/reorder",
        Some(&owner),
        Some(json!({"items": [{"id": 0, "position": 0}]})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // A foreign note in the payload is silently ignored.
    let (_, foreign_note) = send(
        &app,
        Method::POST,
        "/api/notes",
        Some(&other),
        Some(json!({"title": "Foreign note"})),
    )
    .await;
    let foreign_note_id = data_id(&foreign_note);
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/notes/reorder",
        Some(&owner),
        Some(json!({"items": [{"id": foreign_note_id, "position": 42}]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, foreign_after) = send(
        &app,
        Method::GET,
        &format!("/api/notes/{foreign_note_id}"),
        Some(&other),
        None,
    )
    .await;
    assert_eq!(foreign_after["data"]["position"], 0);

    // ------------------------------------------------- note groups CRUD
    let (status, listed_groups) =
        send(&app, Method::GET, "/api/note-groups", Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed_groups["count"], 1);
    assert_eq!(listed_groups["data"][0]["name"], "Work");

    let (status, fetched_group) = send(
        &app,
        Method::GET,
        &format!("/api/note-groups/{work_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        fetched_group["message"],
        "Note group retrieved successfully"
    );

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/note-groups/9999",
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, invalid) = send(
        &app,
        Method::GET,
        "/api/note-groups/nope",
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid["message"], "Invalid note group ID");

    let (status, _) = send(
        &app,
        Method::GET,
        &format!("/api/note-groups/{work_id}"),
        Some(&other),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, renamed) = send(
        &app,
        Method::PUT,
        &format!("/api/note-groups/{work_id}"),
        Some(&owner),
        Some(json!({"name": "Renamed"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(renamed["data"]["name"], "Renamed");

    let (status, _) = send(
        &app,
        Method::PUT,
        &format!("/api/note-groups/{work_id}"),
        Some(&owner),
        Some(json!({"name": ""})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send(
        &app,
        Method::PUT,
        "/api/note-groups/9999",
        Some(&owner),
        Some(json!({"name": "Ghost"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (_, personal) = send(
        &app,
        Method::POST,
        "/api/note-groups",
        Some(&owner),
        Some(json!({"name": "Personal"})),
    )
    .await;
    let personal_id = data_id(&personal);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/note-groups/reorder",
        Some(&owner),
        Some(json!({"items": [
            {"id": work_id, "position": 1},
            {"id": personal_id, "position": 0}
        ]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (_, ordered_groups) = send(&app, Method::GET, "/api/note-groups", Some(&owner), None).await;
    assert_eq!(ordered_groups["data"][0]["id"], personal_id);
    assert_eq!(ordered_groups["data"][1]["id"], work_id);

    // Foreign rows in a reorder payload are silently ignored.
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/note-groups/reorder",
        Some(&owner),
        Some(json!({"items": [{"id": foreign_group_id, "position": 9}]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, foreign_group_after) = send(
        &app,
        Method::GET,
        &format!("/api/note-groups/{foreign_group_id}"),
        Some(&other),
        None,
    )
    .await;
    assert_eq!(foreign_group_after["data"]["position"], 0);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/note-groups/reorder",
        Some(&owner),
        Some(json!({"items": []})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Deleting a group unassigns its notes instead of deleting them.
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/notes/reorder",
        Some(&owner),
        Some(json!({"items": [{"id": second_id, "groupId": personal_id, "position": 0}]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, deleted_group) = send(
        &app,
        Method::DELETE,
        &format!("/api/note-groups/{personal_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(deleted_group["message"], "Note group deleted successfully");

    let (_, unassigned) = send(
        &app,
        Method::GET,
        &format!("/api/notes/{second_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(unassigned["data"]["title"], "Book List");
    assert!(unassigned["data"]["groupId"].is_null());

    let (status, _) = send(
        &app,
        Method::GET,
        &format!("/api/note-groups/{personal_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/note-groups/{personal_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/note-groups/{work_id}"),
        Some(&other),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // ------------------------------------------------------ notes delete
    let (status, deleted_note) = send(
        &app,
        Method::DELETE,
        &format!("/api/notes/{first_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(deleted_note["message"], "Note deleted successfully");

    let (status, _) = send(
        &app,
        Method::GET,
        &format!("/api/notes/{first_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/notes/{first_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Soft delete: the row survives with `deleted_at` set.
    let deleted_at: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT deleted_at FROM notes WHERE id = $1")
            .bind(first_id)
            .fetch_one(&pool)
            .await
            .expect("note row still exists");
    assert!(deleted_at.is_some(), "note delete must be a soft delete");

    // ------------------------------------------------------ sticky notes
    let (status, title_only) = send(
        &app,
        Method::POST,
        "/api/sticky-notes",
        Some(&owner),
        Some(json!({"title": "Buy milk"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(title_only["message"], "Sticky note created successfully");
    assert_eq!(title_only["data"]["title"], "Buy milk");
    assert_eq!(title_only["data"]["description"], "");
    assert_eq!(title_only["data"]["userId"], 701);
    let sticky_title_id = data_id(&title_only);

    let (_, description_only) = send(
        &app,
        Method::POST,
        "/api/sticky-notes",
        Some(&owner),
        Some(json!({"description": "Call the plumber"})),
    )
    .await;
    assert_eq!(description_only["data"]["title"], "");
    assert_eq!(description_only["data"]["description"], "Call the plumber");

    let (_, both) = send(
        &app,
        Method::POST,
        "/api/sticky-notes",
        Some(&owner),
        Some(json!({"title": "Groceries", "description": "Eggs, bread"})),
    )
    .await;
    let sticky_both_id = data_id(&both);

    let (status, _) = send_raw(
        &app,
        Method::POST,
        "/api/sticky-notes",
        &owner,
        "application/json",
        b"not-valid-json{".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/sticky-notes",
        Some(&owner),
        Some(json!({"title": "t".repeat(256)})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, stickies) = send(&app, Method::GET, "/api/sticky-notes", Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stickies["count"], 3);
    assert_eq!(
        stickies["data"][0]["id"], sticky_both_id,
        "newest sticky note first"
    );

    let (status, sticky) = send(
        &app,
        Method::GET,
        &format!("/api/sticky-notes/{sticky_title_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sticky["message"], "Sticky note retrieved successfully");

    let (status, not_found) = send(
        &app,
        Method::GET,
        "/api/sticky-notes/9999",
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(not_found["message"], "Sticky note not found");

    let (status, invalid) = send(
        &app,
        Method::GET,
        "/api/sticky-notes/nope",
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid["message"], "Invalid sticky note ID");

    let (status, _) = send(
        &app,
        Method::GET,
        &format!("/api/sticky-notes/{sticky_title_id}"),
        Some(&other),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, renamed_sticky) = send(
        &app,
        Method::PUT,
        &format!("/api/sticky-notes/{sticky_title_id}"),
        Some(&owner),
        Some(json!({"title": "Renamed"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        renamed_sticky["message"],
        "Sticky note updated successfully"
    );
    assert_eq!(renamed_sticky["data"]["title"], "Renamed");
    assert_eq!(renamed_sticky["data"]["description"], "");

    let (_, partial_sticky) = send(
        &app,
        Method::PUT,
        &format!("/api/sticky-notes/{sticky_both_id}"),
        Some(&owner),
        Some(json!({"description": "Eggs, bread, milk"})),
    )
    .await;
    assert_eq!(partial_sticky["data"]["title"], "Groceries");
    assert_eq!(partial_sticky["data"]["description"], "Eggs, bread, milk");

    let (status, _) = send(
        &app,
        Method::PUT,
        &format!("/api/sticky-notes/{sticky_title_id}"),
        Some(&other),
        Some(json!({"title": "Unauthorized"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/sticky-notes/{sticky_title_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = send(
        &app,
        Method::GET,
        &format!("/api/sticky-notes/{sticky_title_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/sticky-notes/{sticky_title_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // -------------------------------------- repository / service layers
    // These mirror the Go package-level suites without going through HTTP.
    let note_repo = note::repository::NoteRepository::new(pool.clone());
    let note_metrics = AppMetrics::new();
    let note_service = note::service::NoteService::new(pool.clone(), Arc::clone(&note_metrics));

    let older = note_repo
        .create(703, "Older", "first")
        .await
        .expect("create older note");
    let newer = note_repo
        .create(703, "Newer", "second")
        .await
        .expect("create newer note");
    // Force a deterministic updated_at order (the API path is timing-based).
    sqlx::query("UPDATE notes SET updated_at = NOW() - INTERVAL '1 hour' WHERE id = $1")
        .bind(older.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE notes SET updated_at = NOW() WHERE id = $1")
        .bind(newer.id)
        .execute(&pool)
        .await
        .unwrap();

    let ordered_repo = note_repo
        .find_by_user_id(703, None)
        .await
        .expect("list repo notes");
    assert_eq!(ordered_repo.len(), 2);
    assert_eq!(ordered_repo[0].id, newer.id, "updated_at DESC first");
    assert_eq!(ordered_repo[1].id, older.id);

    let filtered_repo = note_repo
        .find_by_user_id(703, Some("FIRST"))
        .await
        .expect("filter repo notes");
    assert_eq!(filtered_repo.len(), 1);
    assert_eq!(filtered_repo[0].title, "Older");

    // Foreign delete is a no-op and reports no rows.
    assert_eq!(
        note_repo
            .delete(older.id, 704)
            .await
            .expect("foreign delete"),
        0
    );
    assert!(
        note_repo
            .find_by_id(older.id, 703)
            .await
            .expect("find after foreign delete")
            .is_some()
    );

    let fetched = note_service.get(newer.id, 703).await.expect("service get");
    assert_eq!(fetched.title, "Newer");
    assert!(note_service.get(newer.id, 704).await.is_err());
    assert!(note_service.get(999_999, 703).await.is_err());

    // Service-layer writes record the Go note metrics after success only.
    let service_note = note_service
        .create(
            703,
            &note::dto::CreateNoteRequest {
                title: "Metrics note".into(),
                content: "hello".into(),
            },
        )
        .await
        .expect("service create");
    let text = note_metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_notes_created_total 1"));
    assert!(text.contains("lifetracker_active_notes 1"));
    assert!(text.contains("lifetracker_note_content_length_bucket{le=\"100\"} 1"));

    note_service
        .update(
            service_note.id,
            703,
            &note::dto::UpdateNoteRequest {
                title: None,
                content: Some("x".repeat(1200)),
            },
        )
        .await
        .expect("service update");
    let text = note_metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_notes_updated_total 1"));
    assert!(text.contains("lifetracker_note_content_length_bucket{le=\"2500\"} 2"));

    note_service
        .delete(service_note.id, 703)
        .await
        .expect("service delete");
    let text = note_metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_notes_deleted_total 1"));
    assert!(text.contains("lifetracker_active_notes 0"));
    // Failed lookups never count as deletes.
    assert!(note_service.delete(service_note.id, 703).await.is_err());
    let text = note_metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_notes_deleted_total 1"));

    let group_repo = note_group::repository::NoteGroupRepository::new(pool.clone());
    let group_service = note_group::service::NoteGroupService::new(pool.clone());
    let repo_group = group_repo
        .create(703, "Repo Group")
        .await
        .expect("create repo group");
    assert!(
        group_repo
            .find_by_id(repo_group.id, 704)
            .await
            .expect("foreign group find")
            .is_none()
    );
    assert_eq!(
        group_repo
            .delete(repo_group.id, 704)
            .await
            .expect("foreign group delete"),
        0
    );
    assert!(
        group_repo
            .find_by_id(repo_group.id, 703)
            .await
            .expect("owned group find")
            .is_some()
    );
    assert!(group_service.get(999_999, 703).await.is_err());

    let sticky_repo = sticky_note::repository::StickyNoteRepository::new(pool.clone());
    let sticky_metrics = AppMetrics::new();
    let sticky_service =
        sticky_note::service::StickyNoteService::new(pool.clone(), Arc::clone(&sticky_metrics));
    let repo_sticky = sticky_repo
        .create(703, "Repo sticky", "body")
        .await
        .expect("create repo sticky");
    assert_eq!(
        sticky_repo
            .delete(repo_sticky.id, 704)
            .await
            .expect("foreign sticky delete"),
        0
    );
    assert!(
        sticky_repo
            .find_by_id(repo_sticky.id, 703)
            .await
            .expect("owned sticky find")
            .is_some()
    );
    assert!(sticky_service.get(999_999, 703).await.is_err());

    let metric_sticky = sticky_service
        .create(
            703,
            &sticky_note::dto::CreateStickyNoteRequest {
                title: Some("Metrics sticky".into()),
                description: None,
            },
        )
        .await
        .expect("service create sticky");
    let text = sticky_metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_sticky_notes_created_total 1"));
    assert!(text.contains("lifetracker_active_sticky_notes 1"));

    sticky_service
        .update(
            metric_sticky.id,
            703,
            &sticky_note::dto::UpdateStickyNoteRequest {
                title: Some("Updated sticky".into()),
                description: None,
            },
        )
        .await
        .expect("service update sticky");
    let text = sticky_metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_sticky_notes_updated_total 1"));

    sticky_service
        .delete(metric_sticky.id, 703)
        .await
        .expect("service delete sticky");
    let text = sticky_metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_sticky_notes_deleted_total 1"));
    assert!(text.contains("lifetracker_active_sticky_notes 0"));
}
