//! Business rules for reminders, ported from
//! `backend/internal/domain/reminder/service`.
//!
//! A reminder is a one-time task with a completable window: locked before
//! `active_from`, completable until `due_at`, missed afterwards. This is pure
//! CRUD — there is no scheduler in either implementation.

use chrono::{DateTime, Utc};
use tracing::info;

use super::dto::{
    CreateReminderRequest, PRIVACY_PRIVATE, PRIVACY_PUBLIC, ReminderResponse, UpdateReminderRequest,
};
use super::model::{NewReminder, ReminderRow, ReminderUpdates};
use super::repository::{ReminderRepository, RepositoryError};

#[derive(Clone)]
pub struct ReminderService {
    repo: ReminderRepository,
}

impl ReminderService {
    pub fn new(repo: ReminderRepository) -> Self {
        Self { repo }
    }

    pub async fn create_reminder(
        &self,
        user_id: i64,
        req: &CreateReminderRequest,
        now: DateTime<Utc>,
    ) -> Result<ReminderResponse, String> {
        let active_from = req.active_from.unwrap_or(now);
        if active_from >= req.due_at {
            return Err("active window must open before the deadline".to_string());
        }

        let privacy_status = match req.privacy_status.as_deref() {
            Some(value) if !value.is_empty() => value.to_string(),
            _ => PRIVACY_PRIVATE.to_string(),
        };

        let reminder = NewReminder {
            user_id,
            title: req.title.clone(),
            description: req.description.clone(),
            due_at: req.due_at,
            active_from: Some(active_from),
            privacy_status,
        };

        let row = self
            .repo
            .create(&reminder)
            .await
            .map_err(|_| "failed to create reminder".to_string())?;

        info!(
            event = "REMINDER_CREATED",
            user_id,
            reminder_id = row.id,
            title = %row.title,
            "reminder created"
        );

        Ok(row.to_response())
    }

    pub async fn get_user_reminders(&self, user_id: i64) -> Result<Vec<ReminderResponse>, String> {
        self.repo
            .find_by_user_id(user_id)
            .await
            .map(|rows| rows.iter().map(ReminderRow::to_response).collect())
            .map_err(|_| "failed to fetch reminders".to_string())
    }

    pub async fn get_reminder(
        &self,
        user_id: i64,
        reminder_id: i64,
    ) -> Result<ReminderResponse, String> {
        match self.repo.find_by_id(reminder_id, user_id).await {
            Ok(row) => Ok(row.to_response()),
            Err(RepositoryError::NotFound) => Err("reminder not found".to_string()),
            Err(_) => Err("failed to fetch reminder".to_string()),
        }
    }

    pub async fn update_reminder(
        &self,
        user_id: i64,
        reminder_id: i64,
        req: &UpdateReminderRequest,
        now: DateTime<Utc>,
    ) -> Result<ReminderResponse, String> {
        let reminder = match self.repo.find_by_id(reminder_id, user_id).await {
            Ok(reminder) => reminder,
            Err(_) => return Err("reminder not found".to_string()),
        };

        let updates = ReminderUpdates {
            title: req.title.clone(),
            description: req.description.clone(),
            due_at: req.due_at,
            active_from: req.active_from,
            privacy_status: req.privacy_status.clone(),
            completed_at: None,
        };

        if !updates.is_empty() {
            let due_at = updates
                .due_at
                .or(reminder.due_at)
                .unwrap_or_else(super::support::go_zero_time);
            let active_from = updates.active_from.or(reminder.active_from).unwrap_or(now);
            if active_from >= due_at {
                return Err("active window must open before the deadline".to_string());
            }

            self.repo
                .update(reminder_id, &updates)
                .await
                .map_err(|_| "failed to update reminder".to_string())?;
        }

        let updated = self
            .repo
            .find_by_id(reminder_id, user_id)
            .await
            .map_err(|_| "failed to fetch updated reminder".to_string())?;

        info!(
            event = "REMINDER_UPDATED",
            user_id, reminder_id, "reminder updated"
        );

        Ok(updated.to_response())
    }

    pub async fn complete_reminder(
        &self,
        user_id: i64,
        reminder_id: i64,
        now: DateTime<Utc>,
    ) -> Result<ReminderResponse, String> {
        let reminder = match self.repo.find_by_id(reminder_id, user_id).await {
            Ok(reminder) => reminder,
            Err(_) => return Err("reminder not found".to_string()),
        };

        if reminder.completed_at.is_some() {
            return Err("reminder already completed".to_string());
        }
        if let Some(active_from) = reminder.active_from
            && now < active_from
        {
            return Err("reminder is not active yet".to_string());
        }

        let updates = ReminderUpdates {
            completed_at: Some(Some(now)),
            ..ReminderUpdates::default()
        };
        self.repo
            .update(reminder_id, &updates)
            .await
            .map_err(|_| "failed to complete reminder".to_string())?;

        info!(
            event = "REMINDER_COMPLETED",
            user_id, reminder_id, "reminder completed"
        );

        self.get_reminder(user_id, reminder_id).await
    }

    pub async fn revert_completion(&self, user_id: i64, reminder_id: i64) -> Result<(), String> {
        let reminder = match self.repo.find_by_id(reminder_id, user_id).await {
            Ok(reminder) => reminder,
            Err(_) => return Err("reminder not found".to_string()),
        };

        if reminder.completed_at.is_none() {
            return Err("no completion to revert".to_string());
        }

        let updates = ReminderUpdates {
            completed_at: Some(None),
            ..ReminderUpdates::default()
        };
        self.repo
            .update(reminder_id, &updates)
            .await
            .map_err(|_| "failed to revert reminder completion".to_string())?;

        info!(
            event = "REMINDER_COMPLETION_REVERTED",
            user_id, reminder_id, "reminder completion reverted"
        );

        Ok(())
    }

    pub async fn delete_reminder(&self, user_id: i64, reminder_id: i64) -> Result<(), String> {
        let reminder = match self.repo.find_by_id(reminder_id, user_id).await {
            Ok(reminder) => reminder,
            Err(RepositoryError::NotFound) => {
                return Err("reminder not found".to_string());
            }
            Err(_) => return Err("failed to fetch reminder".to_string()),
        };

        match self.repo.delete(reminder_id, user_id).await {
            Ok(()) => {}
            Err(RepositoryError::NotFound) => {
                return Err("reminder not found".to_string());
            }
            Err(_) => return Err("failed to delete reminder".to_string()),
        }

        info!(
            event = "REMINDER_DELETED",
            user_id,
            reminder_id,
            title = %reminder.title,
            "reminder deleted"
        );

        Ok(())
    }
}

/// Accepted privacy statuses, used by handler validation.
pub fn is_valid_privacy_status(value: &str) -> bool {
    value == PRIVACY_PUBLIC || value == PRIVACY_PRIVATE
}
