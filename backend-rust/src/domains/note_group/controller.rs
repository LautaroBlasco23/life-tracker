//! Note-group HTTP handlers.
//!
//! Mirrors `backend/internal/domain/note-group/controller/note_group_controller.go`.
//! Group IDs are parsed with `ParseUint(..., 10, 32)` semantics, missing or
//! foreign groups return 404, and reorder failures are generic 500s (Go does
//! not map a not-found error on that route).

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;

use crate::auth::AuthenticatedUser;
use crate::server::AppState;

use super::dto::{
    CreateNoteGroupRequest, NoteGroupListResponse, NoteGroupMessageResponse, NoteGroupResponse,
    NoteGroupResponseEnvelope, ReorderNoteGroupsRequest, UpdateNoteGroupRequest,
};
use super::service::{NoteGroupError, NoteGroupService};

/// `strconv.ParseUint(raw, 10, 32)` semantics: decimal digits only, no sign,
/// no whitespace, must fit in `u32`.
fn parse_entity_id(raw: &str) -> Option<i64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u32>().ok().map(i64::from)
}

fn message_response(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(NoteGroupMessageResponse {
            message: message.into(),
        }),
    )
        .into_response()
}

fn data_response(status: StatusCode, message: &str, data: NoteGroupResponse) -> Response {
    (
        status,
        Json(NoteGroupResponseEnvelope {
            message: message.to_string(),
            data,
        }),
    )
        .into_response()
}

fn domain_error(err: NoteGroupError, fallback: &'static str) -> Response {
    match err {
        NoteGroupError::NotFound => message_response(StatusCode::NOT_FOUND, "Note group not found"),
        NoteGroupError::Database(err) => {
            error!(error = %err, "note group database operation failed");
            message_response(StatusCode::INTERNAL_SERVER_ERROR, fallback)
        }
    }
}

#[utoipa::path(
    post,
    path = "/api/note-groups",
    tag = "note-groups",
    security(("bearer_auth" = [])),
    request_body = CreateNoteGroupRequest,
    responses(
        (status = 201, description = "Group created", body = NoteGroupResponseEnvelope),
        (status = 400, description = "Invalid request", body = NoteGroupMessageResponse),
        (status = 500, description = "Server error", body = NoteGroupMessageResponse),
    )
)]
pub async fn create_note_group(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Result<Json<CreateNoteGroupRequest>, JsonRejection>,
) -> Response {
    let Json(req) = match body {
        Ok(body) => body,
        Err(rejection) => return message_response(StatusCode::BAD_REQUEST, rejection.body_text()),
    };
    if let Err(message) = req.validate() {
        return message_response(StatusCode::BAD_REQUEST, message);
    }

    match NoteGroupService::new(state.db.clone())
        .create(user.user_id, &req)
        .await
    {
        Ok(group) => data_response(
            StatusCode::CREATED,
            "Note group created successfully",
            group,
        ),
        Err(err) => domain_error(err, "Failed to create note group"),
    }
}

#[utoipa::path(
    get,
    path = "/api/note-groups",
    tag = "note-groups",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Groups retrieved", body = NoteGroupListResponse),
        (status = 500, description = "Server error", body = NoteGroupMessageResponse),
    )
)]
pub async fn get_note_groups(State(state): State<AppState>, user: AuthenticatedUser) -> Response {
    match NoteGroupService::new(state.db.clone())
        .list(user.user_id)
        .await
    {
        Ok(groups) => {
            let count = groups.len();
            (
                StatusCode::OK,
                Json(NoteGroupListResponse {
                    message: "Note groups retrieved successfully".to_string(),
                    data: groups,
                    count,
                }),
            )
                .into_response()
        }
        Err(err) => domain_error(err, "Failed to fetch note groups"),
    }
}

#[utoipa::path(
    get,
    path = "/api/note-groups/{id}",
    tag = "note-groups",
    security(("bearer_auth" = [])),
    params(("id" = String, Path, description = "Note group ID")),
    responses(
        (status = 200, description = "Group retrieved", body = NoteGroupResponseEnvelope),
        (status = 400, description = "Invalid note group ID", body = NoteGroupMessageResponse),
        (status = 404, description = "Note group not found", body = NoteGroupMessageResponse),
        (status = 500, description = "Server error", body = NoteGroupMessageResponse),
    )
)]
pub async fn get_note_group(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(raw_id): Path<String>,
) -> Response {
    let Some(id) = parse_entity_id(&raw_id) else {
        return message_response(StatusCode::BAD_REQUEST, "Invalid note group ID");
    };

    match NoteGroupService::new(state.db.clone())
        .get(id, user.user_id)
        .await
    {
        Ok(group) => data_response(StatusCode::OK, "Note group retrieved successfully", group),
        Err(err) => domain_error(err, "Failed to fetch note group"),
    }
}

#[utoipa::path(
    put,
    path = "/api/note-groups/{id}",
    tag = "note-groups",
    security(("bearer_auth" = [])),
    params(("id" = String, Path, description = "Note group ID")),
    request_body = UpdateNoteGroupRequest,
    responses(
        (status = 200, description = "Group updated", body = NoteGroupResponseEnvelope),
        (status = 400, description = "Invalid note group ID or body", body = NoteGroupMessageResponse),
        (status = 404, description = "Note group not found", body = NoteGroupMessageResponse),
        (status = 500, description = "Server error", body = NoteGroupMessageResponse),
    )
)]
pub async fn update_note_group(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(raw_id): Path<String>,
    body: Result<Json<UpdateNoteGroupRequest>, JsonRejection>,
) -> Response {
    let Some(id) = parse_entity_id(&raw_id) else {
        return message_response(StatusCode::BAD_REQUEST, "Invalid note group ID");
    };
    let Json(req) = match body {
        Ok(body) => body,
        Err(rejection) => return message_response(StatusCode::BAD_REQUEST, rejection.body_text()),
    };
    if let Err(message) = req.validate() {
        return message_response(StatusCode::BAD_REQUEST, message);
    }

    match NoteGroupService::new(state.db.clone())
        .update(id, user.user_id, &req)
        .await
    {
        Ok(group) => data_response(StatusCode::OK, "Note group updated successfully", group),
        Err(err) => domain_error(err, "Failed to update note group"),
    }
}

#[utoipa::path(
    post,
    path = "/api/note-groups/reorder",
    tag = "note-groups",
    security(("bearer_auth" = [])),
    request_body = ReorderNoteGroupsRequest,
    responses(
        (status = 200, description = "Groups reordered", body = NoteGroupMessageResponse),
        (status = 400, description = "Invalid payload", body = NoteGroupMessageResponse),
        (status = 500, description = "Server error", body = NoteGroupMessageResponse),
    )
)]
pub async fn reorder_note_groups(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Result<Json<ReorderNoteGroupsRequest>, JsonRejection>,
) -> Response {
    let Json(req) = match body {
        Ok(body) => body,
        Err(rejection) => return message_response(StatusCode::BAD_REQUEST, rejection.body_text()),
    };
    if let Err(message) = req.validate() {
        return message_response(StatusCode::BAD_REQUEST, message);
    }

    match NoteGroupService::new(state.db.clone())
        .reorder(user.user_id, &req.items)
        .await
    {
        Ok(()) => message_response(StatusCode::OK, "Note groups reordered successfully"),
        Err(err) => domain_error(err, "Failed to reorder note groups"),
    }
}

#[utoipa::path(
    delete,
    path = "/api/note-groups/{id}",
    tag = "note-groups",
    security(("bearer_auth" = [])),
    params(("id" = String, Path, description = "Note group ID")),
    responses(
        (status = 200, description = "Group deleted, notes unassigned", body = NoteGroupMessageResponse),
        (status = 400, description = "Invalid note group ID", body = NoteGroupMessageResponse),
        (status = 404, description = "Note group not found", body = NoteGroupMessageResponse),
        (status = 500, description = "Server error", body = NoteGroupMessageResponse),
    )
)]
pub async fn delete_note_group(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(raw_id): Path<String>,
) -> Response {
    let Some(id) = parse_entity_id(&raw_id) else {
        return message_response(StatusCode::BAD_REQUEST, "Invalid note group ID");
    };

    match NoteGroupService::new(state.db.clone())
        .delete(id, user.user_id)
        .await
    {
        Ok(()) => message_response(StatusCode::OK, "Note group deleted successfully"),
        Err(err) => domain_error(err, "Failed to delete note group"),
    }
}
