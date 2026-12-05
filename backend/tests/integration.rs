//! Integration tests that need the Go test databases.
//!
//! These tests skip (and print why) when `TEST_POSTGRES_DSN` /
//! `TEST_MONGO_URI` are not set, so `cargo test` remains hermetic. To run
//! them, start the test DBs and export the two variables from the same
//! compose test lane the Go suite uses (`make db-test-up`).

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use life_tracker_backend::auth::AuthConfig;
use life_tracker_backend::database::Connections;
use life_tracker_backend::infrastructure::metrics::AppMetrics;
use life_tracker_backend::infrastructure::s3::ImageStore;
use life_tracker_backend::server::{self, AppState};
use life_tracker_backend::testing;
use tower::ServiceExt;

#[tokio::test]
async fn health_and_not_found_with_real_databases() {
    let Some(dbs) = testing::init().await else {
        eprintln!("skipping integration test: TEST_POSTGRES_DSN/TEST_MONGO_URI are not set");
        return;
    };

    let cfg = life_tracker_backend::config::Config {
        environment: "test".to_string(),
        ..life_tracker_backend::config::Config::default()
    };
    let images = Arc::new(ImageStore::new(&cfg).await.expect("image store"));
    let metrics = AppMetrics::new();
    let state = AppState::new(
        cfg.clone(),
        Connections {
            postgres: dbs.postgres,
            mongo: dbs.mongo,
        },
        images,
        metrics,
        AuthConfig::new("integration-secret-that-is-long-enough"),
    );
    let app = server::build_router(state, life_tracker_backend::domains::all());

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["status"], "ok");
    assert!(json["timestamp"].is_number());

    let response = app
        .oneshot(
            Request::builder()
                .uri("/does-not-exist")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
