//! HTTP handlers for `/api/time-records`, ported from
//! `backend/internal/domain/time/controller`.

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{NaiveDate, Utc};
use serde::de::DeserializeOwned;
use serde_json::json;
use utoipa::OpenApi;

use crate::auth::AuthenticatedUser;
use crate::middleware::Timezone;
use crate::server::{AppState, DomainRoutes};

use super::dto::{
    CreateTimeRecordRequest, TimeMessageEnvelope, TimeRecordEnvelope, TimeRecordFilter,
    TimeRecordListEnvelope, TimeRecordResponse, TimeStatsEnvelope, TimeStatsResponse,
    UpdateTimeRecordRequest,
};
use super::repository::TimeRecordRepository;
use super::service::TimeService;
use super::support::parse_uint32;

const INVALID_REQUEST: &str = "Invalid request";

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

fn parse_body<T: DeserializeOwned>(body: Bytes) -> Result<T, ApiError> {
    serde_json::from_slice(&body).map_err(|_| ApiError::bad_request(INVALID_REQUEST))
}

fn service(state: &AppState) -> TimeService {
    TimeService::new(TimeRecordRepository::new(state.db.clone()))
}

fn validate_create(req: &CreateTimeRecordRequest) -> Result<(), ApiError> {
    let invalid = || ApiError::bad_request(INVALID_REQUEST);

    let category_len = req.category.chars().count();
    if category_len == 0 || category_len > 100 {
        return Err(invalid());
    }
    // Go marks the description required, so an empty string is rejected too.
    let description_len = req.description.chars().count();
    if description_len == 0 || description_len > 1000 {
        return Err(invalid());
    }
    if req.duration_minutes < 1 {
        return Err(invalid());
    }
    Ok(())
}

fn validate_update(req: &UpdateTimeRecordRequest) -> Result<(), ApiError> {
    let invalid = || ApiError::bad_request(INVALID_REQUEST);

    if let Some(category) = &req.category {
        let len = category.chars().count();
        if len == 0 || len > 100 {
            return Err(invalid());
        }
    }
    if let Some(description) = &req.description
        && description.chars().count() > 1000
    {
        return Err(invalid());
    }
    if let Some(duration) = req.duration_minutes
        && duration < 1
    {
        return Err(invalid());
    }
    Ok(())
}

#[utoipa::path(
    post,
    path = "/api/time-records",
    tag = "time",
    request_body = CreateTimeRecordRequest,
    responses(
        (status = 201, description = "Time record created", body = TimeRecordEnvelope),
        (status = 400, description = "Invalid request", body = super::dto::TimeErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::TimeErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_record(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Bytes,
) -> Result<(StatusCode, Json<TimeRecordEnvelope>), ApiError> {
    let req: CreateTimeRecordRequest = parse_body(body)?;
    validate_create(&req)?;

    let record = service(&state)
        .create_record(user.user_id, &req)
        .await
        .map_err(ApiError::bad_request)?;

    Ok((
        StatusCode::CREATED,
        Json(TimeRecordEnvelope {
            message: "Time record created successfully".to_string(),
            data: record,
        }),
    ))
}

#[utoipa::path(
    get,
    path = "/api/time-records",
    tag = "time",
    params(
        ("category" = Option<String>, Query, description = "Exact category filter"),
        ("month" = Option<i32>, Query, description = "Month 1-12 (invalid values are ignored)"),
        ("year" = Option<i32>, Query, description = "Year 2000-2100 (invalid values are ignored)"),
        ("start_date" = Option<String>, Query, description = "YYYY-MM-DD (invalid values are ignored)"),
        ("end_date" = Option<String>, Query, description = "YYYY-MM-DD (invalid values are ignored)")
    ),
    responses(
        (status = 200, description = "Time records", body = TimeRecordListEnvelope),
        (status = 401, description = "Missing or invalid token", body = super::dto::TimeErrorResponse),
        (status = 500, description = "Database failure", body = super::dto::TimeErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_records(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    timezone: Timezone,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<TimeRecordListEnvelope>, ApiError> {
    let filter = parse_filter(&params);
    let records = service(&state)
        .get_records(user.user_id, &filter, timezone.tz(), Utc::now())
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(TimeRecordListEnvelope {
        message: "Time records retrieved successfully".to_string(),
        count: records.len() as i64,
        data: records,
    }))
}

/// Parse the optional filters exactly like the controller: invalid month,
/// year or date values are ignored instead of rejecting the request.
fn parse_filter(params: &HashMap<String, String>) -> TimeRecordFilter {
    let mut filter = TimeRecordFilter {
        category: params.get("category").cloned().unwrap_or_default(),
        ..TimeRecordFilter::default()
    };

    if let Some(month) = params.get("month").and_then(|raw| raw.parse::<i32>().ok())
        && (1..=12).contains(&month)
    {
        filter.month = Some(month);
    }

    if let Some(year) = params.get("year").and_then(|raw| raw.parse::<i32>().ok())
        && (2000..=2100).contains(&year)
    {
        filter.year = Some(year);
    }

    if let Some(raw) = params.get("start_date")
        && let Ok(date) = NaiveDate::parse_from_str(raw, "%Y-%m-%d")
    {
        filter.start_date = Some(date);
    }

    if let Some(raw) = params.get("end_date")
        && let Ok(date) = NaiveDate::parse_from_str(raw, "%Y-%m-%d")
    {
        filter.end_date = Some(date);
    }

    filter
}

#[utoipa::path(
    get,
    path = "/api/time-records/stats",
    tag = "time",
    responses(
        (status = 200, description = "Aggregated statistics", body = TimeStatsEnvelope),
        (status = 401, description = "Missing or invalid token", body = super::dto::TimeErrorResponse),
        (status = 500, description = "Database failure", body = super::dto::TimeErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_stats(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<TimeStatsEnvelope>, ApiError> {
    let stats = service(&state)
        .get_stats(user.user_id)
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(TimeStatsEnvelope {
        message: "Time stats retrieved successfully".to_string(),
        data: stats,
    }))
}

#[utoipa::path(
    get,
    path = "/api/time-records/{id}",
    tag = "time",
    params(("id" = i64, Path, description = "Time record id")),
    responses(
        (status = 200, description = "Time record", body = TimeRecordEnvelope),
        (status = 400, description = "Invalid record id", body = super::dto::TimeErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::TimeErrorResponse),
        (status = 404, description = "Time record not found", body = super::dto::TimeErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_record(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<TimeRecordEnvelope>, ApiError> {
    let record_id =
        parse_uint32(&id).ok_or_else(|| ApiError::bad_request("Invalid record ID"))? as i64;

    let record = service(&state)
        .get_record(user.user_id, record_id)
        .await
        .map_err(|message| ApiError::new(StatusCode::NOT_FOUND, message))?;

    Ok(Json(TimeRecordEnvelope {
        message: "Time record retrieved successfully".to_string(),
        data: record,
    }))
}

#[utoipa::path(
    put,
    path = "/api/time-records/{id}",
    tag = "time",
    params(("id" = i64, Path, description = "Time record id")),
    request_body = UpdateTimeRecordRequest,
    responses(
        (status = 200, description = "Time record updated", body = TimeRecordEnvelope),
        (status = 400, description = "Invalid request or not found", body = super::dto::TimeErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::TimeErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_record(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<TimeRecordEnvelope>, ApiError> {
    let record_id =
        parse_uint32(&id).ok_or_else(|| ApiError::bad_request("Invalid record ID"))? as i64;
    let req: UpdateTimeRecordRequest = parse_body(body)?;
    validate_update(&req)?;

    let record = service(&state)
        .update_record(user.user_id, record_id, &req)
        .await
        .map_err(ApiError::bad_request)?;

    Ok(Json(TimeRecordEnvelope {
        message: "Time record updated successfully".to_string(),
        data: record,
    }))
}

#[utoipa::path(
    delete,
    path = "/api/time-records/{id}",
    tag = "time",
    params(("id" = i64, Path, description = "Time record id")),
    responses(
        (status = 200, description = "Time record deleted", body = TimeMessageEnvelope),
        (status = 400, description = "Invalid id or not found", body = super::dto::TimeErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::TimeErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn delete_record(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<TimeMessageEnvelope>, ApiError> {
    let record_id =
        parse_uint32(&id).ok_or_else(|| ApiError::bad_request("Invalid record ID"))? as i64;

    service(&state)
        .delete_record(user.user_id, record_id)
        .await
        .map_err(ApiError::bad_request)?;

    Ok(Json(TimeMessageEnvelope {
        message: "Time record deleted successfully".to_string(),
    }))
}

#[derive(OpenApi)]
#[openapi(
    paths(
        create_record,
        get_records,
        get_stats,
        get_record,
        update_record,
        delete_record
    ),
    components(schemas(
        CreateTimeRecordRequest,
        UpdateTimeRecordRequest,
        TimeRecordResponse,
        TimeStatsResponse,
        TimeRecordEnvelope,
        TimeRecordListEnvelope,
        TimeStatsEnvelope,
        TimeMessageEnvelope,
        super::dto::TimeErrorResponse
    )),
    tags((name = "time", description = "Time tracking records and statistics"))
)]
pub struct TimeApi;

/// Protected `/api/time-records` routes. `/stats` is registered as a literal
/// path and therefore wins over `/{id}` in axum's matcher.
pub fn routes() -> DomainRoutes {
    let protected = Router::<AppState>::new()
        .route("/time-records", post(create_record).get(get_records))
        .route("/time-records/stats", get(get_stats))
        .route(
            "/time-records/{id}",
            get(get_record).put(update_record).delete(delete_record),
        );

    DomainRoutes::new(Router::new(), protected).with_openapi(TimeApi::openapi())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect()
    }

    #[test]
    fn create_validation_matches_binding_rules() {
        let valid = CreateTimeRecordRequest {
            category: "Work".into(),
            description: "Completed docs".into(),
            duration_minutes: 120,
        };
        assert!(validate_create(&valid).is_ok());

        let mut req = valid.clone();
        req.category = String::new();
        assert!(validate_create(&req).is_err());

        let mut req = valid.clone();
        req.description = String::new();
        assert!(validate_create(&req).is_err());

        let mut req = valid.clone();
        req.duration_minutes = 0;
        assert!(validate_create(&req).is_err());

        let mut req = valid;
        req.category = "x".repeat(101);
        assert!(validate_create(&req).is_err());
    }

    #[test]
    fn update_validation_matches_binding_rules() {
        assert!(validate_update(&UpdateTimeRecordRequest::default()).is_ok());
        assert!(
            validate_update(&UpdateTimeRecordRequest {
                duration_minutes: Some(0),
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            validate_update(&UpdateTimeRecordRequest {
                category: Some(String::new()),
                ..Default::default()
            })
            .is_err()
        );
    }

    #[test]
    fn invalid_month_year_and_dates_are_ignored() {
        let filter = parse_filter(&params(&[
            ("month", "13"),
            ("year", "1800"),
            ("start_date", "not-a-date"),
            ("end_date", "2024-02-30"),
        ]));
        assert!(filter.month.is_none());
        assert!(filter.year.is_none());
        assert!(filter.start_date.is_none());
        assert!(filter.end_date.is_none());
    }

    #[test]
    fn valid_filters_are_parsed() {
        let filter = parse_filter(&params(&[
            ("category", "Work"),
            ("month", "1"),
            ("year", "2024"),
            ("start_date", "2024-03-01"),
            ("end_date", "2024-03-31"),
        ]));
        assert_eq!(filter.category, "Work");
        assert_eq!(filter.month, Some(1));
        assert_eq!(filter.year, Some(2024));
        assert_eq!(
            filter.start_date,
            Some(NaiveDate::from_ymd_opt(2024, 3, 1).unwrap())
        );
        assert_eq!(
            filter.end_date,
            Some(NaiveDate::from_ymd_opt(2024, 3, 31).unwrap())
        );
    }

    #[test]
    fn id_parsing_matches_parse_uint_32() {
        assert_eq!(parse_uint32("7"), Some(7));
        assert_eq!(parse_uint32("abc"), None);
        assert_eq!(parse_uint32("-7"), None);
        assert_eq!(parse_uint32(""), None);
    }
}
