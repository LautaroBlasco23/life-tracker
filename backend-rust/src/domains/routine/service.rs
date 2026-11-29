//! Routine business logic, ported from
//! `backend/internal/domain/routine/service`.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;

use crate::domains::activity::model::{
    Activity, CompletionMetadata, DAY_TIME_NOT_SPECIFIED, PRIVACY_PRIVATE, PRIVACY_PUBLIC,
};
use crate::domains::activity::repo::{ActivityRecordRepository, ActivityRepository};
use crate::domains::activity::service::{
    should_show_today, validate_day_frequency as validate_activity_day_frequency,
};
use crate::domains::activity::time_util::now_in;
use crate::domains::activity::{DomainError, DomainResult, RepoError};

use super::dto::{
    ActivityIdPosition, CreateRoutineRequest, RoutineActivityItem, RoutineResponse,
    UpdateRoutineRequest,
};
use super::model::{Routine, RoutineActivity};
use super::repo::{RoutineRepository, RoutineUpdates};

#[derive(Clone)]
pub struct RoutineService {
    pub repo: RoutineRepository,
    activity_repo: ActivityRepository,
    record_repo: Option<ActivityRecordRepository>,
}

impl RoutineService {
    pub fn new(db: sqlx::PgPool, mongo: Option<&mongodb::Database>) -> Self {
        Self {
            repo: RoutineRepository::new(db.clone()),
            activity_repo: ActivityRepository::new(db),
            record_repo: mongo.map(ActivityRecordRepository::new),
        }
    }

    pub async fn create_routine(
        &self,
        user_id: i64,
        req: &CreateRoutineRequest,
        tz: Tz,
    ) -> DomainResult<RoutineResponse> {
        self.validate_activities_ownership(user_id, &req.activity_ids)
            .await?;
        validate_day_frequency(&req.day_frequency)?;

        let now = Utc::now();
        let mut routine = Routine {
            id: 0,
            user_id,
            title: req.title.clone(),
            description: req.description.clone(),
            privacy_status: req.privacy_status.clone(),
            day_time: normalize_day_time(&req.day_time),
            day_frequency: req.day_frequency.clone(),
            created_at: now,
            updated_at: now,
        };
        self.repo
            .create(&mut routine)
            .await
            .map_err(|_| DomainError::new("failed to create routine"))?;

        let items: Vec<RoutineActivity> = req
            .activity_ids
            .iter()
            .map(|item| RoutineActivity {
                routine_id: routine.id,
                activity_id: item.activity_id,
                position: item.position,
            })
            .collect();
        self.repo
            .set_activities(routine.id, &items)
            .await
            .map_err(|_| DomainError::new("failed to set routine activities"))?;

        let activities = self.fetch_activities_for_response(routine.id).await;
        let mut response = routine.to_response(activities);
        self.decorate_with_completions(user_id, tz, std::slice::from_mut(&mut response))
            .await;
        Ok(response)
    }

    pub async fn get_my_routines(
        &self,
        user_id: i64,
        tz: Tz,
    ) -> DomainResult<Vec<RoutineResponse>> {
        let routines = self
            .repo
            .find_by_user_id(user_id)
            .await
            .map_err(|_| DomainError::new("failed to fetch routines"))?;

        let mut responses = Vec::with_capacity(routines.len());
        for routine in &routines {
            let activities = self.fetch_activities_for_response(routine.id).await;
            responses.push(routine.to_response(activities));
        }
        self.decorate_with_completions(user_id, tz, &mut responses)
            .await;
        Ok(responses)
    }

    pub async fn get_routine(
        &self,
        user_id: i64,
        routine_id: i64,
        tz: Tz,
    ) -> DomainResult<RoutineResponse> {
        let routine = self
            .repo
            .find_by_id_public(routine_id)
            .await
            .map_err(|err| match err {
                RepoError::NotFound => DomainError::new("routine not found"),
                _ => DomainError::new("failed to fetch routine"),
            })?;

        if routine.user_id != user_id && routine.privacy_status != PRIVACY_PUBLIC {
            return Err(DomainError::new("routine not found"));
        }

        let activities = self.fetch_activities_for_response(routine.id).await;
        let mut response = routine.to_response(activities);
        self.decorate_with_completions(routine.user_id, tz, std::slice::from_mut(&mut response))
            .await;
        Ok(response)
    }

    pub async fn update_routine(
        &self,
        user_id: i64,
        routine_id: i64,
        req: &UpdateRoutineRequest,
        tz: Tz,
    ) -> DomainResult<RoutineResponse> {
        self.repo
            .find_by_id(routine_id, user_id)
            .await
            .map_err(|err| match err {
                RepoError::NotFound => DomainError::new("routine not found"),
                _ => DomainError::new("failed to fetch routine"),
            })?;

        let updates = routine_updates(req)?;
        if !updates.is_empty() {
            self.repo
                .update(routine_id, &updates)
                .await
                .map_err(|_| DomainError::new("failed to update routine"))?;
        }

        if let Some(activity_ids) = &req.activity_ids {
            self.validate_activities_ownership(user_id, activity_ids)
                .await?;
            let items: Vec<RoutineActivity> = activity_ids
                .iter()
                .map(|item| RoutineActivity {
                    routine_id,
                    activity_id: item.activity_id,
                    position: item.position,
                })
                .collect();
            self.repo
                .set_activities(routine_id, &items)
                .await
                .map_err(|_| DomainError::new("failed to update activities"))?;
        }

        let routine = self
            .repo
            .find_by_id(routine_id, user_id)
            .await
            .map_err(|_| DomainError::new("failed to fetch updated routine"))?;
        let activities = self.fetch_activities_for_response(routine_id).await;
        let mut response = routine.to_response(activities);
        self.decorate_with_completions(user_id, tz, std::slice::from_mut(&mut response))
            .await;
        Ok(response)
    }

    pub async fn delete_routine(&self, user_id: i64, routine_id: i64) -> DomainResult<()> {
        self.repo
            .delete(routine_id, user_id)
            .await
            .map_err(|err| match err {
                RepoError::NotFound => DomainError::new("routine not found"),
                _ => DomainError::new("failed to delete routine"),
            })
    }

    pub async fn get_public_by_user(
        &self,
        user_id: i64,
        tz: Tz,
    ) -> DomainResult<Vec<RoutineResponse>> {
        let routines = self
            .repo
            .find_public_by_user_id(user_id)
            .await
            .map_err(|_| DomainError::new("failed to fetch routines"))?;
        let mut responses = Vec::with_capacity(routines.len());
        for routine in &routines {
            let activities = self.fetch_activities_for_response(routine.id).await;
            responses.push(routine.to_response(activities));
        }
        self.decorate_with_completions(user_id, tz, &mut responses)
            .await;
        Ok(responses)
    }

    async fn validate_activities_ownership(
        &self,
        user_id: i64,
        items: &[ActivityIdPosition],
    ) -> DomainResult<()> {
        if items.is_empty() {
            return Ok(());
        }
        let ids: Vec<i64> = items.iter().map(|item| item.activity_id).collect();
        let activities = self.activity_repo.find_by_ids(&ids).await.map_err(|_| {
            DomainError::new("one or more activities not found or not owned by user")
        })?;
        if activities.len() != ids.len()
            || activities
                .iter()
                .any(|activity| activity.user_id != user_id)
        {
            return Err(DomainError::new(
                "one or more activities not found or not owned by user",
            ));
        }
        Ok(())
    }

    async fn fetch_activities_for_response(&self, routine_id: i64) -> Vec<RoutineActivityItem> {
        let items = match self.repo.get_activities(routine_id).await {
            Ok(items) if !items.is_empty() => items,
            _ => return Vec::new(),
        };

        let ids: Vec<i64> = items.iter().map(|item| item.activity_id).collect();
        let activities = self
            .activity_repo
            .find_by_ids(&ids)
            .await
            .unwrap_or_else(|err| {
                eprintln!("Warning: failed to fetch routine activities: {err}");
                Vec::new()
            });
        let activity_map: std::collections::HashMap<i64, Activity> = activities
            .into_iter()
            .map(|activity| (activity.id, activity))
            .collect();

        items
            .iter()
            .map(|item| {
                let activity = activity_map.get(&item.activity_id);
                RoutineActivityItem {
                    activity_id: item.activity_id,
                    activity_title: activity.map(|a| a.title.clone()).unwrap_or_default(),
                    description: activity.map(|a| a.description.clone()).unwrap_or_default(),
                    frequency: activity.map(|a| a.frequency.clone()).unwrap_or_default(),
                    day_frequency: activity
                        .map(|a| a.day_frequency.clone())
                        .unwrap_or_default(),
                    day_time: activity.map(|a| a.day_time.clone()).unwrap_or_default(),
                    privacy_status: activity
                        .map(|a| a.privacy_status.clone())
                        .unwrap_or_default(),
                    completion_amount: activity.map(|a| a.completion_amount).unwrap_or(0),
                    position: item.position,
                    today_completions: 0,
                    scheduled_today: false,
                }
            })
            .collect()
    }

    async fn decorate_with_completions(
        &self,
        user_id: i64,
        tz: Tz,
        responses: &mut [RoutineResponse],
    ) {
        let mut metadata = CompletionMetadata::empty();

        if let Some(record_repo) = &self.record_repo {
            let mut ids = Vec::new();
            let mut seen = HashSet::new();
            for response in responses.iter() {
                for item in &response.activities {
                    if seen.insert(item.activity_id) {
                        ids.push(item.activity_id);
                    }
                }
            }
            if !ids.is_empty() {
                match record_repo.get_completion_metadata(user_id, &ids, tz).await {
                    Ok(result) => metadata = result,
                    Err(err) => {
                        eprintln!("Warning: failed to fetch routine completion metadata: {err}")
                    }
                }
            }
        }

        decorate_with_metadata(now_in(tz), &metadata, responses);
    }
}

/// Pure decoration step, exposed for unit tests.
pub fn decorate_with_metadata(
    now: DateTime<Tz>,
    metadata: &CompletionMetadata,
    responses: &mut [RoutineResponse],
) {
    for response in responses.iter_mut() {
        let mut total = 0;
        let mut completed = 0;

        for item in &mut response.activities {
            let activity = Activity {
                id: item.activity_id,
                user_id: response.user_id,
                title: String::new(),
                description: String::new(),
                frequency: item.frequency.clone(),
                day_frequency: item.day_frequency.clone(),
                day_time: String::new(),
                privacy_status: String::new(),
                completion_amount: item.completion_amount,
                is_active: true,
                created_at: now.with_timezone(&Utc),
                updated_at: now.with_timezone(&Utc),
            };
            item.scheduled_today = should_show_today(&activity, metadata, now);
            item.today_completions = metadata
                .today_completions
                .get(&item.activity_id)
                .copied()
                .unwrap_or(0);
            if item.scheduled_today && item.today_completions >= item.completion_amount {
                completed += 1;
            }
            if item.scheduled_today {
                total += 1;
            }
        }

        response.is_completed_today = total > 0 && completed == total;
    }
}

fn routine_updates(req: &UpdateRoutineRequest) -> DomainResult<RoutineUpdates> {
    let mut updates = RoutineUpdates::default();
    if let Some(value) = &req.title {
        updates.title = Some(value.clone());
    }
    if let Some(value) = &req.description {
        updates.description = Some(value.clone());
    }
    if let Some(value) = &req.privacy_status {
        updates.privacy_status = Some(value.clone());
    }
    if let Some(value) = &req.day_time {
        updates.day_time = Some(normalize_day_time(value));
    }
    if let Some(value) = &req.day_frequency {
        validate_day_frequency(value)?;
        updates.day_frequency = Some(value.clone());
    }
    Ok(updates)
}

pub fn validate_day_frequency(value: &str) -> DomainResult<()> {
    if value.is_empty() {
        return Ok(());
    }
    validate_activity_day_frequency(value)
}

fn normalize_day_time(day_time: &str) -> String {
    if day_time.is_empty() {
        DAY_TIME_NOT_SPECIFIED.to_string()
    } else {
        day_time.to_string()
    }
}

/// `PRIVACY_PRIVATE` is used by the subscription port's routine clones.
pub const ROUTINE_CLONE_PRIVACY: &str = PRIVACY_PRIVATE;

#[cfg(test)]
mod tests {
    use super::*;

    fn item(activity_id: i64, frequency: &str, amount: i32) -> RoutineActivityItem {
        RoutineActivityItem {
            activity_title: "A".into(),
            description: String::new(),
            frequency: frequency.into(),
            day_frequency: String::new(),
            day_time: "morning".into(),
            privacy_status: "private".into(),
            completion_amount: amount,
            activity_id,
            position: 0,
            today_completions: 0,
            scheduled_today: false,
        }
    }

    #[test]
    fn completion_requires_every_scheduled_activity() {
        let now = Tz::UTC.with_ymd_and_hms(2026, 8, 13, 12, 0, 0).unwrap();
        let mut metadata = CompletionMetadata::empty();
        metadata.today_completions.insert(1, 2);
        metadata.today_completions.insert(2, 0);

        let mut response = RoutineResponse {
            created_at: Utc::now(),
            updated_at: Utc::now(),
            title: "R".into(),
            description: String::new(),
            privacy_status: "private".into(),
            day_time: "notSpecified".into(),
            day_frequency: String::new(),
            activities: vec![item(1, "daily", 2), item(2, "daily", 1)],
            is_completed_today: false,
            id: 1,
            user_id: 1,
        };

        // One of two daily activities is incomplete.
        decorate_with_metadata(now, &metadata, std::slice::from_mut(&mut response));
        assert!(!response.is_completed_today);
        assert!(response.activities[0].scheduled_today);
        assert_eq!(response.activities[0].today_completions, 2);

        // Completing both marks the routine complete.
        metadata.today_completions.insert(2, 1);
        decorate_with_metadata(now, &metadata, std::slice::from_mut(&mut response));
        assert!(response.is_completed_today);
    }

    #[test]
    fn empty_schedule_is_not_completed() {
        let now = Tz::UTC.with_ymd_and_hms(2026, 8, 13, 12, 0, 0).unwrap();
        let mut response = RoutineResponse {
            created_at: Utc::now(),
            updated_at: Utc::now(),
            title: "R".into(),
            description: String::new(),
            privacy_status: "private".into(),
            day_time: "notSpecified".into(),
            day_frequency: String::new(),
            activities: vec![],
            is_completed_today: false,
            id: 1,
            user_id: 1,
        };
        decorate_with_metadata(
            now,
            &CompletionMetadata::empty(),
            std::slice::from_mut(&mut response),
        );
        assert!(!response.is_completed_today);
    }

    use chrono::TimeZone;
}
