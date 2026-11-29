//! Sticky-note business rules.
//!
//! Mirrors `backend/internal/domain/sticky-note/service/sticky_note_service.go`:
//! title/description are optional, partial updates only touch present fields,
//! and missing/foreign notes report not-found.

use std::sync::Arc;

use sqlx::PgPool;

use crate::infrastructure::AppMetrics;

use super::dto::{CreateStickyNoteRequest, StickyNoteResponse, UpdateStickyNoteRequest};
use super::repository::StickyNoteRepository;

#[derive(Debug, thiserror::Error)]
pub enum StickyNoteError {
    #[error("sticky note not found")]
    NotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

#[derive(Clone)]
pub struct StickyNoteService {
    repo: StickyNoteRepository,
    metrics: Arc<AppMetrics>,
}

impl StickyNoteService {
    pub fn new(pool: PgPool, metrics: Arc<AppMetrics>) -> Self {
        Self {
            repo: StickyNoteRepository::new(pool),
            metrics,
        }
    }

    pub fn repository(&self) -> &StickyNoteRepository {
        &self.repo
    }

    pub async fn create(
        &self,
        user_id: i64,
        req: &CreateStickyNoteRequest,
    ) -> Result<StickyNoteResponse, StickyNoteError> {
        let title = req.title.clone().unwrap_or_default();
        let description = req.description.clone().unwrap_or_default();
        let note = self.repo.create(user_id, &title, &description).await?;
        self.metrics.record_sticky_note_created();
        Ok(note.into_response())
    }

    pub async fn get(&self, id: i64, user_id: i64) -> Result<StickyNoteResponse, StickyNoteError> {
        let note = self
            .repo
            .find_by_id(id, user_id)
            .await?
            .ok_or(StickyNoteError::NotFound)?;
        Ok(note.into_response())
    }

    pub async fn list(&self, user_id: i64) -> Result<Vec<StickyNoteResponse>, StickyNoteError> {
        let notes = self.repo.find_by_user_id(user_id).await?;
        Ok(notes.into_iter().map(|note| note.into_response()).collect())
    }

    pub async fn update(
        &self,
        id: i64,
        user_id: i64,
        req: &UpdateStickyNoteRequest,
    ) -> Result<StickyNoteResponse, StickyNoteError> {
        let mut note = self
            .repo
            .find_by_id(id, user_id)
            .await?
            .ok_or(StickyNoteError::NotFound)?;

        if let Some(title) = &req.title {
            note.title = title.clone();
        }
        if let Some(description) = &req.description {
            note.description = description.clone();
        }

        let updated = self
            .repo
            .update(note.id, user_id, &note.title, &note.description)
            .await?
            .ok_or(StickyNoteError::NotFound)?;
        self.metrics.record_sticky_note_updated();
        Ok(updated.into_response())
    }

    pub async fn delete(&self, id: i64, user_id: i64) -> Result<(), StickyNoteError> {
        let affected = self.repo.delete(id, user_id).await?;
        if affected == 0 {
            return Err(StickyNoteError::NotFound);
        }
        self.metrics.record_sticky_note_deleted();
        Ok(())
    }
}
