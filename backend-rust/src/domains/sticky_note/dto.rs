//! Sticky-note request/response DTOs.
//!
//! Mirrors `backend/internal/domain/sticky-note/dto/sticky_note_dto.go`.
//! Every field is optional at the API boundary: a sticky note may carry only a
//! title, only a description, or both. Present values are capped at 255 and
//! 10,000 characters respectively.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Maximum sticky-note title length (`varchar(255)`).
pub const MAX_TITLE_LEN: usize = 255;
/// Maximum sticky-note description length enforced at the API boundary.
pub const MAX_DESCRIPTION_LEN: usize = 10_000;

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct CreateStickyNoteRequest {
    /// `omitempty,max=255`: an explicit empty string is allowed.
    pub title: Option<String>,
    /// `omitempty,max=10000`.
    pub description: Option<String>,
}

impl CreateStickyNoteRequest {
    pub fn validate(&self) -> Result<(), String> {
        validate_optional_fields(self.title.as_deref(), self.description.as_deref())
    }
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct UpdateStickyNoteRequest {
    pub title: Option<String>,
    pub description: Option<String>,
}

impl UpdateStickyNoteRequest {
    pub fn validate(&self) -> Result<(), String> {
        validate_optional_fields(self.title.as_deref(), self.description.as_deref())
    }
}

fn validate_optional_fields(title: Option<&str>, description: Option<&str>) -> Result<(), String> {
    if let Some(title) = title
        && title.chars().count() > MAX_TITLE_LEN
    {
        return Err(format!("Title must be at most {MAX_TITLE_LEN} characters"));
    }
    if let Some(description) = description
        && description.chars().count() > MAX_DESCRIPTION_LEN
    {
        return Err(format!(
            "Description must be at most {MAX_DESCRIPTION_LEN} characters"
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StickyNoteResponse {
    pub created_at: DateTime<Utc>,
    pub edited_at: DateTime<Utc>,
    pub title: String,
    pub description: String,
    pub id: i64,
    pub user_id: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct StickyNoteResponseEnvelope {
    pub message: String,
    pub data: StickyNoteResponse,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct StickyNoteListResponse {
    pub message: String,
    pub data: Vec<StickyNoteResponse>,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct StickyNoteMessageResponse {
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn all_fields_are_optional() {
        assert!(CreateStickyNoteRequest::default().validate().is_ok());
        assert!(
            CreateStickyNoteRequest {
                title: Some(String::new()),
                description: Some(String::new()),
            }
            .validate()
            .is_ok()
        );
        assert!(
            UpdateStickyNoteRequest {
                title: Some("t".repeat(MAX_TITLE_LEN)),
                description: Some("d".repeat(MAX_DESCRIPTION_LEN)),
            }
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn bounds_match_go_tags() {
        assert!(
            CreateStickyNoteRequest {
                title: Some("t".repeat(MAX_TITLE_LEN + 1)),
                description: None,
            }
            .validate()
            .is_err()
        );
        assert!(
            UpdateStickyNoteRequest {
                title: None,
                description: Some("d".repeat(MAX_DESCRIPTION_LEN + 1)),
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn missing_fields_deserialize_to_none() {
        let created: CreateStickyNoteRequest =
            serde_json::from_value(serde_json::json!({"title": "Buy milk"})).unwrap();
        assert_eq!(created.title.as_deref(), Some("Buy milk"));
        assert_eq!(created.description, None);
    }

    #[test]
    fn response_uses_go_json_names() {
        let ts = Utc.with_ymd_and_hms(2024, 2, 3, 4, 5, 6).unwrap();
        let json = serde_json::to_value(StickyNoteResponse {
            created_at: ts,
            edited_at: ts,
            title: "T".into(),
            description: "D".into(),
            id: 2,
            user_id: 3,
        })
        .unwrap();
        assert_eq!(json["createdAt"], "2024-02-03T04:05:06Z");
        assert_eq!(json["editedAt"], "2024-02-03T04:05:06Z");
        assert_eq!(json["userId"], 3);
        assert!(json.get("user_id").is_none());
    }
}
