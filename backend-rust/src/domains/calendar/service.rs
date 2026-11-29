//! Business rules for calendar events, ported from
//! `backend/internal/domain/calendar/service`.

use chrono::{DateTime, Utc};
use chrono_tz::Tz;

use super::dto::{
    CalendarEventResponse, CreateCalendarEventRequest, RECURRENCE_RULE_WEEKLY, SCOPE_SERIES,
    UpdateCalendarEventRequest,
};
use super::model::{CalendarEventFilter, CalendarEventRow, CalendarEventUpdates, NewCalendarEvent};
use super::recurrence::{
    build_occurrences, new_series_id, recurrence_interval, validate_event_interval, weekdays_echo,
};
use super::repository::{CalendarEventRepository, RepositoryError};

#[derive(Clone)]
pub struct CalendarService {
    repo: CalendarEventRepository,
}

impl CalendarService {
    pub fn new(repo: CalendarEventRepository) -> Self {
        Self { repo }
    }

    /// Store a new event. A recurrence triggers materialization: one row per
    /// occurrence sharing a series id. `tz` is the user's timezone from
    /// `X-Timezone` and only affects the wall clock of a recurring series.
    pub async fn create_event(
        &self,
        user_id: i64,
        req: &CreateCalendarEventRequest,
        tz: Tz,
    ) -> Result<CalendarEventResponse, String> {
        validate_event_interval(req.start_at, req.end_at)?;

        if req.recurrence.is_some() {
            return self.create_recurring_event(user_id, req, tz).await;
        }

        let event = NewCalendarEvent {
            user_id,
            title: req.title.clone(),
            description: req.description.clone(),
            category: req.category.clone(),
            start_at: req.start_at,
            end_at: req.end_at,
            series_id: None,
            occurrence_index: None,
            recurrence_rule: None,
            recurrence_until: None,
            recurrence_interval: None,
            recurrence_weekdays: None,
        };

        self.repo
            .create(&event)
            .await
            .map(|row| row.to_response())
            .map_err(|_| "failed to create calendar event".to_string())
    }

    async fn create_recurring_event(
        &self,
        user_id: i64,
        req: &CreateCalendarEventRequest,
        tz: Tz,
    ) -> Result<CalendarEventResponse, String> {
        let (occurrences, weekdays) = build_occurrences(req, tz)?;

        let series_id = new_series_id();
        let recurrence = req
            .recurrence
            .as_ref()
            .expect("recurrence checked before build_occurrences");
        let rule = RECURRENCE_RULE_WEEKLY.to_string();
        let interval = recurrence_interval(recurrence);
        let until = recurrence.until.expect("build_occurrences requires until");
        let echo = weekdays_echo(&weekdays);

        let events: Vec<NewCalendarEvent> = occurrences
            .iter()
            .enumerate()
            .map(|(index, occurrence)| NewCalendarEvent {
                user_id,
                title: req.title.clone(),
                description: req.description.clone(),
                category: req.category.clone(),
                start_at: occurrence.start_at,
                end_at: occurrence.end_at,
                series_id: Some(series_id.clone()),
                occurrence_index: Some(index as i32),
                recurrence_rule: Some(rule.clone()),
                recurrence_until: Some(until),
                recurrence_interval: Some(interval),
                recurrence_weekdays: Some(echo.clone()),
            })
            .collect();

        // Go indexes `occurrences[0]` and panics when an explicit weekday list
        // makes the first selected day fall after `until`. Answer with the
        // create failure instead of a panic; the row set is identical (none).
        if events.is_empty() {
            return Err("failed to create calendar event".to_string());
        }

        let rows = self
            .repo
            .create_many(&events)
            .await
            .map_err(|_| "failed to create calendar event".to_string())?;

        rows.first()
            .map(CalendarEventRow::to_response)
            .ok_or_else(|| "failed to create calendar event".to_string())
    }

    pub async fn get_events(
        &self,
        user_id: i64,
        filter: &CalendarEventFilter,
    ) -> Result<Vec<CalendarEventResponse>, String> {
        self.repo
            .find_by_user_id(user_id, filter)
            .await
            .map(|rows| rows.iter().map(CalendarEventRow::to_response).collect())
            .map_err(|_| "failed to fetch calendar events".to_string())
    }

    pub async fn get_event(
        &self,
        user_id: i64,
        event_id: i64,
    ) -> Result<CalendarEventResponse, String> {
        match self.repo.find_by_id(event_id, user_id).await {
            Ok(row) => Ok(row.to_response()),
            Err(RepositoryError::NotFound) => Err("calendar event not found".to_string()),
            Err(_) => Err("failed to fetch calendar event".to_string()),
        }
    }

    pub async fn update_event(
        &self,
        user_id: i64,
        event_id: i64,
        req: &UpdateCalendarEventRequest,
    ) -> Result<CalendarEventResponse, String> {
        let event = match self.repo.find_by_id(event_id, user_id).await {
            Ok(event) => event,
            Err(RepositoryError::NotFound) => {
                return Err("calendar event not found".to_string());
            }
            Err(_) => return Err("failed to fetch calendar event".to_string()),
        };

        let start_at = req.start_at.unwrap_or(event.start_at);
        let end_at = req.end_at.unwrap_or(event.end_at);
        validate_event_interval(start_at, end_at)?;

        let updates = CalendarEventUpdates {
            title: req.title.clone(),
            description: req.description.clone(),
            category: req.category.clone(),
            start_at: req.start_at,
            end_at: req.end_at,
        };
        if updates.is_empty() {
            return Ok(event.to_response());
        }

        if req.scope == SCOPE_SERIES && event.series_id.is_some() {
            self.update_series(user_id, &event, &updates, start_at, end_at)
                .await?;
        } else {
            self.repo
                .update(event.id, &updates)
                .await
                .map_err(|_| "failed to update calendar event".to_string())?;
        }

        self.repo
            .find_by_id(event_id, user_id)
            .await
            .map(|row| row.to_response())
            .map_err(|_| "failed to fetch updated calendar event".to_string())
    }

    /// Apply a change to every occurrence of a series. A new start shifts the
    /// whole series by the same delta and the edited occurrence's new duration
    /// is applied to all of them, so the series stays consistent.
    async fn update_series(
        &self,
        user_id: i64,
        target: &CalendarEventRow,
        updates: &CalendarEventUpdates,
        new_start: DateTime<Utc>,
        new_end: DateTime<Utc>,
    ) -> Result<(), String> {
        let series_id = target
            .series_id
            .as_deref()
            .expect("series id checked by caller");

        let occurrences = self
            .repo
            .find_by_series(user_id, series_id)
            .await
            .map_err(|_| "failed to fetch calendar series".to_string())?;
        if occurrences.is_empty() {
            return Err("calendar event not found".to_string());
        }

        let delta = new_start.signed_duration_since(target.start_at);
        let duration = new_end.signed_duration_since(new_start);

        let mut rows = Vec::with_capacity(occurrences.len());
        for occurrence in occurrences {
            let mut occurrence_updates = updates.clone();
            if occurrence_updates.start_at.is_some() {
                let shifted = occurrence.start_at + delta;
                occurrence_updates.start_at = Some(shifted);
                occurrence_updates.end_at = Some(shifted + duration);
            } else if occurrence_updates.end_at.is_some() {
                occurrence_updates.end_at = Some(occurrence.start_at + duration);
            }
            rows.push((occurrence.id, occurrence_updates));
        }

        self.repo
            .update_series(&rows)
            .await
            .map_err(|_| "failed to update calendar event".to_string())
    }

    /// Remove one occurrence, or every occurrence of its series with
    /// `scope = "series"`.
    pub async fn delete_event(
        &self,
        user_id: i64,
        event_id: i64,
        scope: &str,
    ) -> Result<(), String> {
        if scope == SCOPE_SERIES {
            return self.delete_series(user_id, event_id).await;
        }

        match self.repo.delete(event_id, user_id).await {
            Ok(()) => Ok(()),
            Err(RepositoryError::NotFound) => Err("calendar event not found".to_string()),
            Err(_) => Err("failed to delete calendar event".to_string()),
        }
    }

    async fn delete_series(&self, user_id: i64, event_id: i64) -> Result<(), String> {
        let event = match self.repo.find_by_id(event_id, user_id).await {
            Ok(event) => event,
            Err(RepositoryError::NotFound) => {
                return Err("calendar event not found".to_string());
            }
            Err(_) => return Err("failed to fetch calendar event".to_string()),
        };

        let Some(series_id) = event.series_id.as_deref() else {
            return match self.repo.delete(event_id, user_id).await {
                Ok(()) => Ok(()),
                Err(RepositoryError::NotFound) => Err("calendar event not found".to_string()),
                Err(_) => Err("failed to delete calendar event".to_string()),
            };
        };

        match self.repo.delete_series(user_id, series_id).await {
            Ok(0) => Err("calendar event not found".to_string()),
            Ok(_) => Ok(()),
            Err(_) => Err("failed to delete calendar event".to_string()),
        }
    }
}
