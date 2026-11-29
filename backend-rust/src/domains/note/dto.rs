//! Note request/response DTOs.
//!
//! Mirrors `backend/internal/domain/note/dto/note_dto.go`:
//!
//! * `CreateNoteRequest.title` is required, 1–255 characters;
//! * `CreateNoteRequest.content` is optional (defaults to `""`) and capped at
//!   1,000,000 characters (the column itself is unlimited);
//! * `UpdateNoteRequest` patches either field independently, with the same
//!   bounds applied only to present values;
//! * `NoteFilter.q` is the `?q=` search box (empty means no filter);
//! * `NotePositionItem` is `{id, groupId?, position}` and `id` must be non-zero.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Maximum note title length (`varchar(255)`).
pub const MAX_TITLE_LEN: usize = 255;
/// Maximum note content length enforced at the API boundary.
pub const MAX_CONTENT_LEN: usize = 1_000_000;

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct CreateNoteRequest {
    /// Missing title binds to `""` and fails the required check, like Gin.
    #[serde(default)]
    pub title: String,
    /// Notes may be created with a title only.
    #[serde(default)]
    pub content: String,
}

impl CreateNoteRequest {
    /// Apply the Go `binding` tags: `title required,min=1,max=255` and
    /// `content max=1000000`.
    pub fn validate(&self) -> Result<(), String> {
        let title_len = self.title.chars().count();
        if title_len == 0 {
            return Err("Title is required".to_string());
        }
        if title_len > MAX_TITLE_LEN {
            return Err(format!("Title must be at most {MAX_TITLE_LEN} characters"));
        }
        if self.content.chars().count() > MAX_CONTENT_LEN {
            return Err(format!(
                "Content must be at most {MAX_CONTENT_LEN} characters"
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct UpdateNoteRequest {
    /// `omitempty,min=1,max=255`: omitted leaves the title untouched; an
    /// explicit empty string is rejected.
    pub title: Option<String>,
    /// `omitempty,max=1000000`: an explicit empty string is allowed.
    pub content: Option<String>,
}

impl UpdateNoteRequest {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(title) = &self.title {
            let title_len = title.chars().count();
            if title_len == 0 {
                return Err("Title cannot be empty".to_string());
            }
            if title_len > MAX_TITLE_LEN {
                return Err(format!("Title must be at most {MAX_TITLE_LEN} characters"));
            }
        }
        if let Some(content) = &self.content
            && content.chars().count() > MAX_CONTENT_LEN
        {
            return Err(format!(
                "Content must be at most {MAX_CONTENT_LEN} characters"
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct NotePositionItem {
    /// `binding:"required"`: zero is rejected.
    pub id: i64,
    #[serde(default, rename = "groupId")]
    pub group_id: Option<i64>,
    #[serde(default)]
    pub position: i32,
}

impl NotePositionItem {
    pub fn validate(&self) -> Result<(), String> {
        if self.id <= 0 {
            return Err("Item id is required".to_string());
        }
        if let Some(group_id) = self.group_id
            && group_id < 0
        {
            return Err("Item groupId must be positive".to_string());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct ReorderNotesRequest {
    /// `binding:"required,min=1,dive"`: at least one item, each validated.
    pub items: Vec<NotePositionItem>,
}

impl ReorderNotesRequest {
    pub fn validate(&self) -> Result<(), String> {
        if self.items.is_empty() {
            return Err("Items are required".to_string());
        }
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

/// `?q=` free-text filter. Absent or empty disables filtering.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct NoteFilter {
    #[serde(default)]
    pub q: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteResponse {
    pub created_at: DateTime<Utc>,
    pub edited_at: DateTime<Utc>,
    pub title: String,
    pub content: String,
    pub group_id: Option<i64>,
    pub position: i32,
    pub id: i64,
    pub user_id: i64,
}

/// `{message, data}` envelope returned by create/get/update.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NoteResponseEnvelope {
    pub message: String,
    pub data: NoteResponse,
}

/// `{message, data, count}` envelope returned by the list endpoint.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NoteListResponse {
    pub message: String,
    pub data: Vec<NoteResponse>,
    pub count: usize,
}

/// `{message}` envelope used by delete/reorder and error responses.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NoteMessageResponse {
    pub message: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NoteImageData {
    pub url: String,
}

/// `{message, data:{url}}` envelope returned by the image upload endpoint.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NoteImageResponse {
    pub message: String,
    pub data: NoteImageData,
}

/// Multipart body documentation for `POST /api/notes/images`.
#[derive(Debug, ToSchema)]
pub struct UploadNoteImageBody {
    #[schema(format = Binary, value_type = String)]
    pub image: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn create_requires_a_non_empty_title() {
        assert!(CreateNoteRequest::default().validate().is_err());
        assert!(
            CreateNoteRequest {
                title: "A".into(),
                content: String::new(),
            }
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn create_enforces_title_and_content_bounds() {
        let ok_title = CreateNoteRequest {
            title: "t".repeat(MAX_TITLE_LEN),
            content: "c".repeat(MAX_CONTENT_LEN),
        };
        assert!(ok_title.validate().is_ok());

        let long_title = CreateNoteRequest {
            title: "t".repeat(MAX_TITLE_LEN + 1),
            content: String::new(),
        };
        assert!(long_title.validate().is_err());

        let long_content = CreateNoteRequest {
            title: "ok".into(),
            content: "c".repeat(MAX_CONTENT_LEN + 1),
        };
        assert!(long_content.validate().is_err());
    }

    #[test]
    fn update_rejects_present_empty_title_but_allows_empty_content() {
        assert!(
            UpdateNoteRequest {
                title: Some(String::new()),
                content: None,
            }
            .validate()
            .is_err()
        );
        assert!(
            UpdateNoteRequest {
                title: None,
                content: Some(String::new()),
            }
            .validate()
            .is_ok()
        );
        assert!(UpdateNoteRequest::default().validate().is_ok());
    }

    #[test]
    fn reorder_requires_items_and_non_zero_ids() {
        assert!(ReorderNotesRequest { items: vec![] }.validate().is_err());
        assert!(
            ReorderNotesRequest {
                items: vec![NotePositionItem {
                    id: 0,
                    group_id: None,
                    position: 0,
                }],
            }
            .validate()
            .is_err()
        );
        assert!(
            ReorderNotesRequest {
                items: vec![NotePositionItem {
                    id: 1,
                    group_id: Some(2),
                    position: 3,
                }],
            }
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn request_defaults_match_gin_zero_values() {
        let created: CreateNoteRequest = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(created.title, "");
        assert_eq!(created.content, "");

        let update: UpdateNoteRequest =
            serde_json::from_value(serde_json::json!({"content": ""})).unwrap();
        assert_eq!(update.title, None);
        assert_eq!(update.content.as_deref(), Some(""));

        let filter: NoteFilter = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(filter.q, "");

        let item: NotePositionItem =
            serde_json::from_value(serde_json::json!({"id": 1, "groupId": 5, "position": 2}))
                .unwrap();
        assert_eq!(item.group_id, Some(5));
        assert!(item.validate().is_ok());
    }

    #[test]
    fn response_uses_go_json_names() {
        let ts = Utc.with_ymd_and_hms(2024, 1, 2, 3, 4, 5).unwrap();
        let json = serde_json::to_value(NoteResponse {
            created_at: ts,
            edited_at: ts,
            title: "T".into(),
            content: "C".into(),
            group_id: Some(4),
            position: 2,
            id: 7,
            user_id: 9,
        })
        .unwrap();

        assert_eq!(json["createdAt"], "2024-01-02T03:04:05Z");
        assert_eq!(json["editedAt"], "2024-01-02T03:04:05Z");
        assert_eq!(json["groupId"], 4);
        assert_eq!(json["userId"], 9);
        assert_eq!(json["position"], 2);
        assert!(json.get("created_at").is_none());
    }
}
