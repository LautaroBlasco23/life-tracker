//! `user` models and wire DTOs.
//!
//! Mirrors `backend/internal/domain/user/model/user_model.go` and
//! `backend/internal/domain/user/dto/user_dto.go`. JSON field names, omitempty
//! behavior and the `users` table columns are kept 1:1 with Go/GORM.

use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::postgres::PgRow;
use utoipa::ToSchema;

/// Go's zero `time.Time` value (`0001-01-01T00:00:00Z`), used when a nullable
/// timestamp column was never populated.
pub fn go_zero_time() -> DateTime<Utc> {
    NaiveDate::from_ymd_opt(1, 1, 1)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(|naive| naive.and_utc())
        .unwrap_or(DateTime::<Utc>::MIN_UTC)
}

/// Row shape of the `users` table (after migration 000011 moved username to
/// `auths`). `deleted_at` stays out of the struct: every query applies GORM's
/// default soft-delete scope (`deleted_at IS NULL`) explicitly.
#[derive(Debug, Clone)]
pub struct UserRow {
    pub id: i64,
    pub first_name: String,
    pub last_name: String,
    pub profile_pic_url: Option<String>,
    pub thumbnail_url: Option<String>,
    pub timezone: Option<String>,
    pub profile_privacy_status: String,
    pub onboarding_completed_at: Option<DateTime<Utc>>,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
}

// `sqlx`'s `FromRow` derive lives behind the `macros` feature, which the
// foundation crate does not enable. Implement the (feature-free) trait
// manually so row mapping stays type-checked.
impl<'r> sqlx::FromRow<'r, PgRow> for UserRow {
    fn from_row(row: &'r PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            first_name: row.try_get("first_name")?,
            last_name: row.try_get("last_name")?,
            profile_pic_url: row.try_get("profile_pic_url")?,
            thumbnail_url: row.try_get("thumbnail_url")?,
            timezone: row.try_get("timezone")?,
            profile_privacy_status: row.try_get("profile_privacy_status")?,
            onboarding_completed_at: row.try_get("onboarding_completed_at")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }
}

impl UserRow {
    /// GORM `User.ToResponse`: `OnboardingCompleted` is `completedAt != nil`.
    pub fn to_response(&self, email: &str, username: &str) -> UserResponse {
        UserResponse {
            created_at: self.created_at.unwrap_or_else(go_zero_time),
            updated_at: self.updated_at.unwrap_or_else(go_zero_time),
            profile_pic_url: self.profile_pic_url.clone(),
            thumbnail_url: self.thumbnail_url.clone(),
            timezone: self.timezone.clone(),
            username: username.to_string(),
            first_name: self.first_name.clone(),
            last_name: self.last_name.clone(),
            email: email.to_string(),
            profile_privacy_status: self.profile_privacy_status.clone(),
            onboarding_completed: self.onboarding_completed_at.is_some(),
            id: self.id,
        }
    }

    /// `User.GetTimezoneLocation`: nil/empty/unknown names fall back to UTC.
    ///
    /// Go resolves the special name `Local` to the server's local zone. The
    /// stored value is preserved, but `chrono_tz` cannot represent `Local`, so
    /// calculations for it fall back to UTC.
    pub fn timezone_location(&self) -> Tz {
        self.timezone
            .as_deref()
            .filter(|value| !value.is_empty())
            .and_then(|value| Tz::from_str(value).ok())
            .unwrap_or(Tz::UTC)
    }
}

/// `dto.UserResponse`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct UserResponse {
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    #[serde(rename = "profilePicUrl", skip_serializing_if = "Option::is_none")]
    pub profile_pic_url: Option<String>,
    #[serde(rename = "thumbnailUrl", skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    pub username: String,
    #[serde(rename = "firstName")]
    pub first_name: String,
    #[serde(rename = "lastName")]
    pub last_name: String,
    pub email: String,
    #[serde(
        rename = "profilePrivacyStatus",
        skip_serializing_if = "String::is_empty"
    )]
    pub profile_privacy_status: String,
    #[serde(rename = "onboardingCompleted")]
    pub onboarding_completed: bool,
    pub id: i64,
}

/// `dto.PublicUserCard`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct PublicUserCard {
    #[serde(rename = "profilePicUrl", skip_serializing_if = "Option::is_none")]
    pub profile_pic_url: Option<String>,
    pub username: String,
    #[serde(rename = "firstName")]
    pub first_name: String,
    #[serde(rename = "lastName")]
    pub last_name: String,
    #[serde(rename = "profilePrivacyStatus")]
    pub profile_privacy_status: String,
    #[serde(rename = "followStatus")]
    pub follow_status: String,
    pub id: i64,
    #[serde(rename = "isFollowing")]
    pub is_following: bool,
}

/// `dto.CreateUserRequest`. Not exposed by a route today, kept for parity.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct CreateUserRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(rename = "firstName")]
    pub first_name: String,
    #[serde(rename = "lastName")]
    pub last_name: String,
    pub email: String,
    pub password: String,
    #[serde(rename = "profilePicUrl", skip_serializing_if = "Option::is_none")]
    pub profile_pic_url: Option<String>,
}

/// `dto.UpdateUserRequest` (all fields optional; pointer fields distinguish
/// absent from present).
#[derive(Debug, Clone, Default, Deserialize, Serialize, ToSchema)]
pub struct UpdateUserRequest {
    #[serde(rename = "firstName", skip_serializing_if = "Option::is_none")]
    pub first_name: Option<String>,
    #[serde(rename = "lastName", skip_serializing_if = "Option::is_none")]
    pub last_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(rename = "profilePicUrl", skip_serializing_if = "Option::is_none")]
    pub profile_pic_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(
        rename = "profilePrivacyStatus",
        skip_serializing_if = "Option::is_none"
    )]
    pub profile_privacy_status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserEnvelope {
    pub message: String,
    pub data: UserResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UsersListResponse {
    pub message: String,
    pub data: Vec<PublicUserCard>,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserSearchResponse {
    pub data: Vec<PublicUserCard>,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserCardEnvelope {
    pub data: PublicUserCard,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UsernameAvailability {
    pub available: bool,
    pub username: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EmailAvailability {
    pub available: bool,
    pub email: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserMessageResponse {
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserErrorResponse {
    pub error: String,
}

/// Multipart upload documentation schema (`image` field, binary).
#[derive(Debug, Clone, ToSchema)]
pub struct ProfileImageUpload {
    #[schema(format = Binary)]
    pub image: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> UserRow {
        UserRow {
            id: 1,
            first_name: "John".into(),
            last_name: "Doe".into(),
            profile_pic_url: Some("http://example.com/pic.jpg".into()),
            thumbnail_url: None,
            timezone: Some("America/New_York".into()),
            profile_privacy_status: "public".into(),
            onboarding_completed_at: Some(go_zero_time()),
            created_at: Some(go_zero_time()),
            updated_at: Some(go_zero_time()),
        }
    }

    #[test]
    fn to_response_matches_go_field_names() {
        let response = row().to_response("john@example.com", "johndoe");
        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(json["id"], 1);
        assert_eq!(json["firstName"], "John");
        assert_eq!(json["lastName"], "Doe");
        assert_eq!(json["email"], "john@example.com");
        assert_eq!(json["username"], "johndoe");
        assert_eq!(json["profilePicUrl"], "http://example.com/pic.jpg");
        assert!(json.get("thumbnailUrl").is_none());
        assert_eq!(json["profilePrivacyStatus"], "public");
        assert_eq!(json["onboardingCompleted"], true);
        assert_eq!(json["createdAt"], "0001-01-01T00:00:00Z");
    }

    #[test]
    fn to_response_marks_onboarding_completed_false_when_null() {
        let mut user = row();
        user.onboarding_completed_at = None;
        user.profile_privacy_status = String::new();
        let json = serde_json::to_value(user.to_response("a@b.c", "u")).unwrap();
        assert_eq!(json["onboardingCompleted"], false);
        // UserResponse.profilePrivacyStatus has omitempty.
        assert!(json.get("profilePrivacyStatus").is_none());
    }

    #[test]
    fn timezone_defaults_to_utc() {
        let mut user = row();
        assert_eq!(user.timezone_location().name(), "America/New_York");
        user.timezone = None;
        assert_eq!(user.timezone_location().name(), "UTC");
        user.timezone = Some(String::new());
        assert_eq!(user.timezone_location().name(), "UTC");
        user.timezone = Some("Invalid/Timezone".into());
        assert_eq!(user.timezone_location().name(), "UTC");
        // Go resolves `Local` to the server zone; chrono_tz cannot, so the
        // stored value is preserved but calculations use UTC.
        user.timezone = Some("Local".into());
        assert_eq!(user.timezone_location().name(), "UTC");
    }

    #[test]
    fn update_request_distinguishes_absent_from_null() {
        let absent: UpdateUserRequest = serde_json::from_str("{}").unwrap();
        assert!(absent.first_name.is_none());

        let null: UpdateUserRequest = serde_json::from_str(r#"{"firstName":null}"#).unwrap();
        assert!(null.first_name.is_none());

        let value: UpdateUserRequest =
            serde_json::from_str(r#"{"firstName":"A","profilePrivacyStatus":"private"}"#).unwrap();
        assert_eq!(value.first_name.as_deref(), Some("A"));
        assert_eq!(value.profile_privacy_status.as_deref(), Some("private"));
    }

    #[test]
    fn public_card_serialization_matches_go() {
        let card = PublicUserCard {
            profile_pic_url: None,
            username: "u".into(),
            first_name: "F".into(),
            last_name: "L".into(),
            profile_privacy_status: "public".into(),
            follow_status: "none".into(),
            id: 3,
            is_following: false,
        };
        let json = serde_json::to_value(&card).unwrap();
        assert!(json.get("profilePicUrl").is_none());
        assert_eq!(json["followStatus"], "none");
        assert_eq!(json["isFollowing"], false);
    }
}
