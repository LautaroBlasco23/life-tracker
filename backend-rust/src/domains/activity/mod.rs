//! `activity` domain port of `backend/internal/domain/activity`.
//!
//! The module owns not only the activity HTTP surface but also the shared
//! activity model, PostgreSQL repository, MongoDB record repository and streak
//! engine. The routine and social ports reuse those pieces directly, so they
//! never depend on externally owned domain modules.

pub mod dto;
pub mod error;
mod http;
pub mod model;
pub mod repo;
pub mod service;
pub mod streak;
pub mod time_util;

pub use dto::{
    ActivityFilter, ActivityRecordResponse, ActivityResponse, ActivityStatsResponse,
    CreateActivityRequest, RecordActivityRequest, RevertCompletionRequest, RoutineRef, StreakInfo,
    UpdateActivityRequest,
};
pub use error::{DomainError, DomainResult, RepoError};
pub use model::{Activity, ActivityRecord, CompletionMetadata};
pub use repo::{
    ActivityRecordRepository, ActivityRepository, ActivityUpdates, RoutineRefRepository,
};
pub use service::{
    ActivityService, calculate_daily_streak_at, calculate_monthly_streak_at,
    calculate_weekly_streak_at, should_show_today, validate_day_frequency,
};
pub use streak::{DEFAULT_WINDOW_DAYS, Input as StreakInput};

use crate::server::DomainRoutes;

/// Activity routes (all JWT-protected).
pub fn routes() -> DomainRoutes {
    http::domain_routes()
}

pub use http::error_response;
