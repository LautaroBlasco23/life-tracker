//! `/health`, mirroring the Go handler: always 200 with only
//! `{"status":"ok","timestamp":<unix>}`. Component failures are logged, never
//! disclosed, so an attacker cannot use the endpoint for reconnaissance.

use std::time::{SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use tracing::warn;
use utoipa::ToSchema;

use super::domain::AppState;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HealthResponse {
    pub status: String,
    pub timestamp: u64,
}

/// Liveness/readiness endpoint.
#[utoipa::path(
    get,
    path = "/health",
    tag = "system",
    responses(
        (status = 200, description = "Service is up", body = HealthResponse)
    )
)]
pub async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    let postgres_ok = sqlx::query("SELECT 1").execute(&state.db).await.is_ok();

    let mongo_ok = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        state
            .mongo
            .client()
            .database("admin")
            .run_command(mongodb::bson::doc! { "ping": 1 }),
    )
    .await
    .map(|result| result.is_ok())
    .unwrap_or(false);

    if !postgres_ok || !mongo_ok {
        warn!(
            postgresql = if postgres_ok { "ok" } else { "error" },
            mongodb = if mongo_ok { "ok" } else { "error" },
            "health check: degraded database connectivity"
        );
    }

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    Json(HealthResponse {
        status: "ok".to_string(),
        timestamp,
    })
}
