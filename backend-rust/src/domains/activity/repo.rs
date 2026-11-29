//! PostgreSQL activity repository and MongoDB activity-record repository.
//!
//! The Postgres side mirrors the GORM queries (default soft-delete scope and
//! the same column filters). The Mongo side ports the three aggregation
//! pipelines byte-for-byte in structure: completion metadata, per-date
//! completions and per-day counts bucketed in the request timezone.

use std::collections::HashMap;

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use chrono_tz::Tz;
use futures::TryStreamExt;
use mongodb::bson::{Bson, doc};
use mongodb::{Collection, Database};
use sqlx::{PgPool, Postgres, QueryBuilder};

use super::dto::ActivityFilter;
use super::error::RepoError;
use super::model::{Activity, ActivityRecord, ActivityRecordDocument, CompletionMetadata};
use super::time_util::{format_date, format_date_month, local_midnight_utc};

type ActivityTuple = (
    i64,
    i64,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    bool,
    DateTime<Utc>,
    DateTime<Utc>,
);

/// bson::DateTime is compiled without its optional chrono integration, so the
/// millisecond epoch is converted explicitly. BSON dates are millisecond
/// precision, exactly like the Go driver.
pub fn to_bson_datetime(value: DateTime<Utc>) -> mongodb::bson::DateTime {
    mongodb::bson::DateTime::from_millis(value.timestamp_millis())
}

pub fn from_bson_datetime(value: mongodb::bson::DateTime) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(value.timestamp_millis()).unwrap_or_default()
}

fn activity_from_tuple(row: ActivityTuple) -> Activity {
    Activity {
        id: row.0,
        user_id: row.1,
        title: row.2,
        description: row.3,
        frequency: row.4,
        day_frequency: row.5,
        day_time: row.6,
        privacy_status: row.7,
        completion_amount: row.8 as i32,
        is_active: row.9,
        created_at: row.10,
        updated_at: row.11,
    }
}

/// Optional partial update, matching `buildUpdateMap`.
#[derive(Debug, Clone, Default)]
pub struct ActivityUpdates {
    pub title: Option<String>,
    pub description: Option<String>,
    pub completion_amount: Option<i32>,
    pub frequency: Option<String>,
    pub day_frequency: Option<String>,
    pub day_time: Option<String>,
    pub is_active: Option<bool>,
    pub privacy_status: Option<String>,
}

impl ActivityUpdates {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.description.is_none()
            && self.completion_amount.is_none()
            && self.frequency.is_none()
            && self.day_frequency.is_none()
            && self.day_time.is_none()
            && self.is_active.is_none()
            && self.privacy_status.is_none()
    }
}

#[derive(Clone)]
pub struct ActivityRepository {
    db: PgPool,
}

impl ActivityRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    pub async fn create(&self, activity: &mut Activity) -> Result<(), RepoError> {
        if activity.privacy_status.is_empty() {
            activity.privacy_status = super::model::PRIVACY_PRIVATE.to_string();
        }
        if activity.day_time.is_empty() {
            activity.day_time = super::model::DAY_TIME_NOT_SPECIFIED.to_string();
        }
        let (id, created_at, updated_at): (i64, DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
            "INSERT INTO activities (user_id, title, description, frequency, day_frequency, \
             day_time, privacy_status, completion_amount, is_active, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
             RETURNING id, created_at, updated_at",
        )
        .bind(activity.user_id)
        .bind(&activity.title)
        .bind(&activity.description)
        .bind(&activity.frequency)
        .bind(&activity.day_frequency)
        .bind(&activity.day_time)
        .bind(&activity.privacy_status)
        .bind(i64::from(activity.completion_amount))
        .bind(activity.is_active)
        .bind(activity.created_at)
        .bind(activity.updated_at)
        .fetch_one(&self.db)
        .await?;

        activity.id = id;
        activity.created_at = created_at;
        activity.updated_at = updated_at;
        Ok(())
    }

    pub async fn find_by_id(&self, id: i64, user_id: i64) -> Result<Activity, RepoError> {
        let row: ActivityTuple = sqlx::query_as(
            "SELECT id, user_id, title, COALESCE(description, ''), frequency, \
             COALESCE(day_frequency, ''), day_time, privacy_status, completion_amount, \
             is_active, created_at, updated_at FROM activities \
             WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL",
        )
        .bind(id)
        .bind(user_id)
        .fetch_one(&self.db)
        .await?;
        Ok(activity_from_tuple(row))
    }

    /// GORM `First(&activity, id)` equivalent (soft-delete scope, no user).
    pub async fn find_by_id_any(&self, id: i64) -> Result<Activity, RepoError> {
        let row: ActivityTuple = sqlx::query_as(
            "SELECT id, user_id, title, COALESCE(description, ''), frequency, \
             COALESCE(day_frequency, ''), day_time, privacy_status, completion_amount, \
             is_active, created_at, updated_at FROM activities \
             WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(id)
        .fetch_one(&self.db)
        .await?;
        Ok(activity_from_tuple(row))
    }

    pub async fn find_by_user_id(
        &self,
        user_id: i64,
        include_inactive: bool,
    ) -> Result<Vec<Activity>, RepoError> {
        let rows: Vec<ActivityTuple> = if include_inactive {
            sqlx::query_as(
                "SELECT id, user_id, title, COALESCE(description, ''), frequency, \
                 COALESCE(day_frequency, ''), day_time, privacy_status, completion_amount, \
                 is_active, created_at, updated_at FROM activities \
                 WHERE user_id = $1 AND deleted_at IS NULL ORDER BY id ASC",
            )
            .bind(user_id)
            .fetch_all(&self.db)
            .await?
        } else {
            sqlx::query_as(
                "SELECT id, user_id, title, COALESCE(description, ''), frequency, \
                 COALESCE(day_frequency, ''), day_time, privacy_status, completion_amount, \
                 is_active, created_at, updated_at FROM activities \
                 WHERE user_id = $1 AND is_active = true AND deleted_at IS NULL \
                 ORDER BY id ASC",
            )
            .bind(user_id)
            .fetch_all(&self.db)
            .await?
        };
        Ok(rows.into_iter().map(activity_from_tuple).collect())
    }

    pub async fn find_active_by_user_id(&self, user_id: i64) -> Result<Vec<Activity>, RepoError> {
        self.find_by_user_id(user_id, false).await
    }

    pub async fn find_filtered(
        &self,
        user_id: i64,
        filter: &ActivityFilter,
    ) -> Result<Vec<Activity>, RepoError> {
        let mut builder = QueryBuilder::<Postgres>::new(
            "SELECT id, user_id, title, COALESCE(description, ''), frequency, \
             COALESCE(day_frequency, ''), day_time, privacy_status, completion_amount, \
             is_active, created_at, updated_at FROM activities \
             WHERE user_id = ",
        );
        builder.push_bind(user_id);
        builder.push(" AND is_active = true AND deleted_at IS NULL");
        if !filter.frequency.is_empty() {
            builder.push(" AND frequency = ");
            builder.push_bind(filter.frequency.clone());
        }
        if !filter.day_time.is_empty() {
            builder.push(" AND day_time = ");
            builder.push_bind(filter.day_time.clone());
        }
        builder.push(" ORDER BY id ASC");

        let rows: Vec<ActivityTuple> = builder.build_query_as().fetch_all(&self.db).await?;
        Ok(rows.into_iter().map(activity_from_tuple).collect())
    }

    pub async fn find_public_by_user_id(&self, user_id: i64) -> Result<Vec<Activity>, RepoError> {
        let rows: Vec<ActivityTuple> = sqlx::query_as(
            "SELECT id, user_id, title, COALESCE(description, ''), frequency, \
             COALESCE(day_frequency, ''), day_time, privacy_status, completion_amount, \
             is_active, created_at, updated_at FROM activities \
             WHERE user_id = $1 AND privacy_status = 'public' AND is_active = true \
             AND deleted_at IS NULL ORDER BY id ASC",
        )
        .bind(user_id)
        .fetch_all(&self.db)
        .await?;
        Ok(rows.into_iter().map(activity_from_tuple).collect())
    }

    /// GORM default scope: deleted rows disappear; no active/privacy filter.
    pub async fn find_by_ids(&self, ids: &[i64]) -> Result<Vec<Activity>, RepoError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<ActivityTuple> = sqlx::query_as(
            "SELECT id, user_id, title, COALESCE(description, ''), frequency, \
             COALESCE(day_frequency, ''), day_time, privacy_status, completion_amount, \
             is_active, created_at, updated_at FROM activities \
             WHERE id = ANY($1) AND deleted_at IS NULL",
        )
        .bind(ids)
        .fetch_all(&self.db)
        .await?;
        Ok(rows.into_iter().map(activity_from_tuple).collect())
    }

    pub async fn update(&self, id: i64, updates: &ActivityUpdates) -> Result<(), RepoError> {
        if updates.is_empty() {
            return Ok(());
        }
        let mut builder = QueryBuilder::<Postgres>::new("UPDATE activities SET updated_at = now()");
        if let Some(value) = &updates.title {
            builder.push(", title = ").push_bind(value.clone());
        }
        if let Some(value) = &updates.description {
            builder.push(", description = ").push_bind(value.clone());
        }
        if let Some(value) = updates.completion_amount {
            builder
                .push(", completion_amount = ")
                .push_bind(i64::from(value));
        }
        if let Some(value) = &updates.frequency {
            builder.push(", frequency = ").push_bind(value.clone());
        }
        if let Some(value) = &updates.day_frequency {
            builder.push(", day_frequency = ").push_bind(value.clone());
        }
        if let Some(value) = &updates.day_time {
            builder.push(", day_time = ").push_bind(value.clone());
        }
        if let Some(value) = updates.is_active {
            builder.push(", is_active = ").push_bind(value);
        }
        if let Some(value) = &updates.privacy_status {
            builder.push(", privacy_status = ").push_bind(value.clone());
        }
        builder.push(" WHERE id = ").push_bind(id);
        builder.push(" AND deleted_at IS NULL");

        builder.build().execute(&self.db).await?;
        Ok(())
    }

    pub async fn delete(&self, id: i64, user_id: i64) -> Result<(), RepoError> {
        let result = sqlx::query(
            "UPDATE activities SET deleted_at = now() \
             WHERE user_id = $1 AND id = $2 AND deleted_at IS NULL",
        )
        .bind(user_id)
        .bind(id)
        .execute(&self.db)
        .await?;
        if result.rows_affected() == 0 {
            return Err(RepoError::NotFound);
        }
        Ok(())
    }
}

/// Read-only routine references for activity responses, ported from
/// `routineRepository.FindRoutinesByActivityIDs`.
#[derive(Clone)]
pub struct RoutineRefRepository {
    db: PgPool,
}

impl RoutineRefRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    pub async fn find_routines_by_activity_ids(
        &self,
        activity_ids: &[i64],
        user_id: i64,
    ) -> Result<HashMap<i64, Vec<super::dto::RoutineRef>>, RepoError> {
        if activity_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let rows: Vec<(i64, i64, String)> = sqlx::query_as(
            "SELECT routine_activities.activity_id, routines.id, routines.title \
             FROM routine_activities \
             JOIN routines ON routines.id = routine_activities.routine_id \
             WHERE routine_activities.activity_id = ANY($1) \
               AND routines.user_id = $2 AND routines.deleted_at IS NULL \
             ORDER BY routines.title ASC",
        )
        .bind(activity_ids)
        .bind(user_id)
        .fetch_all(&self.db)
        .await?;

        let mut result: HashMap<i64, Vec<super::dto::RoutineRef>> = HashMap::new();
        for (activity_id, routine_id, title) in rows {
            result
                .entry(activity_id)
                .or_default()
                .push(super::dto::RoutineRef {
                    id: routine_id,
                    title,
                });
        }
        Ok(result)
    }
}

#[derive(Clone)]
pub struct ActivityRecordRepository {
    collection: Collection<ActivityRecordDocument>,
}

impl ActivityRecordRepository {
    pub fn new(mongo: &Database) -> Self {
        Self {
            collection: mongo.collection("activity_records"),
        }
    }

    pub async fn create(&self, record: &mut ActivityRecord) -> Result<(), RepoError> {
        let document = ActivityRecordDocument::from(&*record);
        self.collection.insert_one(&document).await?;
        Ok(())
    }

    pub async fn find_by_activity_id(
        &self,
        activity_id: i64,
        user_id: i64,
        limit: i64,
    ) -> Result<Vec<ActivityRecord>, RepoError> {
        let mut cursor = self
            .collection
            .find(doc! { "activityId": activity_id, "userId": user_id })
            .sort(doc! { "completionDate": -1 });
        if limit > 0 {
            cursor = cursor.limit(limit);
        }
        let mut cursor = cursor.await?;

        let mut records = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            records.push(ActivityRecord::from(document));
        }
        Ok(records)
    }

    pub async fn find_all(
        &self,
        activity_id: i64,
        user_id: i64,
    ) -> Result<Vec<ActivityRecord>, RepoError> {
        self.find_by_activity_id(activity_id, user_id, 0).await
    }

    pub async fn count_by_activity_id(
        &self,
        activity_id: i64,
        user_id: i64,
    ) -> Result<i64, RepoError> {
        let count = self
            .collection
            .count_documents(doc! { "activityId": activity_id, "userId": user_id })
            .await?;
        Ok(i64::try_from(count).unwrap_or(i64::MAX))
    }

    pub async fn delete_latest_for_date(
        &self,
        activity_id: i64,
        user_id: i64,
        start_of_day: DateTime<Utc>,
        end_of_day: DateTime<Utc>,
    ) -> Result<(), RepoError> {
        let filter = doc! {
            "activityId": activity_id,
            "userId": user_id,
            "completionDate": {
                "$gte": to_bson_datetime(start_of_day),
                "$lt": to_bson_datetime(end_of_day),
            },
        };
        let found = self
            .collection
            .find_one(filter.clone())
            .sort(doc! { "completionDate": -1 })
            .await?;
        let Some(record) = found else {
            return Err(RepoError::NotFound);
        };
        self.collection
            .delete_one(doc! { "_id": record.id })
            .await?;
        Ok(())
    }

    /// Port of `GetCompletionMetadata`: latest completion in the current
    /// month and today's count, grouped per activity.
    pub async fn get_completion_metadata(
        &self,
        user_id: i64,
        activity_ids: &[i64],
        tz: Tz,
    ) -> Result<CompletionMetadata, RepoError> {
        let now = super::time_util::now_in(tz);
        let today = now.date_naive();
        let start_of_day = local_midnight_utc(today, tz);
        let end_of_day = start_of_day + Duration::days(1);
        let first_of_month =
            NaiveDate::from_ymd_opt(today.year(), today.month(), 1).expect("valid first of month");
        let start_of_month = local_midnight_utc(first_of_month, tz);

        let ids: Vec<Bson> = activity_ids.iter().map(|id| Bson::Int64(*id)).collect();
        let pipeline = vec![
            doc! {
                "$match": {
                    "userId": user_id,
                    "activityId": { "$in": Bson::Array(ids) },
                },
            },
            doc! { "$sort": { "completionDate": -1 } },
            doc! {
                "$group": {
                    "_id": "$activityId",
                    "monthlyCompletions": {
                        "$push": {
                            "$cond": [
                                { "$gte": ["$completionDate", to_bson_datetime(start_of_month)] },
                                "$completionDate",
                                Bson::Null,
                            ],
                        },
                    },
                    "todayCount": {
                        "$sum": {
                            "$cond": [
                                {
                                    "$and": [
                                        { "$gte": ["$completionDate", to_bson_datetime(start_of_day)] },
                                        { "$lt": ["$completionDate", to_bson_datetime(end_of_day)] },
                                    ],
                                },
                                1,
                                0,
                            ],
                        },
                    },
                },
            },
        ];

        let mut cursor = self.collection.aggregate(pipeline).await?;
        let mut metadata = CompletionMetadata::empty();

        while let Some(row) = cursor.try_next().await? {
            let Some(activity_id) = row.get("_id").and_then(bson_to_i64) else {
                continue;
            };
            let mut monthly: Option<DateTime<Utc>> = None;
            if let Some(Bson::Array(values)) = row.get("monthlyCompletions") {
                for value in values {
                    if let Bson::DateTime(dt) = value {
                        monthly = Some(from_bson_datetime(*dt));
                        break;
                    }
                }
            }
            if let Some(date) = monthly {
                metadata.monthly_completions.insert(activity_id, date);
            }
            let today_count = row.get("todayCount").and_then(bson_to_i64).unwrap_or(0) as i32;
            metadata.today_completions.insert(activity_id, today_count);
        }

        Ok(metadata)
    }

    pub async fn get_completions_for_date(
        &self,
        user_id: i64,
        date: DateTime<Utc>,
        tz: Tz,
    ) -> Result<HashMap<i64, i32>, RepoError> {
        let date_in_loc = date.with_timezone(&tz).date_naive();
        let start_of_day = local_midnight_utc(date_in_loc, tz);
        let end_of_day = start_of_day + Duration::days(1);

        let pipeline = vec![
            doc! {
                "$match": {
                    "userId": user_id,
                    "completionDate": {
                        "$gte": to_bson_datetime(start_of_day),
                        "$lt": to_bson_datetime(end_of_day),
                    },
                },
            },
            doc! {
                "$group": {
                    "_id": "$activityId",
                    "count": { "$sum": 1 },
                },
            },
        ];

        let mut cursor = self.collection.aggregate(pipeline).await?;
        let mut completions: HashMap<i64, i32> = HashMap::new();
        while let Some(row) = cursor.try_next().await? {
            let Some(activity_id) = row.get("_id").and_then(bson_to_i64) else {
                continue;
            };
            let count = row.get("count").and_then(bson_to_i64).unwrap_or(0) as i32;
            completions.insert(activity_id, count);
        }
        Ok(completions)
    }

    /// Port of `GetDailyCounts`: `[from, to)` window bucketed into calendar
    /// days in `tz`, per activity.
    pub async fn get_daily_counts(
        &self,
        user_id: i64,
        activity_ids: &[i64],
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        tz: Tz,
    ) -> Result<HashMap<i64, HashMap<String, i32>>, RepoError> {
        if activity_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let timezone = tz.name();
        let timezone = if timezone.is_empty() { "UTC" } else { timezone };
        let ids: Vec<Bson> = activity_ids.iter().map(|id| Bson::Int64(*id)).collect();

        let pipeline = vec![
            doc! {
                "$match": {
                    "userId": user_id,
                    "activityId": { "$in": Bson::Array(ids) },
                    "completionDate": {
                        "$gte": to_bson_datetime(from),
                        "$lt": to_bson_datetime(to),
                    },
                },
            },
            doc! {
                "$group": {
                    "_id": {
                        "activityId": "$activityId",
                        "day": {
                            "$dateToString": {
                                "format": "%Y-%m-%d",
                                "date": "$completionDate",
                                "timezone": timezone,
                            },
                        },
                    },
                    "count": { "$sum": 1 },
                },
            },
        ];

        let mut cursor = self.collection.aggregate(pipeline).await?;
        let mut result: HashMap<i64, HashMap<String, i32>> = HashMap::new();
        while let Some(row) = cursor.try_next().await? {
            let Some(id_doc) = row.get_document("_id").ok() else {
                continue;
            };
            let Some(activity_id) = id_doc.get("activityId").and_then(bson_to_i64) else {
                continue;
            };
            let Some(day) = id_doc.get("day").and_then(bson_to_string) else {
                continue;
            };
            let count = row.get("count").and_then(bson_to_i64).unwrap_or(0) as i32;
            result.entry(activity_id).or_default().insert(day, count);
        }
        Ok(result)
    }
}

fn bson_to_i64(value: &Bson) -> Option<i64> {
    match value {
        Bson::Int32(value) => Some(i64::from(*value)),
        Bson::Int64(value) => Some(*value),
        Bson::Double(value) => Some(*value as i64),
        _ => None,
    }
}

fn bson_to_string(value: &Bson) -> Option<String> {
    match value {
        Bson::String(value) => Some(value.clone()),
        _ => None,
    }
}

/// Format helpers exposed for tests asserting day bucketing.
pub fn day_key(date: NaiveDate) -> String {
    format_date(date)
}

pub fn month_key(date: NaiveDate) -> String {
    format_date_month(date)
}
