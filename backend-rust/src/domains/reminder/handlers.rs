//! HTTP handlers for `/api/reminders`, ported from
//! `backend/internal/domain/reminder/controller`.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use serde::de::DeserializeOwned;
use serde_json::json;
use utoipa::OpenApi;

use crate::auth::AuthenticatedUser;
use crate::server::{AppState, DomainRoutes};

use super::dto::{
    CreateReminderRequest, ReminderEnvelope, ReminderListEnvelope, ReminderMessageEnvelope,
    UpdateReminderRequest,
};
use super::repository::ReminderRepository;
use super::service::{ReminderService, is_valid_privacy_status};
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

fn service(state: &AppState) -> ReminderService {
    ReminderService::new(ReminderRepository::new(state.db.clone()))
}

fn parse_id(raw: &str) -> Result<i64, ApiError> {
    parse_uint32(raw)
        .map(i64::from)
        .ok_or_else(|| ApiError::bad_request("Invalid reminder ID"))
}

fn validate_create(req: &CreateReminderRequest) -> Result<(), ApiError> {
    let invalid = || ApiError::bad_request(INVALID_REQUEST);

    let title_len = req.title.chars().count();
    if title_len == 0 || title_len > 255 {
        return Err(invalid());
    }
    if req.description.chars().count() > 1000 {
        return Err(invalid());
    }
    if let Some(status) = req.privacy_status.as_deref()
        && !status.is_empty()
        && !is_valid_privacy_status(status)
    {
        return Err(invalid());
    }
    Ok(())
}

fn validate_update(req: &UpdateReminderRequest) -> Result<(), ApiError> {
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
    if let Some(status) = req.privacy_status.as_deref()
        && !status.is_empty()
        && !is_valid_privacy_status(status)
    {
        return Err(invalid());
    }
    Ok(())
}

#[utoipa::path(
    post,
    path = "/api/reminders",
    tag = "reminders",
    request_body = CreateReminderRequest,
    responses(
        (status = 201, description = "Reminder created", body = ReminderEnvelope),
        (status = 400, description = "Invalid request or invalid active window", body = super::dto::ReminderErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::ReminderErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_reminder(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Bytes,
) -> Result<(StatusCode, Json<ReminderEnvelope>), ApiError> {
    let req: CreateReminderRequest = parse_body(body)?;
    validate_create(&req)?;

    let reminder = service(&state)
        .create_reminder(user.user_id, &req, Utc::now())
        .await
        .map_err(ApiError::bad_request)?;

    Ok((
        StatusCode::CREATED,
        Json(ReminderEnvelope {
            message: "Reminder created successfully".to_string(),
            data: reminder,
        }),
    ))
}

#[utoipa::path(
    get,
    path = "/api/reminders",
    tag = "reminders",
    responses(
        (status = 200, description = "Owned reminders", body = ReminderListEnvelope),
        (status = 401, description = "Missing or invalid token", body = super::dto::ReminderErrorResponse),
        (status = 500, description = "Database failure", body = super::dto::ReminderErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_user_reminders(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<ReminderListEnvelope>, ApiError> {
    let reminders = service(&state)
        .get_user_reminders(user.user_id)
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(ReminderListEnvelope {
        message: "Reminders retrieved successfully".to_string(),
        count: reminders.len() as i64,
        data: reminders,
    }))
}

#[utoipa::path(
    get,
    path = "/api/reminders/{id}",
    tag = "reminders",
    params(("id" = i64, Path, description = "Reminder id")),
    responses(
        (status = 200, description = "Reminder", body = ReminderEnvelope),
        (status = 400, description = "Invalid reminder id", body = super::dto::ReminderErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::ReminderErrorResponse),
        (status = 404, description = "Reminder not found", body = super::dto::ReminderErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_reminder(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<ReminderEnvelope>, ApiError> {
    let reminder_id = parse_id(&id)?;

    let reminder = service(&state)
        .get_reminder(user.user_id, reminder_id)
        .await
        .map_err(|message| ApiError::new(StatusCode::NOT_FOUND, message))?;

    Ok(Json(ReminderEnvelope {
        message: "Reminder retrieved successfully".to_string(),
        data: reminder,
    }))
}

#[utoipa::path(
    put,
    path = "/api/reminders/{id}",
    tag = "reminders",
    params(("id" = i64, Path, description = "Reminder id")),
    request_body = UpdateReminderRequest,
    responses(
        (status = 200, description = "Reminder updated", body = ReminderEnvelope),
        (status = 400, description = "Invalid request, window or not found", body = super::dto::ReminderErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::ReminderErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_reminder(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<ReminderEnvelope>, ApiError> {
    let reminder_id = parse_id(&id)?;
    let req: UpdateReminderRequest = parse_body(body)?;
    validate_update(&req)?;

    let reminder = service(&state)
        .update_reminder(user.user_id, reminder_id, &req, Utc::now())
        .await
        .map_err(ApiError::bad_request)?;

    Ok(Json(ReminderEnvelope {
        message: "Reminder updated successfully".to_string(),
        data: reminder,
    }))
}

#[utoipa::path(
    delete,
    path = "/api/reminders/{id}",
    tag = "reminders",
    params(("id" = i64, Path, description = "Reminder id")),
    responses(
        (status = 200, description = "Reminder deleted", body = ReminderMessageEnvelope),
        (status = 400, description = "Invalid id or not found", body = super::dto::ReminderErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::ReminderErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn delete_reminder(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<ReminderMessageEnvelope>, ApiError> {
    let reminder_id = parse_id(&id)?;

    service(&state)
        .delete_reminder(user.user_id, reminder_id)
        .await
        .map_err(ApiError::bad_request)?;

    Ok(Json(ReminderMessageEnvelope {
        message: "Reminder deleted successfully".to_string(),
    }))
}

#[utoipa::path(
    post,
    path = "/api/reminders/{id}/complete",
    tag = "reminders",
    params(("id" = i64, Path, description = "Reminder id")),
    responses(
        (status = 200, description = "Reminder completed", body = ReminderEnvelope),
        (status = 400, description = "Invalid id, locked, already completed or not found", body = super::dto::ReminderErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::ReminderErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn complete_reminder(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<ReminderEnvelope>, ApiError> {
    let reminder_id = parse_id(&id)?;

    let reminder = service(&state)
        .complete_reminder(user.user_id, reminder_id, Utc::now())
        .await
        .map_err(ApiError::bad_request)?;

    Ok(Json(ReminderEnvelope {
        message: "Reminder completed successfully".to_string(),
        data: reminder,
    }))
}

#[utoipa::path(
    delete,
    path = "/api/reminders/{id}/complete",
    tag = "reminders",
    params(("id" = i64, Path, description = "Reminder id")),
    responses(
        (status = 200, description = "Completion reverted", body = ReminderMessageEnvelope),
        (status = 400, description = "Invalid id, nothing to revert or not found", body = super::dto::ReminderErrorResponse),
        (status = 401, description = "Missing or invalid token", body = super::dto::ReminderErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn revert_completion(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<ReminderMessageEnvelope>, ApiError> {
    let reminder_id = parse_id(&id)?;

    service(&state)
        .revert_completion(user.user_id, reminder_id)
        .await
        .map_err(ApiError::bad_request)?;

    Ok(Json(ReminderMessageEnvelope {
        message: "Reminder completion reverted successfully".to_string(),
    }))
}

#[derive(OpenApi)]
#[openapi(
    paths(
        create_reminder,
        get_user_reminders,
        get_reminder,
        update_reminder,
        delete_reminder,
        complete_reminder,
        revert_completion
    ),
    components(schemas(
        CreateReminderRequest,
        UpdateReminderRequest,
        super::dto::ReminderResponse,
        ReminderEnvelope,
        ReminderListEnvelope,
        ReminderMessageEnvelope,
        super::dto::ReminderErrorResponse
    )),
    tags((name = "reminders", description = "One-time reminders and completion"))
)]
pub struct ReminderApi;

/// Protected `/api/reminders` routes. JWT is applied once by the central
/// server.
pub fn routes() -> DomainRoutes {
    let protected = Router::<AppState>::new()
        .route("/reminders", post(create_reminder).get(get_user_reminders))
        .route(
            "/reminders/{id}",
            get(get_reminder)
                .put(update_reminder)
                .delete(delete_reminder),
        )
        .route(
            "/reminders/{id}/complete",
            post(complete_reminder).delete(revert_completion),
        );

    DomainRoutes::new(Router::new(), protected).with_openapi(ReminderApi::openapi())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_request() -> CreateReminderRequest {
        serde_json::from_value(json!({
            "title": "Buy groceries",
            "dueAt": "2026-10-21T10:00:00Z"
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
        req.privacy_status = Some("secret".into());
        assert!(validate_create(&req).is_err());

        let mut req = create_request();
        req.description = "x".repeat(1001);
        assert!(validate_create(&req).is_err());
    }

    #[test]
    fn update_validation_matches_binding_rules() {
        assert!(validate_update(&UpdateReminderRequest::default()).is_ok());
        assert!(
            validate_update(&UpdateReminderRequest {
                privacy_status: Some("secret".into()),
                ..Default::default()
            })
            .is_err()
        );
    }

    #[test]
    fn id_parsing_matches_parse_uint_32() {
        assert_eq!(parse_id("1").unwrap(), 1);
        assert_eq!(parse_id("4294967295").unwrap(), 4_294_967_295);
        assert!(parse_id("4294967296").is_err());
        assert!(parse_id("abc").is_err());
        assert!(parse_id("-1").is_err());
    }
}
