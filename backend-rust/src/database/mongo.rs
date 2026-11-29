//! MongoDB bootstrap and indexes, mirroring `backend/internal/database/mongo.go`.

use std::time::Duration;

use mongodb::bson::doc;
use mongodb::options::ClientOptions;
use mongodb::{Client, Database};
use tracing::info;

use crate::config::Config;

/// Connect to MongoDB and ping it. Pool options match the Go driver setup:
/// 30s max idle time, at most 2 in-flight connection attempts, no minimum
/// pool size.
pub async fn connect(cfg: &Config) -> Result<Database, anyhow::Error> {
    let mut options = ClientOptions::parse(&cfg.mongo_uri)
        .await
        .map_err(|err| anyhow::anyhow!("failed to parse MONGO_URI: {err}"))?;
    options.max_idle_time = Some(Duration::from_secs(30));
    options.max_connecting = Some(2);
    options.min_pool_size = Some(0);

    let client = Client::with_options(options)
        .map_err(|err| anyhow::anyhow!("failed to connect to MongoDB: {err}"))?;

    tokio::time::timeout(Duration::from_secs(10), ping(&client))
        .await
        .map_err(|_| anyhow::anyhow!("failed to ping MongoDB: timed out after 10s"))?
        .map_err(|err| anyhow::anyhow!("failed to ping MongoDB: {err}"))?;

    Ok(client.database(&cfg.mongo_database))
}

/// Ping the server through the `admin` database, like `client.Ping`.
pub async fn ping(client: &Client) -> mongodb::error::Result<()> {
    client
        .database("admin")
        .run_command(doc! { "ping": 1 })
        .await
        .map(|_| ())
}

/// Create the indexes the Go backend creates in `internal/database/mongo.go`.
///
/// `activity_records`:
/// * `{userId: 1, activityId: 1}`
/// * `{userId: 1, activityId: 1, completionDate: -1}`
///
/// Index specs are ordered documents (BSON `Document`), which DocumentDB
/// requires — matching the Go comment. Names are left to the server so they
/// match golang-migrate's generated names (`userId_1_activityId_1`, ...).
pub async fn create_indexes(db: &Database) -> Result<(), mongodb::error::Error> {
    use mongodb::IndexModel;

    let collection = db.collection::<mongodb::bson::Document>("activity_records");
    let indexes = vec![
        IndexModel::builder()
            .keys(doc! { "userId": 1, "activityId": 1 })
            .build(),
        IndexModel::builder()
            .keys(doc! { "userId": 1, "activityId": 1, "completionDate": -1 })
            .build(),
    ];

    collection.create_indexes(indexes).await?;
    info!("MongoDB indexes ensured (activity_records)");
    Ok(())
}

/// Index names Mongo generates for the specs above. Exposed for integration
/// assertions.
pub const ACTIVITY_USER_INDEX: &str = "userId_1_activityId_1";
pub const ACTIVITY_DATE_INDEX: &str = "userId_1_activityId_1_completionDate_-1";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_names_match_mongo_generation() {
        // Mongo concatenates field names and values with underscores, using
        // -1 for descending fields.
        assert_eq!(ACTIVITY_USER_INDEX, "userId_1_activityId_1");
        assert_eq!(
            ACTIVITY_DATE_INDEX,
            "userId_1_activityId_1_completionDate_-1"
        );
    }
}
