//! Activity request/response DTOs, JSON field names and Go-compatible
//! validation helpers.

use chrono::{DateTime, FixedOffset, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::model::{VALID_DAY_TIMES, VALID_FREQUENCIES, VALID_PRIVACY};

/// Go JSON unmarshals `null` into a string as a no-op (leaving ""). Serde
/// would reject it, so request strings use this deserializer.
pub fn deserialize_string_or_default<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

/// `routineDTO.RoutineRef` embedded in activity responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RoutineRef {
    pub id: i64,
    pub title: String,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct CreateActivityRequest {
    #[serde(deserialize_with = "deserialize_string_or_default")]
    pub title: String,
    #[serde(deserialize_with = "deserialize_string_or_default")]
    pub description: String,
    #[serde(deserialize_with = "deserialize_string_or_default")]
    pub frequency: String,
    #[serde(
        rename = "dayFrequency",
        deserialize_with = "deserialize_string_or_default"
    )]
    pub day_frequency: String,
    #[serde(rename = "dayTime", deserialize_with = "deserialize_string_or_default")]
    pub day_time: String,
    #[serde(rename = "completionAmount")]
    pub completion_amount: i32,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct UpdateActivityRequest {
    pub title: Option<String>,
    pub description: Option<String>,
    #[serde(rename = "completionAmount")]
    pub completion_amount: Option<i32>,
    pub frequency: Option<String>,
    #[serde(rename = "dayFrequency")]
    pub day_frequency: Option<String>,
    #[serde(rename = "dayTime")]
    pub day_time: Option<String>,
    #[serde(rename = "isActive")]
    pub is_active: Option<bool>,
    #[serde(rename = "privacyStatus")]
    pub privacy_status: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct StreakInfo {
    pub current: i32,
    pub longest: i32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ActivityResponse {
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub streak: Option<StreakInfo>,
    pub title: String,
    #[serde(rename = "dayFrequency", skip_serializing_if = "String::is_empty")]
    pub day_frequency: String,
    #[serde(rename = "dayTime")]
    pub day_time: String,
    pub frequency: String,
    pub description: String,
    pub id: i64,
    #[serde(rename = "completionAmount")]
    pub completion_amount: i32,
    #[serde(rename = "userId")]
    pub user_id: i64,
    #[serde(rename = "todayCompletions")]
    pub today_completions: i32,
    #[serde(rename = "isActive")]
    pub is_active: bool,
    #[serde(rename = "isCompletedToday")]
    pub is_completed_today: bool,
    #[serde(rename = "privacyStatus")]
    pub privacy_status: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub routines: Vec<RoutineRef>,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct RecordActivityRequest {
    #[serde(rename = "completionDate")]
    pub completion_date: Option<DateTime<FixedOffset>>,
    #[serde(deserialize_with = "deserialize_string_or_default")]
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ActivityRecordResponse {
    #[serde(rename = "completionDate")]
    pub completion_date: DateTime<Utc>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(rename = "activityId")]
    pub activity_id: i64,
    #[serde(rename = "userId")]
    pub user_id: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ActivityStatsResponse {
    pub title: String,
    #[serde(rename = "recentRecords")]
    pub recent_records: Vec<ActivityRecordResponse>,
    #[serde(rename = "activityId")]
    pub activity_id: i64,
    #[serde(rename = "totalCompletions")]
    pub total_completions: i64,
    #[serde(rename = "currentStreak")]
    pub current_streak: i32,
    #[serde(rename = "longestStreak")]
    pub longest_streak: i32,
    #[serde(rename = "completionRate")]
    pub completion_rate: f64,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct ActivityFilter {
    #[serde(default)]
    pub frequency: String,
    #[serde(default)]
    pub day_time: String,
    #[serde(default)]
    pub scheduled_for: String,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct RevertCompletionRequest {
    #[serde(rename = "targetDate")]
    pub target_date: Option<DateTime<FixedOffset>>,
}

/// Go `min=1,max=255` on a string uses rune count.
fn length_between(value: &str, min: usize, max: usize) -> bool {
    let len = value.chars().count();
    len >= min && len <= max
}

fn length_at_most(value: &str, max: usize) -> bool {
    value.chars().count() <= max
}

pub fn create_request_is_valid(req: &CreateActivityRequest) -> bool {
    length_between(&req.title, 1, 255)
        && length_at_most(&req.description, 1000)
        && VALID_FREQUENCIES.contains(&req.frequency.as_str())
        && VALID_DAY_TIMES.contains(&req.day_time.as_str())
        && req.completion_amount >= 1
}

pub fn update_request_is_valid(req: &UpdateActivityRequest) -> bool {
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
    if let Some(amount) = req.completion_amount
        && amount < 1
    {
        return false;
    }
    if let Some(frequency) = &req.frequency
        && !VALID_FREQUENCIES.contains(&frequency.as_str())
    {
        return false;
    }
    if let Some(day_time) = &req.day_time
        && !VALID_DAY_TIMES.contains(&day_time.as_str())
    {
        return false;
    }
    if let Some(privacy) = &req.privacy_status
        && !VALID_PRIVACY.contains(&privacy.as_str())
    {
        return false;
    }
    true
}

pub fn record_request_is_valid(req: &RecordActivityRequest) -> bool {
    length_at_most(&req.notes, 500)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_request_uses_go_camel_case_field_names() {
        let req: CreateActivityRequest = serde_json::from_value(serde_json::json!({
            "title": "Run",
            "description": null,
            "frequency": "daily",
            "dayFrequency": null,
            "dayTime": "morning",
            "completionAmount": 1,
            "privacyStatus": "ignored-by-go-dto"
        }))
        .expect("Go-shaped create body");
        assert_eq!(req.title, "Run");
        assert_eq!(req.description, "");
        assert_eq!(req.frequency, "daily");
        assert_eq!(req.day_frequency, "");
        assert_eq!(req.day_time, "morning");
        assert_eq!(req.completion_amount, 1);
        assert!(create_request_is_valid(&req));
    }

    #[test]
    fn update_request_uses_go_camel_case_field_names() {
        let req: UpdateActivityRequest = serde_json::from_value(serde_json::json!({
            "completionAmount": 2,
            "dayFrequency": "[]",
            "dayTime": "evening",
            "isActive": false,
            "privacyStatus": "public"
        }))
        .expect("Go-shaped update body");
        assert_eq!(req.completion_amount, Some(2));
        assert_eq!(req.day_frequency.as_deref(), Some("[]"));
        assert_eq!(req.day_time.as_deref(), Some("evening"));
        assert_eq!(req.is_active, Some(false));
        assert_eq!(req.privacy_status.as_deref(), Some("public"));
    }

    #[test]
    fn create_validation_mirrors_validator_tags() {
        let valid = CreateActivityRequest {
            title: "Run".into(),
            description: "".into(),
            frequency: "daily".into(),
            day_frequency: "".into(),
            day_time: "morning".into(),
            completion_amount: 1,
        };
        assert!(create_request_is_valid(&valid));

        assert!(!create_request_is_valid(&CreateActivityRequest {
            title: "".into(),
            ..valid.clone()
        }));
        assert!(!create_request_is_valid(&CreateActivityRequest {
            completion_amount: 0,
            ..valid.clone()
        }));
        assert!(!create_request_is_valid(&CreateActivityRequest {
            frequency: "yearly".into(),
            ..valid.clone()
        }));
        assert!(!create_request_is_valid(&CreateActivityRequest {
            day_time: "noon".into(),
            ..valid.clone()
        }));
        assert!(!create_request_is_valid(&CreateActivityRequest {
            title: "x".repeat(256),
            ..valid
        }));
    }

    #[test]
    fn update_validation_respects_pointer_semantics() {
        assert!(update_request_is_valid(&UpdateActivityRequest::default()));
        assert!(!update_request_is_valid(&UpdateActivityRequest {
            title: Some("".into()),
            ..Default::default()
        }));
        assert!(!update_request_is_valid(&UpdateActivityRequest {
            completion_amount: Some(0),
            ..Default::default()
        }));
        assert!(!update_request_is_valid(&UpdateActivityRequest {
            privacy_status: Some("friends".into()),
            ..Default::default()
        }));
        assert!(update_request_is_valid(&UpdateActivityRequest {
            description: Some("".into()),
            ..Default::default()
        }));
    }

    #[test]
    fn response_omits_optional_keys_like_go() {
        let response = ActivityResponse {
            created_at: DateTime::from_timestamp(0, 0).unwrap(),
            updated_at: DateTime::from_timestamp(0, 0).unwrap(),
            streak: None,
            title: "Run".into(),
            day_frequency: "".into(),
            day_time: "morning".into(),
            frequency: "daily".into(),
            description: "".into(),
            id: 1,
            completion_amount: 1,
            user_id: 1,
            today_completions: 0,
            is_active: true,
            is_completed_today: false,
            privacy_status: "private".into(),
            routines: Vec::new(),
        };
        let json = serde_json::to_value(&response).unwrap();
        assert!(json.get("dayFrequency").is_none());
        assert!(json.get("streak").is_none());
        assert!(json.get("routines").is_none());
        assert_eq!(json["privacyStatus"], "private");
        assert_eq!(json["isCompletedToday"], false);
    }

    #[test]
    fn record_notes_limit_is_500_runes() {
        let ok = RecordActivityRequest {
            completion_date: None,
            notes: "x".repeat(500),
        };
        assert!(record_request_is_valid(&ok));
        let too_long = RecordActivityRequest {
            completion_date: None,
            notes: "x".repeat(501),
        };
        assert!(!record_request_is_valid(&too_long));
    }
}
