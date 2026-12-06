//! Activity HTTP handlers, envelopes and OpenAPI fragment.
//!
//! Route paths are relative to `/api`; the central server applies JWT once so
//! these handlers never add auth middleware.

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Serialize;
use utoipa::{OpenApi, ToSchema};

use crate::auth::AuthenticatedUser;
use crate::middleware::Timezone;
use crate::server::{AppState, DomainRoutes};

use super::dto::{
    ActivityFilter, ActivityRecordResponse, ActivityResponse, ActivityStatsResponse,
    CreateActivityRequest, RecordActivityRequest, RevertCompletionRequest, StreakInfo,
    UpdateActivityRequest, create_request_is_valid, record_request_is_valid,
    update_request_is_valid,
};
use super::service::ActivityService;

#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorResponse {
    pub error: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MessageEnvelope {
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ActivityEnvelope {
    pub message: String,
    pub data: ActivityResponse,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ActivityListEnvelope {
    pub message: String,
    pub data: Vec<ActivityResponse>,
    pub count: u64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StreakEnvelope {
    pub message: String,
    pub data: StreakInfo,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RecordEnvelope {
    pub message: String,
    pub data: ActivityRecordResponse,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RecordListEnvelope {
    pub message: String,
    pub data: Vec<ActivityRecordResponse>,
    pub count: u64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StatsEnvelope {
    pub message: String,
    pub data: ActivityStatsResponse,
}

pub fn error_response(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(ErrorResponse {
            error: message.into(),
        }),
    )
        .into_response()
}

fn parse_query(raw: Option<String>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Some(raw) = raw {
        for (key, value) in url::form_urlencoded::parse(raw.as_bytes()) {
            map.entry(key.into_owned()).or_insert(value.into_owned());
        }
    }
    map
}

fn parse_activity_id(raw: &str) -> Result<i64, Box<Response>> {
    raw.parse::<u32>().map(i64::from).map_err(|_| {
        Box::new(error_response(
            StatusCode::BAD_REQUEST,
            "Invalid activity ID",
        ))
    })
}

fn service(state: &AppState) -> ActivityService {
    ActivityService::new(state.db.clone(), &state.mongo, state.metrics.clone())
}

pub async fn create_activity(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Bytes,
) -> Response {
    let Ok(req) = serde_json::from_slice::<CreateActivityRequest>(&body) else {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    };
    if !create_request_is_valid(&req) {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    }

    match service(&state).create_activity(user.user_id, &req).await {
        Ok(activity) => (
            StatusCode::CREATED,
            Json(ActivityEnvelope {
                message: "Activity created successfully".into(),
                data: activity,
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

pub async fn get_user_activities(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Timezone(tz): Timezone,
    RawQuery(raw): RawQuery,
) -> Response {
    let query = parse_query(raw);
    let filter = ActivityFilter {
        frequency: query.get("frequency").cloned().unwrap_or_default(),
        day_time: query.get("day_time").cloned().unwrap_or_default(),
        scheduled_for: query.get("scheduled_for").cloned().unwrap_or_default(),
    };

    match service(&state)
        .get_user_activities_filtered(user.user_id, &filter, tz)
        .await
    {
        Ok(activities) => {
            let count = activities.len() as u64;
            (
                StatusCode::OK,
                Json(ActivityListEnvelope {
                    message: "Activities retrieved successfully".into(),
                    data: activities,
                    count,
                }),
            )
                .into_response()
        }
        Err(err) => error_response(StatusCode::INTERNAL_SERVER_ERROR, err.0),
    }
}

pub async fn get_today_activities(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Timezone(tz): Timezone,
) -> Response {
    match service(&state).get_today_activities(user.user_id, tz).await {
        Ok(activities) => {
            let count = activities.len() as u64;
            (
                StatusCode::OK,
                Json(ActivityListEnvelope {
                    message: "Today's activities retrieved successfully".into(),
                    data: activities,
                    count,
                }),
            )
                .into_response()
        }
        Err(err) => error_response(StatusCode::INTERNAL_SERVER_ERROR, err.0),
    }
}

pub async fn get_global_streak(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Timezone(tz): Timezone,
) -> Response {
    match service(&state).get_global_streak(user.user_id, tz).await {
        Ok(streak) => (
            StatusCode::OK,
            Json(StreakEnvelope {
                message: "Global streak retrieved successfully".into(),
                data: streak,
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::INTERNAL_SERVER_ERROR, err.0),
    }
}

pub async fn get_activity(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Response {
    let activity_id = match parse_activity_id(&id) {
        Ok(id) => id,
        Err(response) => return *response,
    };

    match service(&state)
        .get_activity(user.user_id, activity_id)
        .await
    {
        Ok(activity) => (
            StatusCode::OK,
            Json(ActivityEnvelope {
                message: "Activity retrieved successfully".into(),
                data: activity,
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::NOT_FOUND, err.0),
    }
}

pub async fn update_activity(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let activity_id = match parse_activity_id(&id) {
        Ok(id) => id,
        Err(response) => return *response,
    };
    let Ok(req) = serde_json::from_slice::<UpdateActivityRequest>(&body) else {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    };
    if !update_request_is_valid(&req) {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    }

    match service(&state)
        .update_activity(user.user_id, activity_id, &req)
        .await
    {
        Ok(activity) => (
            StatusCode::OK,
            Json(ActivityEnvelope {
                message: "Activity updated successfully".into(),
                data: activity,
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

pub async fn delete_activity(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Response {
    let activity_id = match parse_activity_id(&id) {
        Ok(id) => id,
        Err(response) => return *response,
    };

    match service(&state)
        .delete_activity(user.user_id, activity_id)
        .await
    {
        Ok(()) => (
            StatusCode::OK,
            Json(MessageEnvelope {
                message: "Activity deleted successfully".into(),
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

pub async fn record_activity(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let activity_id = match parse_activity_id(&id) {
        Ok(id) => id,
        Err(response) => return *response,
    };
    let Ok(req) = serde_json::from_slice::<RecordActivityRequest>(&body) else {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    };
    if !record_request_is_valid(&req) {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    }

    match service(&state)
        .record_activity(user.user_id, activity_id, &req)
        .await
    {
        Ok(record) => (
            StatusCode::CREATED,
            Json(RecordEnvelope {
                message: "Activity completion recorded successfully".into(),
                data: record,
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

pub async fn get_activity_records(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
    RawQuery(raw): RawQuery,
) -> Response {
    let activity_id = match parse_activity_id(&id) {
        Ok(id) => id,
        Err(response) => return *response,
    };

    let limit = parse_query(raw)
        .get("limit")
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(50);

    match service(&state)
        .get_activity_records(user.user_id, activity_id, limit)
        .await
    {
        Ok(records) => {
            let count = records.len() as u64;
            (
                StatusCode::OK,
                Json(RecordListEnvelope {
                    message: "Activity records retrieved successfully".into(),
                    data: records,
                    count,
                }),
            )
                .into_response()
        }
        Err(err) => error_response(StatusCode::NOT_FOUND, err.0),
    }
}

pub async fn get_activity_stats(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Timezone(tz): Timezone,
    Path(id): Path<String>,
) -> Response {
    let activity_id = match parse_activity_id(&id) {
        Ok(id) => id,
        Err(response) => return *response,
    };

    match service(&state)
        .get_activity_stats(user.user_id, activity_id, tz)
        .await
    {
        Ok(stats) => (
            StatusCode::OK,
            Json(StatsEnvelope {
                message: "Activity stats retrieved successfully".into(),
                data: stats,
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::NOT_FOUND, err.0),
    }
}

pub async fn revert_last_completion(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Timezone(tz): Timezone,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let activity_id = match parse_activity_id(&id) {
        Ok(id) => id,
        Err(response) => return *response,
    };

    let req = if body.is_empty() {
        RevertCompletionRequest::default()
    } else {
        match serde_json::from_slice::<serde_json::Value>(&body) {
            Ok(serde_json::Value::Null) => RevertCompletionRequest::default(),
            Ok(value) => match serde_json::from_value::<RevertCompletionRequest>(value) {
                Ok(req) => req,
                Err(_) => {
                    return error_response(StatusCode::BAD_REQUEST, "Invalid request body");
                }
            },
            Err(_) => return error_response(StatusCode::BAD_REQUEST, "Invalid request body"),
        }
    };

    match service(&state)
        .revert_last_completion(user.user_id, activity_id, req.target_date, tz)
        .await
    {
        Ok(()) => (
            StatusCode::OK,
            Json(MessageEnvelope {
                message: "Latest completion reverted successfully".into(),
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(
        create_activity_doc,
        get_user_activities_doc,
        get_today_activities_doc,
        get_global_streak_doc,
        get_activity_doc,
        update_activity_doc,
        delete_activity_doc,
        record_activity_doc,
        get_activity_records_doc,
        get_activity_stats_doc,
        revert_last_completion_doc,
    ),
    components(schemas(
        ActivityResponse,
        ActivityRecordResponse,
        ActivityStatsResponse,
        CreateActivityRequest,
        UpdateActivityRequest,
        RecordActivityRequest,
        RevertCompletionRequest,
        StreakInfo,
        super::dto::RoutineRef,
        ErrorResponse,
        MessageEnvelope,
        ActivityEnvelope,
        ActivityListEnvelope,
        StreakEnvelope,
        RecordEnvelope,
        RecordListEnvelope,
        StatsEnvelope,
    ))
)]
struct ActivityApi;

pub fn protected_router() -> Router<AppState> {
    Router::new()
        .route(
            "/activities",
            post(create_activity).get(get_user_activities),
        )
        .route("/activities/today", get(get_today_activities))
        .route("/activities/streak", get(get_global_streak))
        .route(
            "/activities/{id}",
            get(get_activity)
                .put(update_activity)
                .delete(delete_activity),
        )
        .route("/activities/{id}/record", post(record_activity))
        .route("/activities/{id}/records", get(get_activity_records))
        .route("/activities/{id}/stats", get(get_activity_stats))
        .route("/activities/{id}/revert", delete(revert_last_completion))
}

pub fn openapi() -> utoipa::openapi::OpenApi {
    ActivityApi::openapi()
}

#[utoipa::path(
    post,
    path = "/api/activities",
    request_body = CreateActivityRequest,
    responses(
        (status = 201, description = "Activity created", body = ActivityEnvelope),
        (status = 400, description = "Invalid request", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "activities"
)]
#[allow(dead_code)]
fn create_activity_doc() {}

#[utoipa::path(
    get,
    path = "/api/activities",
    params(
        ("frequency" = Option<String>, Query, description = "Filter by frequency"),
        ("day_time" = Option<String>, Query, description = "Filter by day time"),
        ("scheduled_for" = Option<String>, Query, description = "YYYY-MM-DD target date"),
    ),
    responses(
        (status = 200, description = "Activities retrieved", body = ActivityListEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 500, description = "Server error", body = ErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "activities"
)]
#[allow(dead_code)]
fn get_user_activities_doc() {}

#[utoipa::path(
    get,
    path = "/api/activities/today",
    responses(
        (status = 200, description = "Today's activities", body = ActivityListEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 500, description = "Server error", body = ErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "activities"
)]
#[allow(dead_code)]
fn get_today_activities_doc() {}

#[utoipa::path(
    get,
    path = "/api/activities/streak",
    responses(
        (status = 200, description = "Global streak", body = StreakEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 500, description = "Server error", body = ErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "activities"
)]
#[allow(dead_code)]
fn get_global_streak_doc() {}

#[utoipa::path(
    get,
    path = "/api/activities/{id}",
    params(("id" = String, Path, description = "Activity ID")),
    responses(
        (status = 200, description = "Activity retrieved", body = ActivityEnvelope),
        (status = 400, description = "Invalid activity ID", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 404, description = "Activity not found", body = ErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "activities"
)]
#[allow(dead_code)]
fn get_activity_doc() {}

#[utoipa::path(
    put,
    path = "/api/activities/{id}",
    params(("id" = String, Path, description = "Activity ID")),
    request_body = UpdateActivityRequest,
    responses(
        (status = 200, description = "Activity updated", body = ActivityEnvelope),
        (status = 400, description = "Invalid request", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "activities"
)]
#[allow(dead_code)]
fn update_activity_doc() {}

#[utoipa::path(
    delete,
    path = "/api/activities/{id}",
    params(("id" = String, Path, description = "Activity ID")),
    responses(
        (status = 200, description = "Activity deleted", body = MessageEnvelope),
        (status = 400, description = "Invalid request", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "activities"
)]
#[allow(dead_code)]
fn delete_activity_doc() {}

#[utoipa::path(
    post,
    path = "/api/activities/{id}/record",
    params(("id" = String, Path, description = "Activity ID")),
    request_body = RecordActivityRequest,
    responses(
        (status = 201, description = "Completion recorded", body = RecordEnvelope),
        (status = 400, description = "Invalid request", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "activities"
)]
#[allow(dead_code)]
fn record_activity_doc() {}

#[utoipa::path(
    get,
    path = "/api/activities/{id}/records",
    params(
        ("id" = String, Path, description = "Activity ID"),
        ("limit" = Option<i64>, Query, description = "Maximum records (default 50)"),
    ),
    responses(
        (status = 200, description = "Records retrieved", body = RecordListEnvelope),
        (status = 400, description = "Invalid activity ID", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 404, description = "Activity not found", body = ErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "activities"
)]
#[allow(dead_code)]
fn get_activity_records_doc() {}

#[utoipa::path(
    get,
    path = "/api/activities/{id}/stats",
    params(("id" = String, Path, description = "Activity ID")),
    responses(
        (status = 200, description = "Stats retrieved", body = StatsEnvelope),
        (status = 400, description = "Invalid activity ID", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 404, description = "Activity not found", body = ErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "activities"
)]
#[allow(dead_code)]
fn get_activity_stats_doc() {}

#[utoipa::path(
    delete,
    path = "/api/activities/{id}/revert",
    params(("id" = String, Path, description = "Activity ID")),
    request_body = RevertCompletionRequest,
    responses(
        (status = 200, description = "Completion reverted", body = MessageEnvelope),
        (status = 400, description = "Invalid request", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "activities"
)]
#[allow(dead_code)]
fn revert_last_completion_doc() {}

pub fn domain_routes() -> DomainRoutes {
    DomainRoutes::new(Router::<AppState>::new(), protected_router()).with_openapi(openapi())
}
