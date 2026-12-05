//! Domain models used by the backup engine.
//!
//! These are local to the `data` domain: the Go backup service imports the
//! model packages of other domains, but the Rust port keeps a single,
//! read/write shape per entity so the export and import paths cannot drift.
//! Column and field names match the Go GORM/BSON models exactly.

use chrono::{DateTime, Utc};
use mongodb::bson::{Bson, Document, oid::ObjectId};
use sqlx::postgres::PgRow;
use sqlx::{FromRow, Row};

use crate::domains::data::values::{
    encode_bool, encode_float, encode_int, encode_object_id, encode_optional_time,
    encode_time_or_zero, encode_uint, zero_time,
};

/// One user's complete backup, already fetched from both databases.
#[derive(Debug, Clone, Default)]
pub struct BackupData {
    pub activities: Vec<Activity>,
    pub time_records: Vec<TimeRecord>,
    pub calendar_events: Vec<CalendarEvent>,
    pub notes: Vec<Note>,
    pub routines: Vec<Routine>,
    pub routine_activities: Vec<RoutineActivity>,
    pub activity_records: Vec<ActivityRecord>,
    pub transactions: Vec<Transaction>,
    pub payments: Vec<Payment>,
}

// ---------------------------------------------------------------------------
// PostgreSQL models
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub description: String,
    pub frequency: String,
    pub day_frequency: String,
    pub day_time: String,
    pub privacy_status: String,
    pub completion_amount: i64,
    pub is_active: bool,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub deleted_at: Option<DateTime<Utc>>,
}

impl Activity {
    /// Row aligned with `ACTIVITIES_HEADER`.
    pub fn row(&self) -> Vec<String> {
        vec![
            encode_uint(self.id),
            encode_uint(self.user_id),
            self.title.clone(),
            self.description.clone(),
            self.frequency.clone(),
            self.day_frequency.clone(),
            self.day_time.clone(),
            self.privacy_status.clone(),
            encode_int(self.completion_amount),
            encode_bool(self.is_active),
            encode_time_or_zero(self.created_at.as_ref()),
            encode_time_or_zero(self.updated_at.as_ref()),
            encode_optional_time(self.deleted_at.as_ref()),
        ]
    }
}

impl FromRow<'_, PgRow> for Activity {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            title: row.try_get("title")?,
            description: row.try_get("description")?,
            frequency: row.try_get("frequency")?,
            day_frequency: row.try_get("day_frequency")?,
            day_time: row.try_get("day_time")?,
            privacy_status: row.try_get("privacy_status")?,
            completion_amount: row.try_get("completion_amount")?,
            is_active: row.try_get("is_active")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
            deleted_at: row.try_get("deleted_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeRecord {
    pub id: i64,
    pub user_id: i64,
    pub category: String,
    pub description: String,
    pub duration_minutes: i64,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub deleted_at: Option<DateTime<Utc>>,
}

impl TimeRecord {
    /// Row aligned with `TIME_RECORDS_HEADER`.
    pub fn row(&self) -> Vec<String> {
        vec![
            encode_uint(self.id),
            encode_uint(self.user_id),
            self.category.clone(),
            self.description.clone(),
            encode_int(self.duration_minutes),
            encode_time_or_zero(self.created_at.as_ref()),
            encode_time_or_zero(self.updated_at.as_ref()),
            encode_optional_time(self.deleted_at.as_ref()),
        ]
    }
}

impl FromRow<'_, PgRow> for TimeRecord {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            category: row.try_get("category")?,
            description: row.try_get("description")?,
            duration_minutes: row.try_get("duration_minutes")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
            deleted_at: row.try_get("deleted_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub description: String,
    pub category: String,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub series_id: Option<String>,
    pub occurrence_index: Option<i32>,
    pub recurrence_rule: Option<String>,
    pub recurrence_until: Option<DateTime<Utc>>,
    pub recurrence_interval: Option<i32>,
    pub recurrence_weekdays: Option<String>,
}

impl FromRow<'_, PgRow> for CalendarEvent {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            title: row.try_get("title")?,
            description: row.try_get("description")?,
            category: row.try_get("category")?,
            start_at: row.try_get("start_at")?,
            end_at: row.try_get("end_at")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
            deleted_at: row.try_get("deleted_at")?,
            series_id: row.try_get("series_id")?,
            occurrence_index: row.try_get("occurrence_index")?,
            recurrence_rule: row.try_get("recurrence_rule")?,
            recurrence_until: row.try_get("recurrence_until")?,
            recurrence_interval: row.try_get("recurrence_interval")?,
            recurrence_weekdays: row.try_get("recurrence_weekdays")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub content: String,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub deleted_at: Option<DateTime<Utc>>,
}

impl Note {
    /// Row aligned with `NOTES_HEADER`.
    pub fn row(&self) -> Vec<String> {
        vec![
            encode_uint(self.id),
            encode_uint(self.user_id),
            self.title.clone(),
            self.content.clone(),
            encode_time_or_zero(self.created_at.as_ref()),
            encode_time_or_zero(self.updated_at.as_ref()),
            encode_optional_time(self.deleted_at.as_ref()),
        ]
    }
}

impl FromRow<'_, PgRow> for Note {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            title: row.try_get("title")?,
            content: row.try_get("content")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
            deleted_at: row.try_get("deleted_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routine {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub description: String,
    pub privacy_status: String,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub deleted_at: Option<DateTime<Utc>>,
}

impl Routine {
    /// Row aligned with `ROUTINES_HEADER`.
    pub fn row(&self) -> Vec<String> {
        vec![
            encode_uint(self.id),
            encode_uint(self.user_id),
            self.title.clone(),
            self.description.clone(),
            self.privacy_status.clone(),
            encode_time_or_zero(self.created_at.as_ref()),
            encode_time_or_zero(self.updated_at.as_ref()),
            encode_optional_time(self.deleted_at.as_ref()),
        ]
    }
}

impl FromRow<'_, PgRow> for Routine {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            title: row.try_get("title")?,
            description: row.try_get("description")?,
            privacy_status: row.try_get("privacy_status")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
            deleted_at: row.try_get("deleted_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineActivity {
    pub routine_id: i64,
    pub activity_id: i64,
    pub position: i32,
}

impl RoutineActivity {
    /// Row aligned with `ROUTINE_ACTIVITIES_HEADER`.
    pub fn row(&self) -> Vec<String> {
        vec![
            encode_uint(self.routine_id),
            encode_uint(self.activity_id),
            encode_int(i64::from(self.position)),
        ]
    }
}

impl FromRow<'_, PgRow> for RoutineActivity {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            routine_id: row.try_get("routine_id")?,
            activity_id: row.try_get("activity_id")?,
            position: row.try_get("position")?,
        })
    }
}

// ---------------------------------------------------------------------------
// Mongo models
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct ActivityRecord {
    pub id: ObjectId,
    pub user_id: i64,
    pub activity_id: i64,
    pub completion_date: DateTime<Utc>,
    pub notes: String,
    pub created_at: DateTime<Utc>,
}

impl ActivityRecord {
    pub fn from_document(document: &Document) -> Self {
        Self {
            id: document_object_id(document, "_id"),
            user_id: document_i64(document, "userId"),
            activity_id: document_i64(document, "activityId"),
            completion_date: document_datetime(document, "completionDate"),
            notes: document_string(document, "notes"),
            created_at: document_datetime(document, "createdAt"),
        }
    }

    /// BSON document in the Go struct's field order, honouring `omitempty`.
    pub fn to_document(&self) -> Document {
        let mut document = Document::new();
        document.insert("completionDate", bson_datetime(self.completion_date));
        document.insert("createdAt", bson_datetime(self.created_at));
        if !self.notes.is_empty() {
            document.insert("notes", self.notes.clone());
        }
        document.insert("activityId", self.activity_id);
        document.insert("userId", self.user_id);
        document.insert("_id", self.id);
        document
    }

    /// Row aligned with `ACTIVITY_RECORDS_HEADER`.
    pub fn row(&self) -> Vec<String> {
        vec![
            encode_object_id(&self.id),
            encode_uint(self.user_id),
            encode_uint(self.activity_id),
            encode_time_or_zero(Some(&self.completion_date)),
            self.notes.clone(),
            encode_time_or_zero(Some(&self.created_at)),
        ]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Transaction {
    pub id: ObjectId,
    pub user_id: i64,
    pub transaction_type: String,
    pub frequency: String,
    pub payment_frequency: String,
    pub amount: f64,
    pub category: String,
    pub description: String,
    pub date: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Transaction {
    pub fn from_document(document: &Document) -> Self {
        Self {
            id: document_object_id(document, "_id"),
            user_id: document_i64(document, "userId"),
            transaction_type: document_string(document, "type"),
            frequency: document_string(document, "frequency"),
            payment_frequency: document_string(document, "paymentFrequency"),
            amount: document_f64(document, "amount"),
            category: document_string(document, "category"),
            description: document_string(document, "description"),
            date: document_datetime(document, "date"),
            created_at: document_datetime(document, "createdAt"),
            updated_at: document_datetime(document, "updatedAt"),
        }
    }

    pub fn to_document(&self) -> Document {
        let mut document = Document::new();
        document.insert("_id", self.id);
        document.insert("userId", self.user_id);
        document.insert("type", self.transaction_type.clone());
        document.insert("frequency", self.frequency.clone());
        if !self.payment_frequency.is_empty() {
            document.insert("paymentFrequency", self.payment_frequency.clone());
        }
        document.insert("amount", self.amount);
        document.insert("category", self.category.clone());
        if !self.description.is_empty() {
            document.insert("description", self.description.clone());
        }
        document.insert("date", bson_datetime(self.date));
        document.insert("createdAt", bson_datetime(self.created_at));
        document.insert("updatedAt", bson_datetime(self.updated_at));
        document
    }

    /// Row aligned with `TRANSACTIONS_HEADER`.
    pub fn row(&self) -> Vec<String> {
        vec![
            encode_object_id(&self.id),
            encode_uint(self.user_id),
            self.transaction_type.clone(),
            self.frequency.clone(),
            self.payment_frequency.clone(),
            encode_float(self.amount),
            self.category.clone(),
            self.description.clone(),
            encode_time_or_zero(Some(&self.date)),
            encode_time_or_zero(Some(&self.created_at)),
            encode_time_or_zero(Some(&self.updated_at)),
        ]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Payment {
    pub id: ObjectId,
    pub transaction_id: ObjectId,
    pub user_id: i64,
    pub amount: f64,
    pub date: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

impl Payment {
    pub fn from_document(document: &Document) -> Self {
        Self {
            id: document_object_id(document, "_id"),
            transaction_id: document_object_id(document, "transactionId"),
            user_id: document_i64(document, "userId"),
            amount: document_f64(document, "amount"),
            date: document_datetime(document, "date"),
            created_at: document_datetime(document, "createdAt"),
        }
    }

    pub fn to_document(&self) -> Document {
        let mut document = Document::new();
        document.insert("_id", self.id);
        document.insert("transactionId", self.transaction_id);
        document.insert("userId", self.user_id);
        document.insert("amount", self.amount);
        document.insert("date", bson_datetime(self.date));
        document.insert("createdAt", bson_datetime(self.created_at));
        document
    }

    /// Row aligned with `PAYMENTS_HEADER`.
    pub fn row(&self) -> Vec<String> {
        vec![
            encode_object_id(&self.id),
            encode_uint(self.user_id),
            encode_object_id(&self.transaction_id),
            encode_float(self.amount),
            encode_time_or_zero(Some(&self.date)),
            encode_time_or_zero(Some(&self.created_at)),
        ]
    }
}

// ---------------------------------------------------------------------------
// BSON helpers
// ---------------------------------------------------------------------------

fn bson_datetime(value: DateTime<Utc>) -> mongodb::bson::DateTime {
    mongodb::bson::DateTime::from_millis(value.timestamp_millis())
}

fn document_i64(document: &Document, key: &str) -> i64 {
    match document.get(key) {
        Some(Bson::Int32(value)) => i64::from(*value),
        Some(Bson::Int64(value)) => *value,
        Some(Bson::Double(value)) => *value as i64,
        _ => 0,
    }
}

fn document_f64(document: &Document, key: &str) -> f64 {
    match document.get(key) {
        Some(Bson::Double(value)) => *value,
        Some(Bson::Int32(value)) => f64::from(*value),
        Some(Bson::Int64(value)) => *value as f64,
        _ => 0.0,
    }
}

fn document_string(document: &Document, key: &str) -> String {
    match document.get(key) {
        Some(Bson::String(value)) => value.clone(),
        _ => String::new(),
    }
}

fn document_datetime(document: &Document, key: &str) -> DateTime<Utc> {
    match document.get(key) {
        Some(Bson::DateTime(value)) => {
            DateTime::from_timestamp_millis(value.timestamp_millis()).unwrap_or_else(zero_time)
        }
        Some(Bson::Timestamp(value)) => {
            DateTime::from_timestamp(value.time as i64, 0).unwrap_or_else(zero_time)
        }
        _ => zero_time(),
    }
}

fn document_object_id(document: &Document, key: &str) -> ObjectId {
    match document.get(key) {
        Some(Bson::ObjectId(value)) => *value,
        _ => ObjectId::from_bytes([0u8; 12]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domains::data::values::{decode_time, format_time};

    fn sample_activity() -> Activity {
        Activity {
            id: 12,
            user_id: 1,
            title: "Gym".to_string(),
            description: "weights".to_string(),
            frequency: "daily".to_string(),
            day_frequency: String::new(),
            day_time: "morning".to_string(),
            privacy_status: "private".to_string(),
            completion_amount: 2,
            is_active: true,
            created_at: Some(decode_time("2026-09-01T10:00:00Z").unwrap()),
            updated_at: Some(decode_time("2026-09-01T10:00:00Z").unwrap()),
            deleted_at: None,
        }
    }

    #[test]
    fn activity_row_matches_header_order() {
        assert_eq!(
            sample_activity().row(),
            vec![
                "12",
                "1",
                "Gym",
                "weights",
                "daily",
                "",
                "morning",
                "private",
                "2",
                "true",
                "2026-09-01T10:00:00Z",
                "2026-09-01T10:00:00Z",
                "",
            ]
        );
    }

    #[test]
    fn mongo_documents_round_trip() {
        let record = ActivityRecord {
            id: ObjectId::parse_str("507f1f77bcf86cd799439011").unwrap(),
            user_id: 1,
            activity_id: 12,
            completion_date: decode_time("2026-09-01T10:00:00.123Z").unwrap(),
            notes: "leg day".to_string(),
            created_at: decode_time("2026-09-01T11:00:00Z").unwrap(),
        };
        let document = record.to_document();
        assert_eq!(ActivityRecord::from_document(&document), record);

        let empty_notes = ActivityRecord {
            notes: String::new(),
            ..record
        };
        assert!(!empty_notes.to_document().contains_key("notes"));

        let transaction = Transaction {
            id: ObjectId::parse_str("507f1f77bcf86cd799439012").unwrap(),
            user_id: 1,
            transaction_type: "outcome".to_string(),
            frequency: "fixed".to_string(),
            payment_frequency: "monthly".to_string(),
            amount: 19.99,
            category: "subs".to_string(),
            description: "netflix".to_string(),
            date: decode_time("2026-01-15T00:00:00Z").unwrap(),
            created_at: decode_time("2026-01-15T00:00:00Z").unwrap(),
            updated_at: decode_time("2026-01-15T00:00:00Z").unwrap(),
        };
        let document = transaction.to_document();
        assert_eq!(Transaction::from_document(&document), transaction);
        assert_eq!(format_time(&transaction.date), "2026-01-15T00:00:00Z");

        let payment = Payment {
            id: ObjectId::parse_str("507f1f77bcf86cd799439013").unwrap(),
            transaction_id: transaction.id,
            user_id: 1,
            amount: 19.99,
            date: decode_time("2026-01-20T00:00:00Z").unwrap(),
            created_at: decode_time("2026-01-20T00:00:00Z").unwrap(),
        };
        let document = payment.to_document();
        assert_eq!(Payment::from_document(&document), payment);
    }

    #[test]
    fn mongo_omits_empty_optional_fields() {
        let transaction = Transaction {
            id: ObjectId::from_bytes([1u8; 12]),
            user_id: 1,
            transaction_type: "income".to_string(),
            frequency: "variable".to_string(),
            payment_frequency: String::new(),
            amount: 1500.0,
            category: "salary".to_string(),
            description: String::new(),
            date: decode_time("2026-02-01T00:00:00Z").unwrap(),
            created_at: decode_time("2026-02-01T00:00:00Z").unwrap(),
            updated_at: decode_time("2026-02-01T00:00:00Z").unwrap(),
        };
        let document = transaction.to_document();
        assert!(!document.contains_key("paymentFrequency"));
        assert!(!document.contains_key("description"));
    }

    #[test]
    fn document_helpers_accept_int32_and_int64() {
        let mut document = Document::new();
        document.insert("userId", 7i32);
        document.insert("activityId", 9i64);
        assert_eq!(document_i64(&document, "userId"), 7);
        assert_eq!(document_i64(&document, "activityId"), 9);
        assert_eq!(document_i64(&document, "missing"), 0);
    }
}
