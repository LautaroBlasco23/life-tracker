//! Wire types for the reminder domain.
//!
//! Mirrors `backend/internal/domain/reminder/dto`.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub const PRIVACY_PUBLIC: &str = "public";
pub const PRIVACY_PRIVATE: &str = "private";

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateReminderRequest {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "dueAt")]
    pub due_at: DateTime<Utc>,
    #[serde(rename = "activeFrom", default)]
    pub active_from: Option<DateTime<Utc>>,
    #[serde(rename = "privacyStatus", default)]
    pub privacy_status: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct UpdateReminderRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "dueAt", default)]
    pub due_at: Option<DateTime<Utc>>,
    #[serde(rename = "activeFrom", default)]
    pub active_from: Option<DateTime<Utc>>,
    #[serde(rename = "privacyStatus", default)]
    pub privacy_status: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ReminderResponse {
    pub id: i64,
    #[serde(rename = "userId")]
    pub user_id: i64,
    pub title: String,
    pub description: String,
    #[serde(rename = "dueAt")]
    pub due_at: DateTime<Utc>,
    #[serde(rename = "activeFrom", skip_serializing_if = "Option::is_none")]
    pub active_from: Option<DateTime<Utc>>,
    #[serde(rename = "completedAt", skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<DateTime<Utc>>,
    #[serde(rename = "privacyStatus")]
    pub privacy_status: String,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ReminderEnvelope {
    pub message: String,
    pub data: ReminderResponse,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ReminderListEnvelope {
    pub message: String,
    pub data: Vec<ReminderResponse>,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ReminderMessageEnvelope {
    pub message: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = ReminderErrorResponse)]
pub struct ReminderErrorResponse {
    pub error: String,
}
