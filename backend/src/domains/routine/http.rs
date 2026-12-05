//! Routine HTTP handlers, envelopes and OpenAPI fragment.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use utoipa::{OpenApi, ToSchema};

use crate::auth::AuthenticatedUser;
use crate::domains::activity::error_response;
use crate::middleware::Timezone;
use crate::server::{AppState, DomainRoutes};

use super::dto::{
    CreateRoutineRequest, RoutineActivityItem, RoutineResponse, UpdateRoutineRequest,
    create_request_is_valid, update_request_is_valid,
};
use super::service::RoutineService;

#[derive(Debug, Serialize, ToSchema)]
pub struct RoutineErrorResponse {
    pub error: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RoutineMessageEnvelope {
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RoutineEnvelope {
    pub message: String,
    pub data: RoutineResponse,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RoutineDataEnvelope {
    pub data: RoutineResponse,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RoutineListEnvelope {
    pub data: Vec<RoutineResponse>,
    pub count: u64,
}

fn parse_routine_id(raw: &str) -> Result<i64, Box<Response>> {
    raw.parse::<u32>().map(i64::from).map_err(|_| {
        Box::new(error_response(
            StatusCode::BAD_REQUEST,
            "Invalid routine ID",
        ))
    })
}

fn service(state: &AppState) -> RoutineService {
    RoutineService::new(state.db.clone(), Some(&state.mongo))
}

pub async fn create_routine(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Timezone(tz): Timezone,
    body: Bytes,
) -> Response {
    let Ok(req) = serde_json::from_slice::<CreateRoutineRequest>(&body) else {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    };
    if !create_request_is_valid(&req) {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    }

    match service(&state).create_routine(user.user_id, &req, tz).await {
        Ok(routine) => (
            StatusCode::CREATED,
            Json(RoutineEnvelope {
                message: "Routine created successfully".into(),
                data: routine,
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

pub async fn get_my_routines(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Timezone(tz): Timezone,
) -> Response {
    match service(&state).get_my_routines(user.user_id, tz).await {
        Ok(routines) => {
            let count = routines.len() as u64;
            (
                StatusCode::OK,
                Json(RoutineListEnvelope {
                    data: routines,
                    count,
                }),
            )
                .into_response()
        }
        Err(err) => error_response(StatusCode::INTERNAL_SERVER_ERROR, err.0),
    }
}

pub async fn get_routine(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Timezone(tz): Timezone,
    Path(id): Path<String>,
) -> Response {
    let routine_id = match parse_routine_id(&id) {
        Ok(id) => id,
        Err(response) => return *response,
    };

    match service(&state)
        .get_routine(user.user_id, routine_id, tz)
        .await
    {
        Ok(routine) => {
            (StatusCode::OK, Json(RoutineDataEnvelope { data: routine })).into_response()
        }
        Err(err) => error_response(StatusCode::NOT_FOUND, err.0),
    }
}

pub async fn update_routine(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Timezone(tz): Timezone,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let routine_id = match parse_routine_id(&id) {
        Ok(id) => id,
        Err(response) => return *response,
    };
    let Ok(req) = serde_json::from_slice::<UpdateRoutineRequest>(&body) else {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    };
    if !update_request_is_valid(&req) {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    }

    match service(&state)
        .update_routine(user.user_id, routine_id, &req, tz)
        .await
    {
        Ok(routine) => (
            StatusCode::OK,
            Json(RoutineEnvelope {
                message: "Routine updated successfully".into(),
                data: routine,
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

pub async fn delete_routine(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Response {
    let routine_id = match parse_routine_id(&id) {
        Ok(id) => id,
        Err(response) => return *response,
    };

    match service(&state)
        .delete_routine(user.user_id, routine_id)
        .await
    {
        Ok(()) => (
            StatusCode::OK,
            Json(RoutineMessageEnvelope {
                message: "Routine deleted successfully".into(),
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(
        create_routine_doc,
        get_my_routines_doc,
        get_routine_doc,
        update_routine_doc,
        delete_routine_doc,
    ),
    components(schemas(
        RoutineResponse,
        RoutineActivityItem,
        CreateRoutineRequest,
        UpdateRoutineRequest,
        RoutineErrorResponse,
        RoutineMessageEnvelope,
        RoutineEnvelope,
        RoutineDataEnvelope,
        RoutineListEnvelope,
    ))
)]
struct RoutineApi;

pub fn protected_router() -> Router<AppState> {
    Router::new()
        .route("/routines", post(create_routine))
        .route("/routines/me", get(get_my_routines))
        .route(
            "/routines/{id}",
            get(get_routine)
                .patch(update_routine)
                .delete(delete_routine),
        )
}

pub fn openapi() -> utoipa::openapi::OpenApi {
    RoutineApi::openapi()
}

#[utoipa::path(
    post,
    path = "/api/routines",
    request_body = CreateRoutineRequest,
    responses(
        (status = 201, description = "Routine created", body = RoutineEnvelope),
        (status = 400, description = "Invalid request", body = RoutineErrorResponse),
        (status = 401, description = "Unauthorized", body = RoutineErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "routines"
)]
#[allow(dead_code)]
fn create_routine_doc() {}

#[utoipa::path(
    get,
    path = "/api/routines/me",
    responses(
        (status = 200, description = "Current user's routines", body = RoutineListEnvelope),
        (status = 401, description = "Unauthorized", body = RoutineErrorResponse),
        (status = 500, description = "Server error", body = RoutineErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "routines"
)]
#[allow(dead_code)]
fn get_my_routines_doc() {}

#[utoipa::path(
    get,
    path = "/api/routines/{id}",
    params(("id" = String, Path, description = "Routine ID")),
    responses(
        (status = 200, description = "Routine detail", body = RoutineDataEnvelope),
        (status = 400, description = "Invalid routine ID", body = RoutineErrorResponse),
        (status = 401, description = "Unauthorized", body = RoutineErrorResponse),
        (status = 404, description = "Routine not found", body = RoutineErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "routines"
)]
#[allow(dead_code)]
fn get_routine_doc() {}

#[utoipa::path(
    patch,
    path = "/api/routines/{id}",
    params(("id" = String, Path, description = "Routine ID")),
    request_body = UpdateRoutineRequest,
    responses(
        (status = 200, description = "Routine updated", body = RoutineEnvelope),
        (status = 400, description = "Invalid request", body = RoutineErrorResponse),
        (status = 401, description = "Unauthorized", body = RoutineErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "routines"
)]
#[allow(dead_code)]
fn update_routine_doc() {}

#[utoipa::path(
    delete,
    path = "/api/routines/{id}",
    params(("id" = String, Path, description = "Routine ID")),
    responses(
        (status = 200, description = "Routine deleted", body = RoutineMessageEnvelope),
        (status = 400, description = "Invalid request", body = RoutineErrorResponse),
        (status = 401, description = "Unauthorized", body = RoutineErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "routines"
)]
#[allow(dead_code)]
fn delete_routine_doc() {}

pub fn domain_routes() -> DomainRoutes {
    DomainRoutes::new(Router::<AppState>::new(), protected_router()).with_openapi(openapi())
}
