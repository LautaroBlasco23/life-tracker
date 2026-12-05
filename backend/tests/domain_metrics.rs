//! Hermetic tests that the domain collectors are exposed through the same
//! `:9091 /metrics` router as the HTTP metrics.
//!
//! The database-backed service suites assert that successful (and failed)
//! operations at the call sites move the counters; this file covers the
//! exposition layer without touching PostgreSQL, MongoDB or S3.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use life_tracker_backend::infrastructure::AppMetrics;
use life_tracker_backend::server::metrics_router;
use tower::ServiceExt;

#[tokio::test]
async fn metrics_endpoint_exposes_domain_collectors_with_go_names() {
    let metrics = AppMetrics::new();
    metrics.observe_request("GET", "/health", 200, 0.001);

    metrics.record_user_registration();
    metrics.record_auth_attempt("failure");
    metrics.record_token_refresh();
    metrics.record_password_change();
    metrics.record_email_change();
    metrics.record_profile_image_upload();
    metrics.record_profile_image_delete();

    metrics.record_activity_created("daily", "morning");
    metrics.record_activity_updated();
    metrics.record_activity_completion("daily");
    metrics.observe_activity_streak(7);
    metrics.record_activity_completion_revert();
    metrics.record_activity_deleted("daily", "morning", true);

    metrics.record_transaction_created("expense", "Food", 42.0, true);
    metrics.record_transaction_updated();
    metrics.record_payment_created("income", 100.0);
    metrics.record_payment_deleted();
    metrics.record_transaction_deleted("expense", true);

    metrics.record_note_created(12);
    metrics.record_note_updated(12);
    metrics.record_note_deleted();
    metrics.record_note_image_upload();

    metrics.record_sticky_note_created();
    metrics.record_sticky_note_updated();
    metrics.record_sticky_note_deleted();

    let response = metrics_router(Arc::clone(&metrics))
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("metrics response");
    assert_eq!(response.status(), StatusCode::OK);

    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let text = String::from_utf8(body.to_vec()).expect("utf8 metrics");

    for name in [
        "lifetracker_http_requests_total",
        "lifetracker_user_registrations_total",
        "lifetracker_active_users",
        "lifetracker_auth_attempts_total",
        "lifetracker_token_refreshes_total",
        "lifetracker_password_changes_total",
        "lifetracker_email_changes_total",
        "lifetracker_profile_image_uploads_total",
        "lifetracker_profile_image_deletes_total",
        "lifetracker_activities_created_total",
        "lifetracker_activities_updated_total",
        "lifetracker_activities_deleted_total",
        "lifetracker_activity_completions_total",
        "lifetracker_activity_completion_reverts_total",
        "lifetracker_activity_streak_days",
        "lifetracker_transactions_created_total",
        "lifetracker_transactions_updated_total",
        "lifetracker_transactions_deleted_total",
        "lifetracker_transaction_amount",
        "lifetracker_payments_created_total",
        "lifetracker_payments_deleted_total",
        "lifetracker_payment_amount",
        "lifetracker_fixed_transactions_total",
        "lifetracker_total_income_amount",
        "lifetracker_total_outcome_amount",
        "lifetracker_notes_created_total",
        "lifetracker_notes_updated_total",
        "lifetracker_notes_deleted_total",
        "lifetracker_note_content_length",
        "lifetracker_note_image_uploads_total",
        "lifetracker_sticky_notes_created_total",
        "lifetracker_sticky_notes_updated_total",
        "lifetracker_sticky_notes_deleted_total",
        "lifetracker_active_sticky_notes",
    ] {
        assert!(text.contains(name), "missing {name} in /metrics output");
    }

    // Ownership identifiers are never labels: the full output only carries
    // the Go label sets (result/frequency/daytime/type/category and HTTP
    // method/endpoint/status).
    assert!(!text.contains("user_id="));
    assert!(!text.contains("userId="));
    assert!(text.contains("result=\"failure\""));
    assert!(text.contains("frequency=\"daily\""));
    assert!(text.contains("daytime=\"morning\""));
    assert!(text.contains("category=\"Food\""));
}
