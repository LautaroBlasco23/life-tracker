//! Social DTOs: follow/subscription payloads and public profile cards.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::domains::activity::dto::StreakInfo;
use crate::domains::routine::dto::RoutineActivityItem;

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct FollowResponse {
    pub status: String,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct SubscribeRequest {
    #[serde(rename = "sourceType")]
    pub source_type: String,
    #[serde(rename = "sourceId")]
    pub source_id: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SubscriptionResponse {
    #[serde(rename = "sourceType")]
    pub source_type: String,
    #[serde(rename = "sourceId")]
    pub source_id: i64,
    #[serde(rename = "clonedId")]
    pub cloned_id: i64,
    pub id: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct FollowerItem {
    pub username: String,
    #[serde(rename = "firstName")]
    pub first_name: String,
    #[serde(rename = "lastName")]
    pub last_name: String,
    #[serde(rename = "userId")]
    pub user_id: i64,
}

/// OpenAPI schema mirroring `infrastructure::pagination::Page<FollowerItem>`.
/// The runtime response uses the shared `Page` type; this struct documents the
/// identical JSON shape without depending on a schema impl in the foundation.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct FollowerPage {
    pub items: Vec<FollowerItem>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
    pub pages: i64,
}

impl FollowerPage {
    pub fn from_page(page: crate::infrastructure::pagination::Page<FollowerItem>) -> Self {
        Self {
            items: page.items,
            total: page.total,
            limit: page.limit,
            offset: page.offset,
            pages: page.pages,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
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

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PublicRoutineCard {
    pub id: i64,
    pub title: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub streak: Option<StreakInfo>,
    pub activities: Vec<RoutineActivityItem>,
    pub subscribed: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PublicActivityCard {
    pub id: i64,
    pub title: String,
    pub description: String,
    pub frequency: String,
    #[serde(rename = "dayFrequency", skip_serializing_if = "String::is_empty")]
    pub day_frequency: String,
    #[serde(rename = "dayTime")]
    pub day_time: String,
    #[serde(rename = "completionAmount")]
    pub completion_amount: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub streak: Option<StreakInfo>,
    pub subscribed: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PublicProfileResponse {
    #[serde(flatten)]
    pub card: PublicUserCard,
    #[serde(rename = "followersCount")]
    pub followers_count: i64,
    #[serde(rename = "followingCount")]
    pub following_count: i64,
    #[serde(rename = "publicRoutinesCount")]
    pub public_routines_count: i64,
    #[serde(rename = "publicActivitiesCount")]
    pub public_activities_count: i64,
    #[serde(rename = "canViewContent")]
    pub can_view_content: bool,
    pub routines: Vec<PublicRoutineCard>,
    pub activities: Vec<PublicActivityCard>,
}

pub fn subscribe_request_is_valid(req: &SubscribeRequest) -> bool {
    matches!(req.source_type.as_str(), "activity" | "routine") && req.source_id >= 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscribe_validation_matches_go_tags() {
        assert!(subscribe_request_is_valid(&SubscribeRequest {
            source_type: "activity".into(),
            source_id: 1
        }));
        assert!(subscribe_request_is_valid(&SubscribeRequest {
            source_type: "routine".into(),
            source_id: 9
        }));
        assert!(!subscribe_request_is_valid(&SubscribeRequest {
            source_type: "meditation".into(),
            source_id: 1
        }));
        assert!(!subscribe_request_is_valid(&SubscribeRequest {
            source_type: "activity".into(),
            source_id: 0
        }));
    }

    #[test]
    fn profile_serializes_flat_user_card() {
        let profile = PublicProfileResponse {
            card: PublicUserCard {
                profile_pic_url: None,
                username: "alice".into(),
                first_name: "Alice".into(),
                last_name: "A".into(),
                profile_privacy_status: "public".into(),
                follow_status: String::new(),
                id: 1,
                is_following: false,
            },
            followers_count: 0,
            following_count: 0,
            public_routines_count: 0,
            public_activities_count: 0,
            can_view_content: false,
            routines: vec![],
            activities: vec![],
        };
        let json = serde_json::to_value(&profile).unwrap();
        assert_eq!(json["username"], "alice");
        assert_eq!(json["followStatus"], "");
        assert_eq!(json["followersCount"], 0);
        assert_eq!(json["canViewContent"], false);
        assert_eq!(json["routines"], serde_json::json!([]));
        assert_eq!(json["activities"], serde_json::json!([]));
        assert!(json.get("profilePicUrl").is_none());
    }
}
