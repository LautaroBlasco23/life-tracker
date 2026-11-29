//! Business rules for time records, ported from
//! `backend/internal/domain/time/service`.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;

use super::dto::{
    CreateTimeRecordRequest, TimeRecordFilter, TimeRecordResponse, TimeStatsResponse,
    UpdateTimeRecordRequest,
};
use super::filter::calculate_range;
use super::model::{NewTimeRecord, TimeRecordRow, TimeRecordUpdates};
use super::repository::{RepositoryError, TimeRecordRepository};

#[derive(Clone)]
pub struct TimeService {
    repo: TimeRecordRepository,
}

impl TimeService {
    pub fn new(repo: TimeRecordRepository) -> Self {
        Self { repo }
    }

    pub async fn create_record(
        &self,
        user_id: i64,
        req: &CreateTimeRecordRequest,
    ) -> Result<TimeRecordResponse, String> {
        let record = NewTimeRecord {
            user_id,
            category: req.category.clone(),
            description: req.description.clone(),
            duration_minutes: req.duration_minutes,
        };

        self.repo
            .create(&record)
            .await
            .map(|row| row.to_response())
            .map_err(|_| "failed to create time record".to_string())
    }

    pub async fn get_records(
        &self,
        user_id: i64,
        filter: &TimeRecordFilter,
        tz: Tz,
        now: DateTime<Utc>,
    ) -> Result<Vec<TimeRecordResponse>, String> {
        let range = calculate_range(filter, tz, now);
        self.repo
            .find_by_user_id(user_id, &filter.category, &range)
            .await
            .map(|rows| rows.iter().map(TimeRecordRow::to_response).collect())
            .map_err(|_| "failed to fetch time records".to_string())
    }

    pub async fn get_record(
        &self,
        user_id: i64,
        record_id: i64,
    ) -> Result<TimeRecordResponse, String> {
        match self.repo.find_by_id(record_id, user_id).await {
            Ok(row) => Ok(row.to_response()),
            Err(RepositoryError::NotFound) => Err("time record not found".to_string()),
            Err(_) => Err("failed to fetch time record".to_string()),
        }
    }

    pub async fn update_record(
        &self,
        user_id: i64,
        record_id: i64,
        req: &UpdateTimeRecordRequest,
    ) -> Result<TimeRecordResponse, String> {
        let record = match self.repo.find_by_id(record_id, user_id).await {
            Ok(record) => record,
            Err(RepositoryError::NotFound) => {
                return Err("time record not found".to_string());
            }
            Err(_) => return Err("failed to fetch time record".to_string()),
        };

        let updates = TimeRecordUpdates {
            category: req.category.clone(),
            description: req.description.clone(),
            duration_minutes: req.duration_minutes,
        };
        if updates.is_empty() {
            return Ok(record.to_response());
        }

        self.repo
            .update(record.id, &updates)
            .await
            .map_err(|_| "failed to update time record".to_string())?;

        self.repo
            .find_by_id(record_id, user_id)
            .await
            .map(|row| row.to_response())
            .map_err(|_| "failed to fetch updated time record".to_string())
    }

    pub async fn delete_record(&self, user_id: i64, record_id: i64) -> Result<(), String> {
        match self.repo.delete(record_id, user_id).await {
            Ok(()) => Ok(()),
            Err(RepositoryError::NotFound) => Err("time record not found".to_string()),
            Err(_) => Err("failed to delete time record".to_string()),
        }
    }

    /// Aggregate every live record of the user. `topCategory` keeps the first
    /// category with a strictly greater total (Go iterates a map, so ties are
    /// unspecified there; a `BTreeMap` makes the choice deterministic).
    pub async fn get_stats(&self, user_id: i64) -> Result<TimeStatsResponse, String> {
        let records = self
            .repo
            .find_all_by_user_id(user_id)
            .await
            .map_err(|_| "failed to fetch time records for stats".to_string())?;

        let mut total_minutes: i64 = 0;
        let mut category_totals: BTreeMap<String, i64> = BTreeMap::new();
        for record in &records {
            total_minutes += record.duration_minutes;
            *category_totals.entry(record.category.clone()).or_insert(0) += record.duration_minutes;
        }

        let mut top_category = String::new();
        let mut top_category_minutes = 0;
        for (category, minutes) in &category_totals {
            if *minutes > top_category_minutes {
                top_category = category.clone();
                top_category_minutes = *minutes;
            }
        }

        Ok(TimeStatsResponse {
            total_minutes,
            record_count: records.len() as i64,
            category_totals,
            top_category,
            top_category_minutes,
        })
    }
}
