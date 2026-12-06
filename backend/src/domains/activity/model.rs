//! Activity and activity-record models (PostgreSQL row + Mongo document
//! shapes) and their response projections.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use mongodb::bson::{DateTime as BsonDateTime, oid::ObjectId};

use super::repo::{from_bson_datetime, to_bson_datetime};
use serde::{Deserialize, Serialize};

use super::dto::{ActivityRecordResponse, ActivityResponse, StreakInfo};

pub const FREQUENCY_DAILY: &str = "daily";
pub const FREQUENCY_WEEKLY: &str = "weekly";
pub const FREQUENCY_MONTHLY: &str = "monthly";

pub const DAY_TIME_NOT_SPECIFIED: &str = "notSpecified";
pub const DAY_TIME_MORNING: &str = "morning";
pub const DAY_TIME_AFTERNOON: &str = "afternoon";
pub const DAY_TIME_EVENING: &str = "evening";

pub const PRIVACY_PUBLIC: &str = "public";
pub const PRIVACY_PRIVATE: &str = "private";

pub const VALID_FREQUENCIES: [&str; 3] = [FREQUENCY_DAILY, FREQUENCY_WEEKLY, FREQUENCY_MONTHLY];
pub const VALID_DAY_TIMES: [&str; 4] = [
    DAY_TIME_NOT_SPECIFIED,
    DAY_TIME_MORNING,
    DAY_TIME_AFTERNOON,
    DAY_TIME_EVENING,
];
pub const VALID_PRIVACY: [&str; 2] = [PRIVACY_PUBLIC, PRIVACY_PRIVATE];
pub const VALID_WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// `activities` row (PostgreSQL/GORM model equivalent).
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub description: String,
    pub frequency: String,
    pub day_frequency: String,
    pub day_time: String,
    pub privacy_status: String,
    pub completion_amount: i32,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Activity {
    pub fn to_response(&self) -> ActivityResponse {
        self.to_response_with_completions(0, None)
    }

    pub fn to_response_with_completions(
        &self,
        today_completions: i32,
        streak: Option<StreakInfo>,
    ) -> ActivityResponse {
        ActivityResponse {
            created_at: self.created_at,
            updated_at: self.updated_at,
            streak,
            title: self.title.clone(),
            day_frequency: self.day_frequency.clone(),
            day_time: self.day_time.clone(),
            frequency: self.frequency.clone(),
            description: self.description.clone(),
            id: self.id,
            completion_amount: self.completion_amount,
            user_id: self.user_id,
            today_completions,
            is_active: self.is_active,
            is_completed_today: today_completions >= self.completion_amount,
            privacy_status: self.privacy_status.clone(),
            routines: Vec::new(),
        }
    }
}

/// `activity_records` document (MongoDB model equivalent).
#[derive(Debug, Clone)]
pub struct ActivityRecord {
    pub id: ObjectId,
    pub activity_id: i64,
    pub user_id: i64,
    pub completion_date: DateTime<Utc>,
    pub notes: String,
    pub created_at: DateTime<Utc>,
}

impl ActivityRecord {
    pub fn to_response(&self) -> ActivityRecordResponse {
        ActivityRecordResponse {
            completion_date: self.completion_date,
            created_at: self.created_at,
            id: self.id.to_hex(),
            notes: self.notes.clone(),
            activity_id: self.activity_id,
            user_id: self.user_id,
        }
    }
}

/// Persisted Mongo document shape. `notes` is omitted when empty, matching the
/// Go `bson:"notes,omitempty"` tag.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivityRecordDocument {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    #[serde(rename = "activityId")]
    pub activity_id: i64,
    #[serde(rename = "userId")]
    pub user_id: i64,
    #[serde(rename = "completionDate")]
    pub completion_date: BsonDateTime,
    #[serde(rename = "createdAt")]
    pub created_at: BsonDateTime,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl From<&ActivityRecord> for ActivityRecordDocument {
    fn from(record: &ActivityRecord) -> Self {
        Self {
            id: record.id,
            activity_id: record.activity_id,
            user_id: record.user_id,
            completion_date: to_bson_datetime(record.completion_date),
            created_at: to_bson_datetime(record.created_at),
            notes: record.notes.clone(),
        }
    }
}

impl From<ActivityRecordDocument> for ActivityRecord {
    fn from(document: ActivityRecordDocument) -> Self {
        Self {
            id: document.id,
            activity_id: document.activity_id,
            user_id: document.user_id,
            completion_date: from_bson_datetime(document.completion_date),
            notes: document.notes,
            created_at: from_bson_datetime(document.created_at),
        }
    }
}

/// Aggregation output for `GetCompletionMetadata`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CompletionMetadata {
    pub monthly_completions: HashMap<i64, DateTime<Utc>>,
    pub today_completions: HashMap<i64, i32>,
}

impl CompletionMetadata {
    pub fn empty() -> Self {
        Self::default()
    }
}
