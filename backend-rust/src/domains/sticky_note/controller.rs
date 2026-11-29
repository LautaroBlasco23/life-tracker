//! Sticky-note HTTP handlers.
//!
//! Mirrors `backend/internal/domain/sticky-note/controller/sticky_note_controller.go`.

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;

use crate::auth::AuthenticatedUser;
use crate::server::AppState;

use super::dto::{
    CreateStickyNoteRequest, StickyNoteListResponse, StickyNoteMessageResponse, StickyNoteResponse,
    StickyNoteResponseEnvelope, UpdateStickyNoteRequest,
};
use super::service::{StickyNoteError, StickyNoteService};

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
        Json(StickyNoteMessageResponse {
            message: message.into(),
        }),
    )
        .into_response()
}

fn data_response(status: StatusCode, message: &str, data: StickyNoteResponse) -> Response {
    (
        status,
        Json(StickyNoteResponseEnvelope {
            message: message.to_string(),
            data,
        }),
    )
        .into_response()
}

fn domain_error(err: StickyNoteError, fallback: &'static str) -> Response {
    match err {
        StickyNoteError::NotFound => {
            message_response(StatusCode::NOT_FOUND, "Sticky note not found")
        }
        StickyNoteError::Database(err) => {
            error!(error = %err, "sticky note database operation failed");
            message_response(StatusCode::INTERNAL_SERVER_ERROR, fallback)
        }
    }
}

#[utoipa::path(
    post,
    path = "/api/sticky-notes",
    tag = "sticky-notes",
    security(("bearer_auth" = [])),
    request_body = CreateStickyNoteRequest,
    responses(
        (status = 201, description = "Sticky note created", body = StickyNoteResponseEnvelope),
        (status = 400, description = "Invalid request", body = StickyNoteMessageResponse),
        (status = 500, description = "Server error", body = StickyNoteMessageResponse),
    )
)]
pub async fn create_sticky_note(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Result<Json<CreateStickyNoteRequest>, JsonRejection>,
) -> Response {
    let Json(req) = match body {
        Ok(body) => body,
        Err(rejection) => return message_response(StatusCode::BAD_REQUEST, rejection.body_text()),
    };
    if let Err(message) = req.validate() {
        return message_response(StatusCode::BAD_REQUEST, message);
    }

    match StickyNoteService::new(state.db.clone(), state.metrics.clone())
        .create(user.user_id, &req)
        .await
    {
        Ok(note) => data_response(
            StatusCode::CREATED,
            "Sticky note created successfully",
            note,
        ),
        Err(err) => domain_error(err, "Failed to create sticky note"),
    }
}

#[utoipa::path(
    get,
    path = "/api/sticky-notes",
    tag = "sticky-notes",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Sticky notes retrieved", body = StickyNoteListResponse),
        (status = 500, description = "Server error", body = StickyNoteMessageResponse),
    )
)]
pub async fn get_sticky_notes(State(state): State<AppState>, user: AuthenticatedUser) -> Response {
    match StickyNoteService::new(state.db.clone(), state.metrics.clone())
        .list(user.user_id)
        .await
    {
        Ok(notes) => {
            let count = notes.len();
            (
                StatusCode::OK,
                Json(StickyNoteListResponse {
                    message: "Sticky notes retrieved successfully".to_string(),
                    data: notes,
                    count,
                }),
            )
                .into_response()
        }
        Err(err) => domain_error(err, "Failed to fetch sticky notes"),
    }
}

#[utoipa::path(
    get,
    path = "/api/sticky-notes/{id}",
    tag = "sticky-notes",
    security(("bearer_auth" = [])),
    params(("id" = String, Path, description = "Sticky note ID")),
    responses(
        (status = 200, description = "Sticky note retrieved", body = StickyNoteResponseEnvelope),
        (status = 400, description = "Invalid sticky note ID", body = StickyNoteMessageResponse),
        (status = 404, description = "Sticky note not found", body = StickyNoteMessageResponse),
        (status = 500, description = "Server error", body = StickyNoteMessageResponse),
    )
)]
pub async fn get_sticky_note(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(raw_id): Path<String>,
) -> Response {
    let Some(id) = parse_entity_id(&raw_id) else {
        return message_response(StatusCode::BAD_REQUEST, "Invalid sticky note ID");
    };

    match StickyNoteService::new(state.db.clone(), state.metrics.clone())
        .get(id, user.user_id)
        .await
    {
        Ok(note) => data_response(StatusCode::OK, "Sticky note retrieved successfully", note),
        Err(err) => domain_error(err, "Failed to fetch sticky note"),
    }
}

#[utoipa::path(
    put,
    path = "/api/sticky-notes/{id}",
    tag = "sticky-notes",
    security(("bearer_auth" = [])),
    params(("id" = String, Path, description = "Sticky note ID")),
    request_body = UpdateStickyNoteRequest,
    responses(
        (status = 200, description = "Sticky note updated", body = StickyNoteResponseEnvelope),
        (status = 400, description = "Invalid sticky note ID or body", body = StickyNoteMessageResponse),
        (status = 404, description = "Sticky note not found", body = StickyNoteMessageResponse),
        (status = 500, description = "Server error", body = StickyNoteMessageResponse),
    )
)]
pub async fn update_sticky_note(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(raw_id): Path<String>,
    body: Result<Json<UpdateStickyNoteRequest>, JsonRejection>,
) -> Response {
    let Some(id) = parse_entity_id(&raw_id) else {
        return message_response(StatusCode::BAD_REQUEST, "Invalid sticky note ID");
    };
    let Json(req) = match body {
        Ok(body) => body,
        Err(rejection) => return message_response(StatusCode::BAD_REQUEST, rejection.body_text()),
    };
    if let Err(message) = req.validate() {
        return message_response(StatusCode::BAD_REQUEST, message);
    }

    match StickyNoteService::new(state.db.clone(), state.metrics.clone())
        .update(id, user.user_id, &req)
        .await
    {
        Ok(note) => data_response(StatusCode::OK, "Sticky note updated successfully", note),
        Err(err) => domain_error(err, "Failed to update sticky note"),
    }
}

#[utoipa::path(
    delete,
    path = "/api/sticky-notes/{id}",
    tag = "sticky-notes",
    security(("bearer_auth" = [])),
    params(("id" = String, Path, description = "Sticky note ID")),
    responses(
        (status = 200, description = "Sticky note deleted", body = StickyNoteMessageResponse),
        (status = 400, description = "Invalid sticky note ID", body = StickyNoteMessageResponse),
        (status = 404, description = "Sticky note not found", body = StickyNoteMessageResponse),
        (status = 500, description = "Server error", body = StickyNoteMessageResponse),
    )
)]
pub async fn delete_sticky_note(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(raw_id): Path<String>,
) -> Response {
    let Some(id) = parse_entity_id(&raw_id) else {
        return message_response(StatusCode::BAD_REQUEST, "Invalid sticky note ID");
    };

    match StickyNoteService::new(state.db.clone(), state.metrics.clone())
        .delete(id, user.user_id)
        .await
    {
        Ok(()) => message_response(StatusCode::OK, "Sticky note deleted successfully"),
        Err(err) => domain_error(err, "Failed to delete sticky note"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ids_like_parse_uint_32() {
        assert_eq!(parse_entity_id("0"), Some(0));
        assert_eq!(parse_entity_id("42"), Some(42));
        assert_eq!(parse_entity_id("4294967296"), None);
        assert_eq!(parse_entity_id("-1"), None);
        assert_eq!(parse_entity_id("invalid"), None);
    }
}
