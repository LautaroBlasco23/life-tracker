//! Database bootstrap. Mirrors `backend/internal/database/database.go`.
//!
//! Migrations and Mongo index creation are provision-time concerns: they run
//! for the long-lived server but never on a Lambda cold start
//! (`APP_RUNTIME=serverless`), matching the Go backend.

pub mod migrations;
pub mod mongo;
pub mod postgres;

use std::time::Duration;

use mongodb::Database;
use sqlx::PgPool;
use tracing::{info, warn};

use crate::config::Config;

pub use migrations::{MigrationError, MigrationSet};

/// Maximum connection attempts, matching Go's `initializeWithRetry`.
pub const MAX_RETRIES: u32 = 10;
/// Delay between attempts.
pub const RETRY_DELAY: Duration = Duration::from_secs(5);

/// Live database handles placed in [`crate::server::AppState`].
#[derive(Clone, Debug)]
pub struct Connections {
    pub postgres: PgPool,
    pub mongo: Database,
}

/// Connect to both databases with retries. Migrations and Mongo indexes are
/// skipped in serverless mode; index-creation failure is logged and does not
/// prevent startup (same as Go).
pub async fn initialize(cfg: &Config) -> Result<Connections, anyhow::Error> {
    let run_provisioning = !cfg.is_serverless();
    initialize_with_retry(cfg, MAX_RETRIES, RETRY_DELAY, run_provisioning).await
}

async fn initialize_with_retry(
    cfg: &Config,
    max_retries: u32,
    delay: Duration,
    run_provisioning: bool,
) -> Result<Connections, anyhow::Error> {
    let mut last_error: Option<anyhow::Error> = None;

    for attempt in 1..=max_retries {
        let postgres = match postgres::connect(cfg, run_provisioning).await {
            Ok(pool) => pool,
            Err(err) => {
                warn!(
                    attempt,
                    max_attempts = max_retries,
                    error = %err,
                    "failed to connect to PostgreSQL"
                );
                last_error = Some(err);
                tokio::time::sleep(delay).await;
                continue;
            }
        };

        let mongo = match mongo::connect(cfg).await {
            Ok(db) => db,
            Err(err) => {
                warn!(
                    attempt,
                    max_attempts = max_retries,
                    error = %err,
                    "failed to connect to MongoDB"
                );
                last_error = Some(err);
                tokio::time::sleep(delay).await;
                continue;
            }
        };

        if run_provisioning && let Err(err) = mongo::create_indexes(&mongo).await {
            warn!(error = %err, "failed to create MongoDB indexes");
        }

        info!("connected to PostgreSQL");
        info!("connected to MongoDB");
        return Ok(Connections { postgres, mongo });
    }

    let err = last_error.unwrap_or_else(|| anyhow::anyhow!("database connection failed"));
    Err(anyhow::anyhow!(
        "failed to connect after {max_retries} attempts: {err}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_constants_match_go() {
        assert_eq!(MAX_RETRIES, 10);
        assert_eq!(RETRY_DELAY, Duration::from_secs(5));
    }
}
