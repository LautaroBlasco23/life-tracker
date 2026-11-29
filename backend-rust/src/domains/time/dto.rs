//! Wire types for the time domain.
//!
//! Mirrors `backend/internal/domain/time/dto`.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateTimeRecordRequest {
    pub category: String,
    pub description: String,
    #[serde(rename = "durationMinutes")]
    pub duration_minutes: i64,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct UpdateTimeRecordRequest {
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "durationMinutes", default)]
    pub duration_minutes: Option<i64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TimeRecordResponse {
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    pub category: String,
    pub description: String,
    pub id: i64,
    #[serde(rename = "durationMinutes")]
    pub duration_minutes: i64,
}

/// Parsed list filter. Date bounds are naive calendar dates in the request
/// timezone; `month`/`year` are only set when the controller accepted them.
#[derive(Debug, Clone, Default)]
pub struct TimeRecordFilter {
    pub start_date: Option<NaiveDate>,
    pub end_date: Option<NaiveDate>,
    pub month: Option<i32>,
    pub year: Option<i32>,
    pub category: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TimeStatsResponse {
    #[serde(rename = "categoryTotals")]
    pub category_totals: BTreeMap<String, i64>,
    #[serde(rename = "topCategory")]
    pub top_category: String,
    #[serde(rename = "totalMinutes")]
    pub total_minutes: i64,
    #[serde(rename = "recordCount")]
    pub record_count: i64,
    #[serde(rename = "topCategoryMinutes")]
    pub top_category_minutes: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TimeRecordEnvelope {
    pub message: String,
    pub data: TimeRecordResponse,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TimeRecordListEnvelope {
    pub message: String,
    pub data: Vec<TimeRecordResponse>,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TimeStatsEnvelope {
    pub message: String,
    pub data: TimeStatsResponse,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TimeMessageEnvelope {
    pub message: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = TimeErrorResponse)]
pub struct TimeErrorResponse {
    pub error: String,
}
