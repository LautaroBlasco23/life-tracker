//! PostgreSQL pool bootstrap, mirroring `backend/internal/database/postgresql.go`.

use std::time::Duration;

use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Postgres};
use tracing::info;

use crate::config::Config;
use crate::database::migrations;

/// Pool tuning from the Go backend: 10 max connections, 2 idle, 30s idle
/// timeout and 3 minute max lifetime (suited to short-lived Lambda containers
/// and harmless for the long-lived server).
pub const MAX_CONNECTIONS: u32 = 10;
pub const MAX_IDLE_CONNECTIONS: u32 = 2;
pub const CONN_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
pub const CONN_MAX_LIFETIME: Duration = Duration::from_secs(3 * 60);

/// Connect to PostgreSQL. When `run_migrations` is true, apply pending SQL
/// migrations before returning.
pub async fn connect(cfg: &Config, run_migrations: bool) -> Result<PgPool, anyhow::Error> {
    let dsn = cfg.postgres_dsn();
    let pool = PgPoolOptions::new()
        .max_connections(MAX_CONNECTIONS)
        // Go's MaxIdleConns only caps how many idle connections are *kept*;
        // sqlx's min_connections eagerly opens connections, so keep it at 0 to
        // preserve lazy behavior.
        .min_connections(0)
        .idle_timeout(Some(CONN_IDLE_TIMEOUT))
        .max_lifetime(Some(CONN_MAX_LIFETIME))
        .acquire_timeout(Duration::from_secs(30))
        .connect(&dsn)
        .await
        .map_err(|err| anyhow::anyhow!("failed to connect to PostgreSQL: {err}"))?;

    // Fail fast on auth/host problems even if the pool lazily reconnects.
    sqlx::query("SELECT 1")
        .execute(&pool)
        .await
        .map_err(|err| anyhow::anyhow!("failed to ping PostgreSQL: {err}"))?;

    if run_migrations {
        let applied = migrations::run(&pool)
            .await
            .map_err(|err| anyhow::anyhow!("failed to run migrations: {err}"))?;
        if !applied.is_empty() {
            info!(versions = ?applied, "PostgreSQL migrations applied");
        }
    }

    Ok(pool)
}

/// Connect without running migrations (migrate CLI helper).
pub async fn connect_raw(cfg: &Config) -> Result<PgPool, anyhow::Error> {
    connect(cfg, false).await
}

/// Concrete database type used when a generic sqlx API needs it.
pub type PgDatabase = Postgres;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_constants_match_go() {
        assert_eq!(MAX_CONNECTIONS, 10);
        assert_eq!(MAX_IDLE_CONNECTIONS, 2);
        assert_eq!(CONN_IDLE_TIMEOUT, Duration::from_secs(30));
        assert_eq!(CONN_MAX_LIFETIME, Duration::from_secs(180));
    }
}
