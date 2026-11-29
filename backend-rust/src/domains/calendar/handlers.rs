//! HTTP handlers for `/api/calendar-events`, ported from
//! `backend/internal/domain/calendar/controller`.

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde_json::json;
use utoipa::OpenApi;

use crate::auth::AuthenticatedUser;
use crate::middleware::Timezone;
use crate::server::{AppState, DomainRoutes};

use super::dto::{
    CalendarEventEnvelope, CalendarEventListEnvelope, CalendarEventResponse,
    CalendarMessageEnvelope, CreateCalendarEventRequest, SCOPE_OCCURRENCE, SCOPE_SERIES,
    UpdateCalendarEventRequest,
};
use super::model::CalendarEventFilter;
use super::repository::CalendarEventRepository;
use super::service::CalendarService;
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
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

fn parse_body<T: DeserializeOwned>(body: Bytes) -> Result<T, ApiError> {
    serde_json::from_slice(&body).map_err(|_| ApiError::bad_request(INVALID_REQUEST))
}

fn service(state: &AppState) -> CalendarService {
    CalendarService::new(CalendarEventRepository::new(state.db.clone()))
}

fn validate_create(req: &CreateCalendarEventRequest) -> Result<(), ApiError> {
    let invalid = || ApiError::bad_request(INVALID_REQUEST);

    let title_len = req.title.chars().count();
    if title_len == 0 || title_len > 255 {
        return Err(invalid());
    }
    if req.description.chars().count() > 1000 {
        return Err(invalid());
    }
    let category_len = req.category.chars().count();
    if category_len == 0 || category_len > 100 {
        return Err(invalid());
    }
    if let Some(recurrence) = &req.recurrence
        && recurrence.rule.is_empty()
    {
        return Err(invalid());
    }
    Ok(())
}

fn validate_update(req: &UpdateCalendarEventRequest) -> Result<(), ApiError> {
    let invalid = || ApiError::bad_request(INVALID_REQUEST);

    if let Some(title) = &req.title {
        let len = title.chars().count();
        if len == 0 || len > 255 {
            return Err(invalid());
        }
    }
    if let Some(description) = &req.description
        && description.chars().count() > 1000
    {
        return Err(invalid());
    }
    if let Some(category) = &req.category {
        let len = category.chars().count();
        if len == 0 || len > 100 {
            return Err(invalid());
        }
    }
    if !matches!(req.scope.as_str(), "" | SCOPE_OCCURRENCE | SCOPE_SERIES) {
        return Err(invalid());
    }
    Ok(())
}

#[utoipa::path(
    post,
    path = "/api/calendar-events",
    tag = "calendar",
    request_body = CreateCalendarEventRequest,
    responses(
        (status = 201, description = "Calendar event created", body = CalendarEventEnvelope),
        (status = 400, description = "Invalid request or invalid recurrence", body = super::dto::CalendarErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::CalendarErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_event(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    timezone: Timezone,
    body: Bytes,
) -> Result<(StatusCode, Json<CalendarEventEnvelope>), ApiError> {
    let req: CreateCalendarEventRequest = parse_body(body)?;
    validate_create(&req)?;

    let event = service(&state)
        .create_event(user.user_id, &req, timezone.tz())
        .await
        .map_err(ApiError::bad_request)?;

    Ok((
        StatusCode::CREATED,
        Json(CalendarEventEnvelope {
            message: "Calendar event created successfully".to_string(),
            data: event,
        }),
    ))
}

#[utoipa::path(
    get,
    path = "/api/calendar-events",
    tag = "calendar",
    params(
        ("from" = Option<String>, Query, description = "RFC3339 range start (inclusive through end_at)"),
        ("to" = Option<String>, Query, description = "RFC3339 range end (exclusive through start_at)")
    ),
    responses(
        (status = 200, description = "Calendar events", body = CalendarEventListEnvelope),
        (status = 400, description = "Half range or unparsable bound", body = super::dto::CalendarErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::CalendarErrorResponse),
        (status = 500, description = "Database failure", body = super::dto::CalendarErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_events(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<CalendarEventListEnvelope>, ApiError> {
    let from_param = params.get("from").cloned().unwrap_or_default();
    let to_param = params.get("to").cloned().unwrap_or_default();

    if (from_param.is_empty()) != (to_param.is_empty()) {
        return Err(ApiError::bad_request(
            "from and to must be provided together",
        ));
    }

    let mut filter = CalendarEventFilter::default();
    if !from_param.is_empty() {
        let from = DateTime::parse_from_rfc3339(&from_param)
            .map_err(|_| ApiError::bad_request("Invalid from"))?
            .with_timezone(&Utc);
        let to = DateTime::parse_from_rfc3339(&to_param)
            .map_err(|_| ApiError::bad_request("Invalid to"))?
            .with_timezone(&Utc);
        filter.from = Some(from);
        filter.to = Some(to);
    }

    let events = service(&state)
        .get_events(user.user_id, &filter)
        .await
        .map_err(|message| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, message))?;

    Ok(Json(CalendarEventListEnvelope {
        message: "Calendar events retrieved successfully".to_string(),
        count: events.len() as i64,
        data: events,
    }))
}

#[utoipa::path(
    get,
    path = "/api/calendar-events/{id}",
    tag = "calendar",
    params(("id" = i64, Path, description = "Calendar event id")),
    responses(
        (status = 200, description = "Calendar event", body = CalendarEventEnvelope),
        (status = 400, description = "Invalid event id", body = super::dto::CalendarErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::CalendarErrorResponse),
        (status = 404, description = "Calendar event not found", body = super::dto::CalendarErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_event(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<CalendarEventEnvelope>, ApiError> {
    let event_id =
        parse_uint32(&id).ok_or_else(|| ApiError::bad_request("Invalid event ID"))? as i64;

    let event = service(&state)
        .get_event(user.user_id, event_id)
        .await
        .map_err(|message| ApiError::new(StatusCode::NOT_FOUND, message))?;

    Ok(Json(CalendarEventEnvelope {
        message: "Calendar event retrieved successfully".to_string(),
        data: event,
    }))
}

#[utoipa::path(
    put,
    path = "/api/calendar-events/{id}",
    tag = "calendar",
    params(("id" = i64, Path, description = "Calendar event id")),
    request_body = UpdateCalendarEventRequest,
    responses(
        (status = 200, description = "Calendar event updated", body = CalendarEventEnvelope),
        (status = 400, description = "Invalid request, invalid interval or not found", body = super::dto::CalendarErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::CalendarErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_event(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<CalendarEventEnvelope>, ApiError> {
    let event_id =
        parse_uint32(&id).ok_or_else(|| ApiError::bad_request("Invalid event ID"))? as i64;
    let req: UpdateCalendarEventRequest = parse_body(body)?;
    validate_update(&req)?;

    let event = service(&state)
        .update_event(user.user_id, event_id, &req)
        .await
        .map_err(ApiError::bad_request)?;

    Ok(Json(CalendarEventEnvelope {
        message: "Calendar event updated successfully".to_string(),
        data: event,
    }))
}

#[utoipa::path(
    delete,
    path = "/api/calendar-events/{id}",
    tag = "calendar",
    params(
        ("id" = i64, Path, description = "Calendar event id"),
        ("scope" = Option<String>, Query, description = "occurrence (default) or series")
    ),
    responses(
        (status = 200, description = "Calendar event deleted", body = CalendarMessageEnvelope),
        (status = 400, description = "Invalid id, scope or not found", body = super::dto::CalendarErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::CalendarErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn delete_event(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<CalendarMessageEnvelope>, ApiError> {
    let event_id =
        parse_uint32(&id).ok_or_else(|| ApiError::bad_request("Invalid event ID"))? as i64;

    let scope = params.get("scope").cloned().unwrap_or_default();
    if !matches!(scope.as_str(), "" | SCOPE_OCCURRENCE | SCOPE_SERIES) {
        return Err(ApiError::bad_request("Invalid scope"));
    }

    service(&state)
        .delete_event(user.user_id, event_id, &scope)
        .await
        .map_err(ApiError::bad_request)?;

    Ok(Json(CalendarMessageEnvelope {
        message: "Calendar event deleted successfully".to_string(),
    }))
}

#[derive(OpenApi)]
#[openapi(
    paths(create_event, get_events, get_event, update_event, delete_event),
    components(schemas(
        CreateCalendarEventRequest,
        UpdateCalendarEventRequest,
        super::dto::CalendarRecurrenceRequest,
        CalendarEventResponse,
        CalendarEventEnvelope,
        CalendarEventListEnvelope,
        CalendarMessageEnvelope,
        super::dto::CalendarErrorResponse
    )),
    tags((name = "calendar", description = "Calendar events and weekly recurrence"))
)]
pub struct CalendarApi;

/// Protected `/api/calendar-events` routes. JWT is applied once by the central
/// server.
pub fn routes() -> DomainRoutes {
    let protected = Router::<AppState>::new()
        .route("/calendar-events", post(create_event).get(get_events))
        .route(
            "/calendar-events/{id}",
            get(get_event).put(update_event).delete(delete_event),
        );

    DomainRoutes::new(Router::new(), protected).with_openapi(CalendarApi::openapi())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_request() -> CreateCalendarEventRequest {
        serde_json::from_value(json!({
            "title": "English class",
            "description": "B2 conversation",
            "category": "Study",
            "startAt": "2026-10-19T10:00:00Z",
            "endAt": "2026-10-19T12:00:00Z"
        }))
        .unwrap()
    }

    #[test]
    fn create_validation_matches_binding_rules() {
        assert!(validate_create(&create_request()).is_ok());

        let mut req = create_request();
        req.title = String::new();
        assert!(validate_create(&req).is_err());

        let mut req = create_request();
        req.category = "x".repeat(101);
        assert!(validate_create(&req).is_err());

        let mut req = create_request();
        req.description = "x".repeat(1001);
        assert!(validate_create(&req).is_err());
    }

    #[test]
    fn update_validation_matches_binding_rules() {
        assert!(validate_update(&UpdateCalendarEventRequest::default()).is_ok());

        let req = UpdateCalendarEventRequest {
            scope: "everything".into(),
            ..Default::default()
        };
        assert!(validate_update(&req).is_err());

        let req = UpdateCalendarEventRequest {
            title: Some(String::new()),
            ..Default::default()
        };
        assert!(validate_update(&req).is_err());
    }

    #[test]
    fn malformed_json_maps_to_invalid_request() {
        let error =
            parse_body::<CreateCalendarEventRequest>(Bytes::from_static(b"not json")).unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_REQUEST);
        assert_eq!(error.message, INVALID_REQUEST);
    }

    #[test]
    fn id_parsing_matches_parse_uint_32() {
        assert_eq!(parse_uint32("42"), Some(42));
        assert_eq!(parse_uint32("4294967295"), Some(u32::MAX));
        assert_eq!(parse_uint32("4294967296"), None);
        assert_eq!(parse_uint32("abc"), None);
        assert_eq!(parse_uint32("-1"), None);
        assert_eq!(parse_uint32(""), None);
    }
}
