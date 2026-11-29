//! Note business rules.
//!
//! Mirrors `backend/internal/domain/note/service/note_service.go`: ownership is
//! enforced by the repository, group IDs are validated before reordering, and
//! image uploads repeat the avatar/none-store validation (10 MB, jpg/jpeg/png/
//! webp) without touching the database.

use std::sync::Arc;

use sqlx::PgPool;
use tracing::error;

use crate::infrastructure::AppMetrics;
use crate::infrastructure::s3::{ImageStore, MAX_IMAGE_SIZE, extension_lower};

use super::dto::{CreateNoteRequest, NotePositionItem, NoteResponse, UpdateNoteRequest};
use super::repository::NoteRepository;

#[derive(Debug, thiserror::Error)]
pub enum NoteError {
    #[error("note not found")]
    NotFound,
    #[error("note group not found")]
    GroupNotFound,
    /// Image validation/upload failures are surfaced verbatim as a 400 body,
    /// matching Go's `err.Error()` handling in the controller.
    #[error("{0}")]
    Image(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

#[derive(Clone)]
pub struct NoteService {
    repo: NoteRepository,
    metrics: Arc<AppMetrics>,
}

impl NoteService {
    pub fn new(pool: PgPool, metrics: Arc<AppMetrics>) -> Self {
        Self {
            repo: NoteRepository::new(pool),
            metrics,
        }
    }

    pub fn repository(&self) -> &NoteRepository {
        &self.repo
    }

    pub async fn create(
        &self,
        user_id: i64,
        req: &CreateNoteRequest,
    ) -> Result<NoteResponse, NoteError> {
        let note = self
            .repo
            .create(user_id, &req.title, &req.content)
            .await
            .map_err(NoteError::Database)?;
        self.metrics.record_note_created(req.content.len());
        Ok(note.into_response())
    }

    pub async fn get(&self, id: i64, user_id: i64) -> Result<NoteResponse, NoteError> {
        let note = self
            .repo
            .find_by_id(id, user_id)
            .await
            .map_err(NoteError::Database)?
            .ok_or(NoteError::NotFound)?;
        Ok(note.into_response())
    }

    pub async fn list(
        &self,
        user_id: i64,
        query: Option<&str>,
    ) -> Result<Vec<NoteResponse>, NoteError> {
        let notes = self
            .repo
            .find_by_user_id(user_id, query)
            .await
            .map_err(NoteError::Database)?;
        Ok(notes.into_iter().map(|note| note.into_response()).collect())
    }

    pub async fn update(
        &self,
        id: i64,
        user_id: i64,
        req: &UpdateNoteRequest,
    ) -> Result<NoteResponse, NoteError> {
        let mut note = self
            .repo
            .find_by_id(id, user_id)
            .await
            .map_err(NoteError::Database)?
            .ok_or(NoteError::NotFound)?;

        if let Some(title) = &req.title {
            note.title = title.clone();
        }
        if let Some(content) = &req.content {
            note.content = Some(content.clone());
        }

        // GORM `Save` writes every column and refreshes `updated_at`, even for
        // an empty patch.
        let content = note.content.unwrap_or_default();
        let updated = self
            .repo
            .update(note.id, user_id, &note.title, &content)
            .await
            .map_err(NoteError::Database)?
            .ok_or(NoteError::NotFound)?;
        self.metrics.record_note_updated(content.len());
        Ok(updated.into_response())
    }

    /// Soft delete. A row that is missing or owned by someone else yields
    /// `NotFound` (the Go service checks ownership with `FindByID` first).
    pub async fn delete(&self, id: i64, user_id: i64) -> Result<(), NoteError> {
        let affected = self
            .repo
            .delete(id, user_id)
            .await
            .map_err(NoteError::Database)?;
        if affected == 0 {
            return Err(NoteError::NotFound);
        }
        self.metrics.record_note_deleted();
        Ok(())
    }

    /// Reorder notes after validating every referenced group belongs to the
    /// requesting user. Duplicate group IDs are validated once.
    pub async fn reorder(&self, user_id: i64, items: &[NotePositionItem]) -> Result<(), NoteError> {
        let group_ids: Vec<i64> = items.iter().filter_map(|item| item.group_id).collect();
        let all_owned = self
            .repo
            .validate_group_ids(user_id, &group_ids)
            .await
            .map_err(NoteError::Database)?;
        if !all_owned {
            return Err(NoteError::GroupNotFound);
        }
        self.repo
            .reorder(user_id, items)
            .await
            .map_err(NoteError::Database)
    }

    /// Validate a pasted screenshot and store it under
    /// `notes/{userId}/{uuid}{ext}`. The URL is referenced from the note
    /// content, so no database write happens here.
    pub async fn upload_image(
        &self,
        images: &ImageStore,
        user_id: i64,
        filename: &str,
        data: &[u8],
    ) -> Result<String, NoteError> {
        validate_note_image(filename, data.len())?;
        images
            .upload_note_image(user_id, data, filename)
            .await
            .map_err(|err| {
                error!(error = %err, user_id, "note image upload failed");
                NoteError::Image(format!("failed to upload image: {err}"))
            })
            .inspect(|_| self.metrics.record_note_image_upload())
    }
}

/// Exact Go validation messages for `POST /notes/images`.
pub fn validate_note_image(filename: &str, size: usize) -> Result<(), NoteError> {
    if size > MAX_IMAGE_SIZE {
        return Err(NoteError::Image("file size exceeds 10MB limit".to_string()));
    }
    let allowed = matches!(
        extension_lower(filename).as_deref(),
        Some(".jpg" | ".jpeg" | ".png" | ".webp")
    );
    if !allowed {
        return Err(NoteError::Image(
            "invalid file type, only JPG, PNG, and WebP are allowed".to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_messages_match_go() {
        assert!(validate_note_image("shot.PNG", 10).is_ok());
        assert!(validate_note_image("shot.jpeg", 10).is_ok());
        assert!(validate_note_image("shot.webp", 10).is_ok());

        let too_big = validate_note_image("shot.png", MAX_IMAGE_SIZE + 1).unwrap_err();
        assert_eq!(too_big.to_string(), "file size exceeds 10MB limit");

        let wrong_type = validate_note_image("animation.gif", 10).unwrap_err();
        assert_eq!(
            wrong_type.to_string(),
            "invalid file type, only JPG, PNG, and WebP are allowed"
        );

        let no_ext = validate_note_image("screenshot", 10).unwrap_err();
        assert_eq!(
            no_ext.to_string(),
            "invalid file type, only JPG, PNG, and WebP are allowed"
        );
    }

    #[test]
    fn size_limit_is_inclusive() {
        assert!(validate_note_image("shot.png", MAX_IMAGE_SIZE).is_ok());
        assert!(validate_note_image("shot.png", MAX_IMAGE_SIZE + 1).is_err());
    }
}
