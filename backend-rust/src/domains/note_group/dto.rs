//! Note-group request/response DTOs.
//!
//! Mirrors `backend/internal/domain/note-group/dto/note_group_dto.go`:
//! `name` is required (1–255) on create, patches are optional on update with
//! the same bounds, and reorder items carry a non-zero `id` plus `position`.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Maximum group name length (`varchar(255)`).
pub const MAX_NAME_LEN: usize = 255;

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct CreateNoteGroupRequest {
    #[serde(default)]
    pub name: String,
}

impl CreateNoteGroupRequest {
    /// `binding:"required,min=1,max=255"`.
    pub fn validate(&self) -> Result<(), String> {
        let len = self.name.chars().count();
        if len == 0 {
            return Err("Name is required".to_string());
        }
        if len > MAX_NAME_LEN {
            return Err(format!("Name must be at most {MAX_NAME_LEN} characters"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct UpdateNoteGroupRequest {
    /// `omitempty,min=1,max=255`.
    pub name: Option<String>,
}

impl UpdateNoteGroupRequest {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(name) = &self.name {
            let len = name.chars().count();
            if len == 0 {
                return Err("Name cannot be empty".to_string());
            }
            if len > MAX_NAME_LEN {
                return Err(format!("Name must be at most {MAX_NAME_LEN} characters"));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct NoteGroupPositionItem {
    /// `binding:"required"`: zero is rejected.
    pub id: i64,
    #[serde(default)]
    pub position: i32,
}

impl NoteGroupPositionItem {
    pub fn validate(&self) -> Result<(), String> {
        if self.id <= 0 {
            return Err("Item id is required".to_string());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct ReorderNoteGroupsRequest {
    /// `binding:"required,min=1,dive"`.
    pub items: Vec<NoteGroupPositionItem>,
}

impl ReorderNoteGroupsRequest {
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

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteGroupResponse {
    pub created_at: DateTime<Utc>,
    pub edited_at: DateTime<Utc>,
    pub name: String,
    pub position: i32,
    pub id: i64,
    pub user_id: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NoteGroupResponseEnvelope {
    pub message: String,
    pub data: NoteGroupResponse,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NoteGroupListResponse {
    pub message: String,
    pub data: Vec<NoteGroupResponse>,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NoteGroupMessageResponse {
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn create_requires_name_with_bounds() {
        assert!(CreateNoteGroupRequest::default().validate().is_err());
        assert!(
            CreateNoteGroupRequest { name: "x".into() }
                .validate()
                .is_ok()
        );
        assert!(
            CreateNoteGroupRequest {
                name: "x".repeat(MAX_NAME_LEN),
            }
            .validate()
            .is_ok()
        );
        assert!(
            CreateNoteGroupRequest {
                name: "x".repeat(MAX_NAME_LEN + 1),
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn update_rejects_present_empty_name() {
        assert!(
            UpdateNoteGroupRequest {
                name: Some(String::new()),
            }
            .validate()
            .is_err()
        );
        assert!(UpdateNoteGroupRequest::default().validate().is_ok());
    }

    #[test]
    fn reorder_requires_items_and_non_zero_ids() {
        assert!(
            ReorderNoteGroupsRequest { items: vec![] }
                .validate()
                .is_err()
        );
        assert!(
            ReorderNoteGroupsRequest {
                items: vec![NoteGroupPositionItem { id: 0, position: 1 }],
            }
            .validate()
            .is_err()
        );
        assert!(
            ReorderNoteGroupsRequest {
                items: vec![NoteGroupPositionItem { id: 3, position: 1 }],
            }
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn response_uses_go_json_names() {
        let ts = Utc.with_ymd_and_hms(2024, 5, 6, 7, 8, 9).unwrap();
        let json = serde_json::to_value(NoteGroupResponse {
            created_at: ts,
            edited_at: ts,
            name: "Work".into(),
            position: 2,
            id: 5,
            user_id: 8,
        })
        .unwrap();
        assert_eq!(json["createdAt"], "2024-05-06T07:08:09Z");
        assert_eq!(json["editedAt"], "2024-05-06T07:08:09Z");
        assert_eq!(json["userId"], 8);
        assert_eq!(json["position"], 2);
        assert!(json.get("user_id").is_none());
    }
}
