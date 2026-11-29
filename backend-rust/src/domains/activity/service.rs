//! Activity business logic, ported from
//! `backend/internal/domain/activity/service`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use chrono_tz::Tz;
use mongodb::bson::oid::ObjectId;

use crate::infrastructure::AppMetrics;

use super::dto::{
    ActivityFilter, ActivityRecordResponse, ActivityResponse, ActivityStatsResponse,
    CreateActivityRequest, RecordActivityRequest, StreakInfo, UpdateActivityRequest,
};
use super::error::{DomainError, DomainResult, RepoError};
use super::model::{
    Activity, ActivityRecord, CompletionMetadata, FREQUENCY_DAILY, FREQUENCY_MONTHLY,
    FREQUENCY_WEEKLY, VALID_WEEKDAYS,
};
use super::repo::{
    ActivityRecordRepository, ActivityRepository, ActivityUpdates, RoutineRefRepository,
};
use super::streak::{self, Input as StreakInput};
use super::time_util::{
    add_months, format_date, format_date_month, format_day, format_month, local_midnight_utc,
    normalize_completion_date, now_in, weekday_name,
};

#[derive(Clone)]
pub struct ActivityService {
    pub activity_repo: ActivityRepository,
    pub record_repo: ActivityRecordRepository,
    pub routine_repo: RoutineRefRepository,
    metrics: Arc<AppMetrics>,
}

impl ActivityService {
    pub fn new(db: sqlx::PgPool, mongo: &mongodb::Database, metrics: Arc<AppMetrics>) -> Self {
        Self {
            activity_repo: ActivityRepository::new(db.clone()),
            record_repo: ActivityRecordRepository::new(mongo),
            routine_repo: RoutineRefRepository::new(db),
            metrics,
        }
    }

    pub async fn create_activity(
        &self,
        user_id: i64,
        req: &CreateActivityRequest,
    ) -> DomainResult<ActivityResponse> {
        if req.frequency == FREQUENCY_WEEKLY && !req.day_frequency.is_empty() {
            validate_day_frequency(&req.day_frequency)?;
        }

        let now = Utc::now();
        let mut activity = Activity {
            id: 0,
            user_id,
            title: req.title.clone(),
            description: req.description.clone(),
            frequency: req.frequency.clone(),
            day_frequency: req.day_frequency.clone(),
            day_time: req.day_time.clone(),
            privacy_status: String::new(),
            completion_amount: req.completion_amount,
            is_active: true,
            created_at: now,
            updated_at: now,
        };

        self.activity_repo
            .create(&mut activity)
            .await
            .map_err(|_| DomainError::new("failed to create activity"))?;

        self.metrics
            .record_activity_created(&activity.frequency, &activity.day_time);

        Ok(activity.to_response())
    }

    /// Kept for parity with the Go service; the HTTP handler uses
    /// [`Self::get_user_activities_filtered`].
    pub async fn get_user_activities(
        &self,
        user_id: i64,
        include_inactive: bool,
        tz: Tz,
    ) -> DomainResult<Vec<ActivityResponse>> {
        let activities = self
            .activity_repo
            .find_by_user_id(user_id, include_inactive)
            .await
            .map_err(|_| DomainError::new("failed to fetch activities"))?;

        let today_completions = self
            .record_repo
            .get_completions_for_date(user_id, Utc::now(), tz)
            .await
            .unwrap_or_else(|err| {
                eprintln!("Warning: failed to fetch today's completions: {err}");
                HashMap::new()
            });

        let mut responses = Vec::with_capacity(activities.len());
        for activity in &activities {
            let streak = self
                .calculate_streak(user_id, activity.id, activity, tz)
                .await
                .unwrap_or(StreakInfo {
                    current: 0,
                    longest: 0,
                });
            let completions = today_completions.get(&activity.id).copied().unwrap_or(0);
            responses.push(activity.to_response_with_completions(completions, Some(streak)));
        }

        self.attach_routines(&mut responses).await;
        Ok(responses)
    }

    pub async fn get_today_activities(
        &self,
        user_id: i64,
        tz: Tz,
    ) -> DomainResult<Vec<ActivityResponse>> {
        let activities = self
            .activity_repo
            .find_active_by_user_id(user_id)
            .await
            .map_err(|_| DomainError::new("failed to fetch activities"))?;
        if activities.is_empty() {
            return Ok(Vec::new());
        }

        let ids: Vec<i64> = activities.iter().map(|activity| activity.id).collect();
        let metadata = self
            .record_repo
            .get_completion_metadata(user_id, &ids, tz)
            .await
            .unwrap_or_else(|err| {
                eprintln!("Warning: failed to fetch completion metadata: {err}");
                CompletionMetadata::empty()
            });

        let now = now_in(tz);
        let mut responses = Vec::new();
        for activity in &activities {
            if should_show_today(activity, &metadata, now) {
                let streak = self
                    .calculate_streak(user_id, activity.id, activity, tz)
                    .await
                    .unwrap_or(StreakInfo {
                        current: 0,
                        longest: 0,
                    });
                let completions = metadata
                    .today_completions
                    .get(&activity.id)
                    .copied()
                    .unwrap_or(0);
                responses.push(activity.to_response_with_completions(completions, Some(streak)));
            }
        }

        self.attach_routines(&mut responses).await;
        Ok(responses)
    }

    pub async fn get_activity(
        &self,
        user_id: i64,
        activity_id: i64,
    ) -> DomainResult<ActivityResponse> {
        let activity = self
            .activity_repo
            .find_by_id(activity_id, user_id)
            .await
            .map_err(|err| match err {
                RepoError::NotFound => DomainError::new("activity not found"),
                _ => DomainError::new("failed to fetch activity"),
            })?;
        Ok(activity.to_response())
    }

    pub async fn update_activity(
        &self,
        user_id: i64,
        activity_id: i64,
        req: &UpdateActivityRequest,
    ) -> DomainResult<ActivityResponse> {
        let activity = self
            .activity_repo
            .find_by_id(activity_id, user_id)
            .await
            .map_err(|_| DomainError::new("activity not found"))?;

        // Go's buildUpdateMap returns nil on an invalid weekly day list, which
        // makes UpdateActivity return the unchanged activity (no error).
        let Some(updates) = build_update_map(req) else {
            return Ok(activity.to_response());
        };
        if updates.is_empty() {
            return Ok(activity.to_response());
        }

        let old_frequency = activity.frequency.clone();
        let old_day_time = activity.day_time.clone();
        let old_is_active = activity.is_active;

        self.activity_repo
            .update(activity_id, &updates)
            .await
            .map_err(|_| DomainError::new("failed to update activity"))?;

        let updated = self
            .activity_repo
            .find_by_id(activity_id, user_id)
            .await
            .map_err(|_| DomainError::new("failed to fetch updated activity"))?;

        self.metrics.record_activity_updated();

        if let Some(frequency) = &req.frequency
            && *frequency != old_frequency
        {
            self.metrics
                .shift_activity_frequency(&old_frequency, frequency);
        }

        if let Some(day_time) = &req.day_time
            && *day_time != old_day_time
        {
            self.metrics
                .shift_activity_day_time(&old_day_time, day_time);
        }

        if let Some(is_active) = req.is_active
            && is_active != old_is_active
        {
            self.metrics
                .adjust_active_activities(if is_active { 1.0 } else { -1.0 });
        }

        Ok(updated.to_response())
    }

    pub async fn delete_activity(&self, user_id: i64, activity_id: i64) -> DomainResult<()> {
        let activity = self
            .activity_repo
            .find_by_id(activity_id, user_id)
            .await
            .map_err(|err| match err {
                RepoError::NotFound => DomainError::new("activity not found"),
                _ => DomainError::new("failed to fetch activity"),
            })?;

        self.activity_repo
            .delete(activity_id, user_id)
            .await
            .map_err(|err| match err {
                RepoError::NotFound => DomainError::new("activity not found"),
                _ => DomainError::new("failed to delete activity"),
            })?;

        self.metrics.record_activity_deleted(
            &activity.frequency,
            &activity.day_time,
            activity.is_active,
        );

        Ok(())
    }

    pub async fn record_activity(
        &self,
        user_id: i64,
        activity_id: i64,
        req: &RecordActivityRequest,
    ) -> DomainResult<ActivityRecordResponse> {
        let activity = self
            .activity_repo
            .find_by_id(activity_id, user_id)
            .await
            .map_err(|_| DomainError::new("activity not found"))?;

        let now = Utc::now();
        let mut record = ActivityRecord {
            id: ObjectId::new(),
            activity_id,
            user_id,
            completion_date: normalize_completion_date(req.completion_date),
            notes: req.notes.clone(),
            created_at: now,
        };

        self.record_repo
            .create(&mut record)
            .await
            .map_err(|_| DomainError::new("failed to record activity completion"))?;

        self.metrics.record_activity_completion(&activity.frequency);

        Ok(record.to_response())
    }

    pub async fn get_activity_records(
        &self,
        user_id: i64,
        activity_id: i64,
        limit: i64,
    ) -> DomainResult<Vec<ActivityRecordResponse>> {
        self.activity_repo
            .find_by_id(activity_id, user_id)
            .await
            .map_err(|_| DomainError::new("activity not found"))?;

        let records = self
            .record_repo
            .find_by_activity_id(activity_id, user_id, limit)
            .await
            .map_err(|_| DomainError::new("failed to fetch activity records"))?;

        Ok(records.iter().map(ActivityRecord::to_response).collect())
    }

    pub async fn get_activity_stats(
        &self,
        user_id: i64,
        activity_id: i64,
        tz: Tz,
    ) -> DomainResult<ActivityStatsResponse> {
        let activity = self
            .activity_repo
            .find_by_id(activity_id, user_id)
            .await
            .map_err(|_| DomainError::new("activity not found"))?;

        let total_completions = self
            .record_repo
            .count_by_activity_id(activity_id, user_id)
            .await
            .map_err(|_| DomainError::new("failed to count completions"))?;

        let recent_records = self
            .get_activity_records(user_id, activity_id, 10)
            .await
            .unwrap_or_default();

        let streak = self
            .calculate_streak(user_id, activity_id, &activity, tz)
            .await
            .unwrap_or(StreakInfo {
                current: 0,
                longest: 0,
            });

        if streak.current > 0 {
            self.metrics
                .observe_activity_streak(i64::from(streak.current));
        }

        Ok(ActivityStatsResponse {
            activity_id,
            title: activity.title,
            total_completions,
            current_streak: streak.current,
            longest_streak: streak.longest,
            completion_rate: 0.0,
            recent_records,
        })
    }

    pub async fn revert_last_completion(
        &self,
        user_id: i64,
        activity_id: i64,
        target_date: Option<DateTime<chrono::FixedOffset>>,
        tz: Tz,
    ) -> DomainResult<()> {
        self.activity_repo
            .find_by_id(activity_id, user_id)
            .await
            .map_err(|_| DomainError::new("activity not found"))?;

        let date = match target_date {
            Some(value) => value.with_timezone(&tz).date_naive(),
            None => now_in(tz).date_naive(),
        };
        let start_of_day = local_midnight_utc(date, tz);
        let end_of_day = start_of_day + Duration::days(1);

        self.record_repo
            .delete_latest_for_date(activity_id, user_id, start_of_day, end_of_day)
            .await
            .map_err(|err| match err {
                RepoError::NotFound => DomainError::new("no completion found to revert"),
                _ => DomainError::new("failed to revert completion"),
            })?;

        self.metrics.record_activity_completion_revert();

        Ok(())
    }

    pub async fn get_user_activities_filtered(
        &self,
        user_id: i64,
        filter: &ActivityFilter,
        tz: Tz,
    ) -> DomainResult<Vec<ActivityResponse>> {
        let mut activities = self
            .activity_repo
            .find_filtered(user_id, filter)
            .await
            .map_err(|_| DomainError::new("failed to fetch activities"))?;

        let target_date = match parse_scheduled_date(&filter.scheduled_for)? {
            Some(date) => date,
            None => now_in(tz).date_naive(),
        };
        let target_instant = if filter.scheduled_for.is_empty() {
            Utc::now()
        } else {
            local_midnight_utc(target_date, tz)
        };

        let ids: Vec<i64> = activities.iter().map(|activity| activity.id).collect();
        let metadata = self
            .record_repo
            .get_completion_metadata(user_id, &ids, tz)
            .await
            .unwrap_or_else(|_| CompletionMetadata::empty());

        if !filter.scheduled_for.is_empty() {
            activities = filter_by_scheduled_date(&activities, target_date, &metadata, tz);
        }

        let completions = self
            .record_repo
            .get_completions_for_date(user_id, target_instant, tz)
            .await
            .map_err(|_| DomainError::new("failed to fetch completions"))?;

        let mut responses = Vec::with_capacity(activities.len());
        for activity in &activities {
            let streak = self
                .calculate_streak(user_id, activity.id, activity, tz)
                .await
                .unwrap_or(StreakInfo {
                    current: 0,
                    longest: 0,
                });
            let count = completions.get(&activity.id).copied().unwrap_or(0);
            responses.push(activity.to_response_with_completions(count, Some(streak)));
        }

        self.attach_routines(&mut responses).await;
        Ok(responses)
    }

    pub async fn list_public_by_user(&self, user_id: i64) -> DomainResult<Vec<ActivityResponse>> {
        let activities = self
            .activity_repo
            .find_public_by_user_id(user_id)
            .await
            .map_err(|_| DomainError::new("failed to fetch activities"))?;
        Ok(activities.iter().map(Activity::to_response).collect())
    }

    /// Overall day streak: consecutive days where every active activity due
    /// that day was completed.
    pub async fn get_global_streak(&self, user_id: i64, tz: Tz) -> DomainResult<StreakInfo> {
        let activities = self
            .activity_repo
            .find_active_by_user_id(user_id)
            .await
            .map_err(|_| DomainError::new("failed to fetch activities"))?;
        if activities.is_empty() {
            return Ok(StreakInfo {
                current: 0,
                longest: 0,
            });
        }

        let ids: Vec<i64> = activities.iter().map(|activity| activity.id).collect();
        let inputs: Vec<StreakInput> = activities
            .iter()
            .map(|activity| StreakInput {
                activity_id: activity.id,
                frequency: activity.frequency.clone(),
                day_frequency: streak::parse_day_frequency(&activity.day_frequency),
                completion_amount: activity.completion_amount,
            })
            .collect();

        let (from, to) = streak::window(tz, streak::DEFAULT_WINDOW_DAYS);
        let daily = self
            .record_repo
            .get_daily_counts(user_id, &ids, from, to, tz)
            .await
            .map_err(|_| DomainError::new("failed to fetch completion counts"))?;

        Ok(streak::compute(
            &daily,
            &inputs,
            tz,
            streak::DEFAULT_WINDOW_DAYS,
        ))
    }

    pub async fn calculate_streak(
        &self,
        user_id: i64,
        activity_id: i64,
        activity: &Activity,
        tz: Tz,
    ) -> DomainResult<StreakInfo> {
        let records = self
            .record_repo
            .find_all(activity_id, user_id)
            .await
            .map_err(|_| DomainError::new("failed to fetch activity records"))?;
        if records.is_empty() {
            return Ok(StreakInfo {
                current: 0,
                longest: 0,
            });
        }

        let today = now_in(tz).date_naive();
        Ok(match activity.frequency.as_str() {
            FREQUENCY_DAILY => {
                calculate_daily_streak_at(&records, activity.completion_amount, tz, today)
            }
            FREQUENCY_WEEKLY => calculate_weekly_streak_at(&records, activity, tz, today),
            FREQUENCY_MONTHLY => calculate_monthly_streak_at(&records, tz, today),
            _ => StreakInfo {
                current: 0,
                longest: 0,
            },
        })
    }

    async fn attach_routines(&self, responses: &mut [ActivityResponse]) {
        let ids: Vec<i64> = responses.iter().map(|response| response.id).collect();
        if ids.is_empty() {
            return;
        }
        match self
            .routine_repo
            .find_routines_by_activity_ids(&ids, responses[0].user_id)
            .await
        {
            Ok(mut map) => {
                for response in responses.iter_mut() {
                    if let Some(routines) = map.remove(&response.id) {
                        response.routines = routines;
                    }
                }
            }
            Err(err) => eprintln!("Warning: failed to fetch routine refs: {err}"),
        }
    }
}

/// Go `ShouldShowToday`.
pub fn should_show_today(
    activity: &Activity,
    metadata: &CompletionMetadata,
    now: DateTime<Tz>,
) -> bool {
    match activity.frequency.as_str() {
        FREQUENCY_DAILY => true,
        FREQUENCY_WEEKLY => {
            if activity.day_frequency.is_empty() {
                return false;
            }
            let Ok(days) = serde_json::from_str::<Vec<String>>(&activity.day_frequency) else {
                return false;
            };
            let current = weekday_name(now.weekday());
            days.iter().any(|day| day.eq_ignore_ascii_case(current))
        }
        FREQUENCY_MONTHLY => !metadata.monthly_completions.contains_key(&activity.id),
        _ => false,
    }
}

/// Validate the JSON-encoded week-day list exactly like Go's
/// `validateDayFrequency`: malformed JSON and unknown names are errors.
pub fn validate_day_frequency(day_frequency: &str) -> DomainResult<()> {
    let days: Option<Vec<String>> = serde_json::from_str(day_frequency)
        .map_err(|_| DomainError::new("invalid day frequency format"))?;
    for day in days.unwrap_or_default() {
        if !VALID_WEEKDAYS.contains(&day.as_str()) {
            return Err(DomainError(format!("invalid day: {day}")));
        }
    }
    Ok(())
}

fn build_update_map(req: &UpdateActivityRequest) -> Option<ActivityUpdates> {
    let mut updates = ActivityUpdates::default();

    if let Some(value) = &req.title {
        updates.title = Some(value.clone());
    }
    if let Some(value) = &req.description {
        updates.description = Some(value.clone());
    }
    if let Some(value) = req.completion_amount {
        updates.completion_amount = Some(value);
    }
    if let Some(value) = &req.frequency {
        if value == FREQUENCY_WEEKLY
            && req
                .day_frequency
                .as_deref()
                .is_some_and(|days| !days.is_empty())
            && validate_day_frequency(req.day_frequency.as_deref().unwrap_or("")).is_err()
        {
            return None;
        }
        updates.frequency = Some(value.clone());
    }
    if let Some(value) = &req.day_frequency {
        updates.day_frequency = Some(value.clone());
    }
    if let Some(value) = &req.day_time {
        updates.day_time = Some(value.clone());
    }
    if let Some(value) = req.is_active {
        updates.is_active = Some(value);
    }
    if let Some(value) = &req.privacy_status {
        updates.privacy_status = Some(value.clone());
    }

    Some(updates)
}

fn parse_scheduled_date(value: &str) -> DomainResult<Option<NaiveDate>> {
    if value.is_empty() {
        return Ok(None);
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map(Some)
        .map_err(|_| DomainError::new("invalid date format, use YYYY-MM-DD"))
}

fn filter_by_scheduled_date(
    activities: &[Activity],
    target_date: NaiveDate,
    metadata: &CompletionMetadata,
    tz: Tz,
) -> Vec<Activity> {
    let weekday = weekday_name(target_date.weekday());
    let start_of_target_date = local_midnight_utc(target_date, tz);
    let end_of_filter = start_of_target_date + Duration::days(1);
    let target_month_key = format_date_month(target_date);

    let mut filtered = Vec::new();
    for activity in activities {
        if activity.created_at > end_of_filter {
            continue;
        }

        match activity.frequency.as_str() {
            FREQUENCY_DAILY => filtered.push(activity.clone()),
            FREQUENCY_WEEKLY => {
                if activity.day_frequency.is_empty() {
                    continue;
                }
                let Ok(days) = serde_json::from_str::<Vec<String>>(&activity.day_frequency) else {
                    continue;
                };
                if days.iter().any(|day| day.eq_ignore_ascii_case(weekday)) {
                    filtered.push(activity.clone());
                }
            }
            FREQUENCY_MONTHLY => {
                if let Some(completion) = metadata.monthly_completions.get(&activity.id) {
                    let completion_month = completion.format("%Y-%m").to_string();
                    if completion_month == target_month_key {
                        continue;
                    }
                }
                filtered.push(activity.clone());
            }
            _ => {}
        }
    }
    filtered
}

/// Daily streak (per-activity, `calculateDailyStreak`).
pub fn calculate_daily_streak_at(
    records: &[ActivityRecord],
    required_amount: i32,
    tz: Tz,
    today: NaiveDate,
) -> StreakInfo {
    let mut completions_by_day: HashMap<String, i32> = HashMap::new();
    for record in records {
        *completions_by_day
            .entry(format_day(record.completion_date, tz))
            .or_insert(0) += 1;
    }

    let mut current = 0;
    for i in 0..365 {
        let check_date = today - Duration::days(i);
        let key = format_date(check_date);
        let count = completions_by_day.get(&key).copied().unwrap_or(0);
        if count < required_amount {
            if i == 0 {
                continue;
            }
            break;
        }
        current += 1;
    }

    let mut longest = calculate_longest_daily_streak(&completions_by_day, required_amount);
    if current > longest {
        longest = current;
    }
    StreakInfo { current, longest }
}

fn calculate_longest_daily_streak(
    completions_by_day: &HashMap<String, i32>,
    required_amount: i32,
) -> i32 {
    if completions_by_day.is_empty() {
        return 0;
    }

    let mut dates: Vec<NaiveDate> = completions_by_day
        .keys()
        .filter_map(|key| NaiveDate::parse_from_str(key, "%Y-%m-%d").ok())
        .collect();
    dates.sort();

    let mut longest = 0;
    let mut run = 0;
    let mut previous: Option<NaiveDate> = None;

    for date in dates {
        let key = format_date(date);
        if completions_by_day.get(&key).copied().unwrap_or(0) < required_amount {
            run = 0;
            continue;
        }

        match previous {
            None => run = 1,
            Some(prev) => {
                if (date - prev).num_days() == 1 {
                    run += 1;
                } else {
                    run = 1;
                }
            }
        }

        if run > longest {
            longest = run;
        }
        previous = Some(date);
    }

    longest
}

/// Weekly streak (per-activity, `calculateWeeklyStreak`).
pub fn calculate_weekly_streak_at(
    records: &[ActivityRecord],
    activity: &Activity,
    tz: Tz,
    today: NaiveDate,
) -> StreakInfo {
    if activity.day_frequency.is_empty() {
        return StreakInfo {
            current: 0,
            longest: 0,
        };
    }
    let Ok(scheduled_days) = serde_json::from_str::<Vec<String>>(&activity.day_frequency) else {
        return StreakInfo {
            current: 0,
            longest: 0,
        };
    };

    let mut completions_by_day: HashMap<String, i32> = HashMap::new();
    for record in records {
        *completions_by_day
            .entry(format_day(record.completion_date, tz))
            .or_insert(0) += 1;
    }

    let mut current = 0;
    let mut longest = 0;

    for week_offset in 0..52 {
        let week_start = today
            - Duration::days(
                i64::from(today.weekday().num_days_from_sunday()) + 7 * i64::from(week_offset),
            );
        let mut week_complete = true;

        for day_name in &scheduled_days {
            let day_offset = day_name_to_offset(day_name);
            let target_date = week_start + Duration::days(i64::from(day_offset));
            if target_date > today {
                continue;
            }
            let key = format_date(target_date);
            let count = completions_by_day.get(&key).copied().unwrap_or(0);
            if count < activity.completion_amount {
                week_complete = false;
                break;
            }
        }

        if week_complete {
            current += 1;
            if current > longest {
                longest = current;
            }
        } else if week_offset > 0 {
            break;
        }
    }

    StreakInfo { current, longest }
}

fn day_name_to_offset(day: &str) -> i32 {
    match day.to_ascii_lowercase().as_str() {
        "sunday" => 0,
        "monday" => 1,
        "tuesday" => 2,
        "wednesday" => 3,
        "thursday" => 4,
        "friday" => 5,
        "saturday" => 6,
        _ => 0,
    }
}

/// Monthly streak (per-activity, `calculateMonthlyStreak`).
pub fn calculate_monthly_streak_at(
    records: &[ActivityRecord],
    tz: Tz,
    today: NaiveDate,
) -> StreakInfo {
    let months: HashSet<String> = records
        .iter()
        .map(|record| format_month(record.completion_date, tz))
        .collect();

    let mut current = 0;
    let mut longest = 0;

    for i in 0..24 {
        let check_month = format_date_month(add_months(today, -i));
        if months.contains(&check_month) {
            current += 1;
            if current > longest {
                longest = current;
            }
        } else if i > 0 {
            break;
        }
    }

    StreakInfo { current, longest }
}

/// The streak `Window` helper is part of the public behavior surface.
pub use super::streak::window as streak_window;

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use chrono_tz::Tz;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn activity(frequency: &str, day_frequency: &str) -> Activity {
        Activity {
            id: 7,
            user_id: 1,
            title: "Test".into(),
            description: String::new(),
            frequency: frequency.into(),
            day_frequency: day_frequency.into(),
            day_time: "morning".into(),
            privacy_status: "private".into(),
            completion_amount: 1,
            is_active: true,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn record(at: DateTime<Utc>) -> ActivityRecord {
        ActivityRecord {
            id: ObjectId::new(),
            activity_id: 7,
            user_id: 1,
            completion_date: at,
            notes: String::new(),
            created_at: at,
        }
    }

    #[test]
    fn should_show_today_matches_go_branches() {
        let tz = Tz::UTC;
        // 2026-08-13 is a Thursday.
        let now = tz.with_ymd_and_hms(2026, 8, 13, 12, 0, 0).unwrap();
        let mut metadata = CompletionMetadata::empty();

        assert!(should_show_today(&activity("daily", ""), &metadata, now));
        assert!(should_show_today(
            &activity("weekly", r#"["thursday"]"#),
            &metadata,
            now
        ));
        assert!(!should_show_today(
            &activity("weekly", r#"["monday"]"#),
            &metadata,
            now
        ));
        assert!(!should_show_today(&activity("weekly", ""), &metadata, now));

        assert!(should_show_today(&activity("monthly", ""), &metadata, now));
        metadata.monthly_completions.insert(7, Utc::now());
        assert!(!should_show_today(&activity("monthly", ""), &metadata, now));

        assert!(!should_show_today(&activity("bogus", ""), &metadata, now));
    }

    #[test]
    fn validate_day_frequency_matches_go_messages() {
        assert!(validate_day_frequency(r#"["monday","friday"]"#).is_ok());
        assert_eq!(
            validate_day_frequency("not json").unwrap_err().0,
            "invalid day frequency format"
        );
        assert_eq!(
            validate_day_frequency(r#"["monday","funday"]"#)
                .unwrap_err()
                .0,
            "invalid day: funday"
        );
    }

    #[test]
    fn daily_streak_counts_days() {
        let tz = Tz::UTC;
        let now = Utc.with_ymd_and_hms(2026, 8, 13, 12, 0, 0).unwrap();
        let records = vec![
            record(now),
            record(now - Duration::days(1)),
            record(now - Duration::days(2)),
        ];
        let streak = calculate_daily_streak_at(&records, 1, tz, date(2026, 8, 13));
        assert_eq!((streak.current, streak.longest), (3, 3));
    }

    #[test]
    fn daily_streak_breaks_after_gap() {
        let tz = Tz::UTC;
        let now = Utc.with_ymd_and_hms(2026, 8, 13, 12, 0, 0).unwrap();
        let records = vec![record(now), record(now - Duration::days(3))];
        let streak = calculate_daily_streak_at(&records, 1, tz, date(2026, 8, 13));
        assert_eq!((streak.current, streak.longest), (1, 1));
    }

    #[test]
    fn weekly_streak_counts_scheduled_weekdays() {
        let tz = Tz::UTC;
        // Monday Aug 10 and Monday Aug 3.
        let records = vec![
            record(Utc.with_ymd_and_hms(2026, 8, 10, 9, 0, 0).unwrap()),
            record(Utc.with_ymd_and_hms(2026, 8, 3, 9, 0, 0).unwrap()),
        ];
        let streak = calculate_weekly_streak_at(
            &records,
            &activity("weekly", r#"["monday"]"#),
            tz,
            date(2026, 8, 13),
        );
        assert_eq!((streak.current, streak.longest), (2, 2));
    }

    #[test]
    fn weekly_streak_without_schedule_is_zero() {
        let tz = Tz::UTC;
        let records = vec![record(Utc::now())];
        let streak =
            calculate_weekly_streak_at(&records, &activity("weekly", ""), tz, date(2026, 8, 13));
        assert_eq!((streak.current, streak.longest), (0, 0));
    }

    #[test]
    fn monthly_streak_counts_consecutive_months() {
        let tz = Tz::UTC;
        let records = vec![
            record(Utc.with_ymd_and_hms(2026, 8, 5, 9, 0, 0).unwrap()),
            record(Utc.with_ymd_and_hms(2026, 7, 5, 9, 0, 0).unwrap()),
        ];
        let streak = calculate_monthly_streak_at(&records, tz, date(2026, 8, 20));
        assert_eq!((streak.current, streak.longest), (2, 2));
    }

    #[test]
    fn scheduled_filter_respects_frequency_and_creation() {
        let tz = Tz::UTC;
        let mut daily = activity("daily", "");
        daily.id = 1;
        daily.created_at = Utc.with_ymd_and_hms(2026, 8, 1, 0, 0, 0).unwrap();
        let mut weekly = activity("weekly", r#"["thursday"]"#);
        weekly.id = 2;
        weekly.created_at = daily.created_at;
        let mut late_created = activity("daily", "");
        late_created.id = 3;
        late_created.created_at = Utc.with_ymd_and_hms(2026, 8, 15, 0, 0, 0).unwrap();
        let mut monthly = activity("monthly", "");
        monthly.id = 4;
        monthly.created_at = daily.created_at;

        let mut metadata = CompletionMetadata::empty();
        metadata
            .monthly_completions
            .insert(4, Utc.with_ymd_and_hms(2026, 8, 2, 0, 0, 0).unwrap());

        let filtered = filter_by_scheduled_date(
            &[daily, weekly, late_created, monthly],
            date(2026, 8, 13),
            &metadata,
            tz,
        );
        let ids: Vec<i64> = filtered.iter().map(|a| a.id).collect();
        assert_eq!(ids, vec![1, 2]);
    }

    #[test]
    fn build_update_map_invalid_weekly_is_a_noop() {
        let req = UpdateActivityRequest {
            frequency: Some("weekly".into()),
            day_frequency: Some(r#"["funday"]"#.into()),
            ..Default::default()
        };
        assert!(build_update_map(&req).is_none());
    }
}
