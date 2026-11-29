//! Note-group business rules.
//!
//! Mirrors `backend/internal/domain/note-group/service/note_group_service.go`:
//! delete verifies ownership first so a missing/foreign group reports
//! not-found, and reorder delegates straight to the repository.

use sqlx::PgPool;

use super::dto::{
    CreateNoteGroupRequest, NoteGroupPositionItem, NoteGroupResponse, UpdateNoteGroupRequest,
};
use super::repository::NoteGroupRepository;

#[derive(Debug, thiserror::Error)]
pub enum NoteGroupError {
    #[error("note group not found")]
    NotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

#[derive(Clone)]
pub struct NoteGroupService {
    repo: NoteGroupRepository,
}

impl NoteGroupService {
    pub fn new(pool: PgPool) -> Self {
        Self {
            repo: NoteGroupRepository::new(pool),
        }
    }

    pub fn repository(&self) -> &NoteGroupRepository {
        &self.repo
    }

    pub async fn create(
        &self,
        user_id: i64,
        req: &CreateNoteGroupRequest,
    ) -> Result<NoteGroupResponse, NoteGroupError> {
        let group = self.repo.create(user_id, &req.name).await?;
        Ok(group.into_response())
    }

    pub async fn get(&self, id: i64, user_id: i64) -> Result<NoteGroupResponse, NoteGroupError> {
        let group = self
            .repo
            .find_by_id(id, user_id)
            .await?
            .ok_or(NoteGroupError::NotFound)?;
        Ok(group.into_response())
    }

    pub async fn list(&self, user_id: i64) -> Result<Vec<NoteGroupResponse>, NoteGroupError> {
        let groups = self.repo.find_by_user_id(user_id).await?;
        Ok(groups
            .into_iter()
            .map(|group| group.into_response())
            .collect())
    }

    pub async fn update(
        &self,
        id: i64,
        user_id: i64,
        req: &UpdateNoteGroupRequest,
    ) -> Result<NoteGroupResponse, NoteGroupError> {
        let group = self
            .repo
            .find_by_id(id, user_id)
            .await?
            .ok_or(NoteGroupError::NotFound)?;
        let name = req.name.clone().unwrap_or(group.name);
        let updated = self
            .repo
            .update(id, user_id, &name)
            .await?
            .ok_or(NoteGroupError::NotFound)?;
        Ok(updated.into_response())
    }

    pub async fn delete(&self, id: i64, user_id: i64) -> Result<(), NoteGroupError> {
        if self.repo.find_by_id(id, user_id).await?.is_none() {
            return Err(NoteGroupError::NotFound);
        }
        let affected = self.repo.delete(id, user_id).await?;
        if affected == 0 {
            return Err(NoteGroupError::NotFound);
        }
        Ok(())
    }

    pub async fn reorder(
        &self,
        user_id: i64,
        items: &[NoteGroupPositionItem],
    ) -> Result<(), NoteGroupError> {
        self.repo.reorder(user_id, items).await?;
        Ok(())
    }
}
