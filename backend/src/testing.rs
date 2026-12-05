//! Integration-test helpers.
//!
//! Unit tests in this crate never touch external services. Integration tests
//! opt in through the same environment variables the Go suite uses
//! (`TEST_POSTGRES_DSN`, `TEST_MONGO_URI`); when they are absent the helpers
//! return `None` so a plain `cargo test` stays hermetic.
//!
//! The variables come from the test compose lane (`make db-test-up`, which
//! composes `backend/.env.test`). This module intentionally does not read
//! `.env.test` itself — export the variables in the test process instead.

use std::time::Duration;

use mongodb::Database;
use sqlx::PgPool;

use crate::database::{migrations, mongo};

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

/// `TEST_POSTGRES_DSN`, e.g. `postgres://user:pass@localhost:5433/db?sslmode=disable`.
pub fn test_postgres_dsn() -> Option<String> {
    env_non_empty("TEST_POSTGRES_DSN")
}

/// `TEST_MONGO_URI`, e.g. `mongodb://user:pass@localhost:27018`.
pub fn test_mongo_uri() -> Option<String> {
    env_non_empty("TEST_MONGO_URI")
}

/// Database name used by integration tests. Falls back to `MONGO_DATABASE`,
/// then `life_tracker`.
pub fn test_mongo_database() -> String {
    env_non_empty("TEST_MONGO_DATABASE")
        .or_else(|| env_non_empty("MONGO_DATABASE"))
        .unwrap_or_else(|| "life_tracker".to_string())
}

/// Connected test resources. Drop the pool/client when the test finishes.
#[derive(Clone)]
pub struct TestDatabases {
    pub postgres: PgPool,
    pub mongo: Database,
}

/// Connect to the test databases and (optionally) run migrations + indexes.
/// Returns `None` when the environment variables are not configured.
pub async fn init() -> Option<TestDatabases> {
    let postgres_dsn = test_postgres_dsn()?;
    let mongo_uri = test_mongo_uri()?;

    let postgres = sqlx::postgres::PgPoolOptions::new()
        // Small pool keeps parallel integration tests from exhausting the
        // test Postgres container.
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&postgres_dsn)
        .await
        .ok()?;

    if migrations::run(&postgres).await.is_err() {
        return None;
    }

    let mut options = mongodb::options::ClientOptions::parse(&mongo_uri)
        .await
        .ok()?;
    options.max_connecting = Some(2);
    options.min_pool_size = Some(0);
    let client = mongodb::Client::with_options(options).ok()?;
    tokio::time::timeout(Duration::from_secs(5), mongo::ping(&client))
        .await
        .ok()?
        .ok()?;
    let mongo = client.database(&test_mongo_database());
    mongo::create_indexes(&mongo).await.ok()?;

    Some(TestDatabases { postgres, mongo })
}
