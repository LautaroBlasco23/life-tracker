//! Wire types for the calendar domain.
//!
//! Mirrors `backend/internal/domain/calendar/dto`: the same JSON field names,
//! omitempty behavior and binding rules (validated by the handlers).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Scope of an update or delete on an event that belongs to a recurring
/// series. An empty scope means "occurrence".
pub const SCOPE_OCCURRENCE: &str = "occurrence";
/// Applies a change to every occurrence of the series.
pub const SCOPE_SERIES: &str = "series";

/// The only recurrence rule supported so far.
pub const RECURRENCE_RULE_WEEKLY: &str = "weekly";

/// Recurrence of a new event. Only `weekly` is supported; `until` is required
/// and bounds the last occurrence.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CalendarRecurrenceRequest {
    #[schema(example = "weekly")]
    pub rule: String,
    #[serde(default)]
    pub interval: Option<i32>,
    #[serde(default)]
    pub until: Option<DateTime<Utc>>,
    /// Day names the series repeats on (e.g. `["monday","friday"]`). An
    /// omitted list defaults to the start date's weekday.
    #[serde(default)]
    pub weekdays: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateCalendarEventRequest {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub category: String,
    #[serde(rename = "startAt")]
    pub start_at: DateTime<Utc>,
    #[serde(rename = "endAt")]
    pub end_at: DateTime<Utc>,
    #[serde(default)]
    pub recurrence: Option<CalendarRecurrenceRequest>,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct UpdateCalendarEventRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(rename = "startAt", default)]
    pub start_at: Option<DateTime<Utc>>,
    #[serde(rename = "endAt", default)]
    pub end_at: Option<DateTime<Utc>>,
    /// `occurrence` (default) or `series`.
    #[serde(default)]
    pub scope: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CalendarEventResponse {
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    pub title: String,
    pub description: String,
    pub category: String,
    #[serde(rename = "startAt")]
    pub start_at: DateTime<Utc>,
    #[serde(rename = "endAt")]
    pub end_at: DateTime<Utc>,
    pub id: i64,
    #[serde(rename = "seriesId", skip_serializing_if = "Option::is_none")]
    pub series_id: Option<String>,
    #[serde(rename = "occurrenceIndex", skip_serializing_if = "Option::is_none")]
    pub occurrence_index: Option<i32>,
    #[serde(rename = "recurrenceRule", skip_serializing_if = "Option::is_none")]
    pub recurrence_rule: Option<String>,
    #[serde(rename = "recurrenceUntil", skip_serializing_if = "Option::is_none")]
    pub recurrence_until: Option<DateTime<Utc>>,
    #[serde(rename = "recurrenceInterval", skip_serializing_if = "Option::is_none")]
    pub recurrence_interval: Option<i32>,
    #[serde(rename = "recurrenceWeekdays", skip_serializing_if = "Option::is_none")]
    pub recurrence_weekdays: Option<String>,
}

/// Envelope returned by create/update/get.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CalendarEventEnvelope {
    pub message: String,
    pub data: CalendarEventResponse,
}

/// Envelope returned by the range listing.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CalendarEventListEnvelope {
    pub message: String,
    pub data: Vec<CalendarEventResponse>,
    pub count: i64,
}

/// Envelope returned by delete.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CalendarMessageEnvelope {
    pub message: String,
}

/// Error envelope shared by every calendar endpoint.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = CalendarErrorResponse)]
pub struct CalendarErrorResponse {
    pub error: String,
}
