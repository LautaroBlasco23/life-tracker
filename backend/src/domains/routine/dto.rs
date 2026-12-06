//! Routine request/response DTOs and validation helpers.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::domains::activity::dto::deserialize_string_or_default;
use crate::domains::activity::model::{VALID_DAY_TIMES, VALID_PRIVACY};

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct ActivityIdPosition {
    #[serde(rename = "activityId")]
    pub activity_id: i64,
    pub position: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct CreateRoutineRequest {
    #[serde(deserialize_with = "deserialize_string_or_default")]
    pub title: String,
    #[serde(deserialize_with = "deserialize_string_or_default")]
    pub description: String,
    #[serde(
        rename = "privacyStatus",
        deserialize_with = "deserialize_string_or_default"
    )]
    pub privacy_status: String,
    #[serde(rename = "dayTime", deserialize_with = "deserialize_string_or_default")]
    pub day_time: String,
    #[serde(
        rename = "dayFrequency",
        deserialize_with = "deserialize_string_or_default"
    )]
    pub day_frequency: String,
    #[serde(rename = "activityIds")]
    pub activity_ids: Vec<ActivityIdPosition>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct UpdateRoutineRequest {
    pub title: Option<String>,
    pub description: Option<String>,
    #[serde(rename = "privacyStatus")]
    pub privacy_status: Option<String>,
    #[serde(rename = "dayTime")]
    pub day_time: Option<String>,
    #[serde(rename = "dayFrequency")]
    pub day_frequency: Option<String>,
    #[serde(rename = "activityIds")]
    pub activity_ids: Option<Vec<ActivityIdPosition>>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RoutineActivityItem {
    #[serde(rename = "activityTitle")]
    pub activity_title: String,
    pub description: String,
    pub frequency: String,
    #[serde(rename = "dayFrequency", skip_serializing_if = "String::is_empty")]
    pub day_frequency: String,
    #[serde(rename = "dayTime")]
    pub day_time: String,
    #[serde(rename = "privacyStatus")]
    pub privacy_status: String,
    #[serde(rename = "completionAmount")]
    pub completion_amount: i32,
    #[serde(rename = "activityId")]
    pub activity_id: i64,
    pub position: i32,
    #[serde(rename = "todayCompletions")]
    pub today_completions: i32,
    #[serde(rename = "scheduledToday")]
    pub scheduled_today: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RoutineResponse {
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    pub title: String,
    pub description: String,
    #[serde(rename = "privacyStatus")]
    pub privacy_status: String,
    #[serde(rename = "dayTime")]
    pub day_time: String,
    #[serde(rename = "dayFrequency", skip_serializing_if = "String::is_empty")]
    pub day_frequency: String,
    pub activities: Vec<RoutineActivityItem>,
    #[serde(rename = "isCompletedToday")]
    pub is_completed_today: bool,
    pub id: i64,
    #[serde(rename = "userId")]
    pub user_id: i64,
}

fn length_between(value: &str, min: usize, max: usize) -> bool {
    let len = value.chars().count();
    len >= min && len <= max
}

fn length_at_most(value: &str, max: usize) -> bool {
    value.chars().count() <= max
}

pub fn create_request_is_valid(req: &CreateRoutineRequest) -> bool {
    length_between(&req.title, 1, 255)
        && length_at_most(&req.description, 1000)
        && VALID_PRIVACY.contains(&req.privacy_status.as_str())
        && (req.day_time.is_empty() || VALID_DAY_TIMES.contains(&req.day_time.as_str()))
        && !req.activity_ids.is_empty()
        && req.activity_ids.iter().all(|item| item.activity_id >= 1)
}

pub fn update_request_is_valid(req: &UpdateRoutineRequest) -> bool {
    if let Some(title) = &req.title
        && !length_between(title, 1, 255)
    {
        return false;
    }
    if let Some(description) = &req.description
        && !length_at_most(description, 1000)
    {
        return false;
    }
    if let Some(privacy) = &req.privacy_status
        && !VALID_PRIVACY.contains(&privacy.as_str())
    {
        return false;
    }
    if let Some(day_time) = &req.day_time
        && !VALID_DAY_TIMES.contains(&day_time.as_str())
    {
        return false;
    }
    if let Some(items) = &req.activity_ids
        && items.iter().any(|item| item.activity_id < 1)
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_requires_title_privacy_and_activities() {
        let valid = CreateRoutineRequest {
            title: "Health".into(),
            description: String::new(),
            privacy_status: "private".into(),
            day_time: String::new(),
            day_frequency: String::new(),
            activity_ids: vec![ActivityIdPosition {
                activity_id: 1,
                position: 0,
            }],
        };
        assert!(create_request_is_valid(&valid));
        assert!(!create_request_is_valid(&CreateRoutineRequest {
            title: String::new(),
            ..valid.clone()
        }));
        assert!(!create_request_is_valid(&CreateRoutineRequest {
            privacy_status: "friends".into(),
            ..valid.clone()
        }));
        assert!(!create_request_is_valid(&CreateRoutineRequest {
            activity_ids: vec![],
            ..valid.clone()
        }));
        assert!(!create_request_is_valid(&CreateRoutineRequest {
            activity_ids: vec![ActivityIdPosition {
                activity_id: 0,
                position: 0
            }],
            ..valid
        }));
    }

    #[test]
    fn update_day_time_pointer_must_be_a_valid_value() {
        assert!(update_request_is_valid(&UpdateRoutineRequest::default()));
        assert!(!update_request_is_valid(&UpdateRoutineRequest {
            day_time: Some("".into()),
            ..Default::default()
        }));
        assert!(update_request_is_valid(&UpdateRoutineRequest {
            day_time: Some("evening".into()),
            ..Default::default()
        }));
    }
}
