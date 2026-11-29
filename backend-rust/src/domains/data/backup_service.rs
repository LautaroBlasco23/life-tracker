//! Backup export, ported from
//! `backend/internal/domain/data/service/backup_service.go`.
//!
//! Fetches everything of one user from PostgreSQL and MongoDB, including
//! soft-deleted rows, and builds the workbook via [`super::workbook`].

use std::time::Duration;

use futures::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{Document, doc};
use sqlx::PgPool;

use super::model::{
    Activity, ActivityRecord, BackupData, CalendarEvent, Note, Payment, Routine, RoutineActivity,
    TimeRecord, Transaction,
};
use super::workbook::build_workbook;

/// Build the XLSX backup workbook for one user.
pub async fn export(db: &PgPool, mongo: &Database, user_id: i64) -> Result<Vec<u8>, String> {
    let data = fetch_data(db, mongo, user_id).await?;
    build_workbook(user_id, &data)
}

async fn fetch_data(db: &PgPool, mongo: &Database, user_id: i64) -> Result<BackupData, String> {
    let activities = sqlx::query_as::<_, Activity>(
        "SELECT id, user_id, title, COALESCE(description, '') AS description, frequency, \
         COALESCE(day_frequency, '') AS day_frequency, day_time, privacy_status, \
         completion_amount, is_active, created_at, updated_at, deleted_at \
         FROM activities WHERE user_id = $1 ORDER BY id",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(|error| format!("failed to load activities: {error}"))?;

    let time_records = sqlx::query_as::<_, TimeRecord>(
        "SELECT id, user_id, category, COALESCE(description, '') AS description, \
         duration_minutes, created_at, updated_at, deleted_at \
         FROM time_records WHERE user_id = $1 ORDER BY id",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(|error| format!("failed to load time records: {error}"))?;

    let calendar_events = sqlx::query_as::<_, CalendarEvent>(
        "SELECT id, user_id, title, COALESCE(description, '') AS description, category, \
         start_at, end_at, created_at, updated_at, deleted_at, series_id, occurrence_index, \
         recurrence_rule, recurrence_until, recurrence_interval, recurrence_weekdays \
         FROM calendar_events WHERE user_id = $1 ORDER BY id",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(|error| format!("failed to load calendar events: {error}"))?;

    let notes = sqlx::query_as::<_, Note>(
        "SELECT id, user_id, title, COALESCE(content, '') AS content, created_at, updated_at, \
         deleted_at FROM notes WHERE user_id = $1 ORDER BY id",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(|error| format!("failed to load notes: {error}"))?;

    let routines = sqlx::query_as::<_, Routine>(
        "SELECT id, user_id, title, COALESCE(description, '') AS description, privacy_status, \
         created_at, updated_at, deleted_at FROM routines WHERE user_id = $1 ORDER BY id",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(|error| format!("failed to load routines: {error}"))?;

    let routine_activities = sqlx::query_as::<_, RoutineActivity>(
        "SELECT ra.routine_id, ra.activity_id, ra.position \
         FROM routine_activities ra \
         JOIN routines r ON r.id = ra.routine_id \
         WHERE r.user_id = $1 \
         ORDER BY ra.routine_id, ra.position",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(|error| format!("failed to load routine activities: {error}"))?;

    let (mut activity_records, mut transactions, mut payments) =
        fetch_mongo(mongo, user_id).await?;

    sort_by_object_id(&mut activity_records, |record| record.id);
    sort_by_object_id(&mut transactions, |transaction| transaction.id);
    sort_by_object_id(&mut payments, |payment| payment.id);

    Ok(BackupData {
        activities,
        time_records,
        calendar_events,
        notes,
        routines,
        routine_activities,
        activity_records,
        transactions,
        payments,
    })
}

/// Fetch the three per-user Mongo collections under one shared 30s timeout,
/// matching the Go service's single `context.WithTimeout`.
async fn fetch_mongo(
    mongo: &Database,
    user_id: i64,
) -> Result<(Vec<ActivityRecord>, Vec<Transaction>, Vec<Payment>), String> {
    let operation = async {
        let activity_records = fetch_collection(mongo, "activity_records", user_id)
            .await
            .map_err(|error| format!("failed to load activity records: {error}"))?
            .iter()
            .map(ActivityRecord::from_document)
            .collect();
        let transactions = fetch_collection(mongo, "transactions", user_id)
            .await
            .map_err(|error| format!("failed to load transactions: {error}"))?
            .iter()
            .map(Transaction::from_document)
            .collect();
        let payments = fetch_collection(mongo, "payments", user_id)
            .await
            .map_err(|error| format!("failed to load payments: {error}"))?
            .iter()
            .map(Payment::from_document)
            .collect();
        Ok((activity_records, transactions, payments))
    };

    tokio::time::timeout(Duration::from_secs(30), operation)
        .await
        .map_err(|_| "failed to load data: MongoDB timed out after 30s".to_string())?
}

async fn fetch_collection(
    mongo: &Database,
    name: &str,
    user_id: i64,
) -> Result<Vec<Document>, mongodb::error::Error> {
    mongo
        .collection::<Document>(name)
        .find(doc! { "userId": user_id })
        .await?
        .try_collect()
        .await
}

fn sort_by_object_id<T, F>(values: &mut [T], key: F)
where
    F: Fn(&T) -> mongodb::bson::oid::ObjectId,
{
    values.sort_by_key(|value| key(value).to_hex());
}
