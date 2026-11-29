//! Note HTTP handlers.
//!
//! Mirrors `backend/internal/domain/note/controller/note_controller.go`:
//! `{"message": ...}` errors, `{message, data[, count]}` successes, 404 for
//! missing/foreign notes, 400 for malformed IDs and group-ownership failures,
//! and `{message, data:{url}}` for image uploads.

use axum::Json;
use axum::extract::multipart::{Multipart, MultipartRejection};
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;

use crate::auth::AuthenticatedUser;
use crate::server::AppState;

use super::dto::{
    CreateNoteRequest, NoteFilter, NoteImageData, NoteImageResponse, NoteListResponse,
    NoteMessageResponse, NoteResponse, NoteResponseEnvelope, ReorderNotesRequest,
    UpdateNoteRequest, UploadNoteImageBody,
};
use super::service::{NoteError, NoteService};

/// `strconv.ParseUint(raw, 10, 32)` semantics: decimal digits only, no sign,
/// no whitespace, must fit in `u32`.
pub(crate) fn parse_entity_id(raw: &str) -> Option<i64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u32>().ok().map(i64::from)
}

fn message_response(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(NoteMessageResponse {
            message: message.into(),
        }),
    )
        .into_response()
}

fn data_response(status: StatusCode, message: &str, data: NoteResponse) -> Response {
    (
        status,
        Json(NoteResponseEnvelope {
            message: message.to_string(),
            data,
        }),
    )
        .into_response()
}

fn domain_error(err: NoteError, fallback: &'static str) -> Response {
    match err {
        NoteError::NotFound => message_response(StatusCode::NOT_FOUND, "Note not found"),
        NoteError::GroupNotFound => {
            message_response(StatusCode::BAD_REQUEST, "Note group not found")
        }
        NoteError::Image(message) => message_response(StatusCode::BAD_REQUEST, message),
        NoteError::Database(err) => {
            error!(error = %err, "note database operation failed");
            message_response(StatusCode::INTERNAL_SERVER_ERROR, fallback)
        }
    }
}

#[utoipa::path(
    post,
    path = "/api/notes",
    tag = "notes",
    security(("bearer_auth" = [])),
    request_body = CreateNoteRequest,
    responses(
        (status = 201, description = "Note created", body = NoteResponseEnvelope),
        (status = 400, description = "Invalid request", body = NoteMessageResponse),
        (status = 401, description = "Unauthorized", body = NoteMessageResponse),
        (status = 500, description = "Server error", body = NoteMessageResponse),
    )
)]
pub async fn create_note(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Result<Json<CreateNoteRequest>, JsonRejection>,
) -> Response {
    let Json(req) = match body {
        Ok(body) => body,
        Err(rejection) => return message_response(StatusCode::BAD_REQUEST, rejection.body_text()),
    };
    if let Err(message) = req.validate() {
        return message_response(StatusCode::BAD_REQUEST, message);
    }

    match NoteService::new(state.db.clone(), state.metrics.clone())
        .create(user.user_id, &req)
        .await
    {
        Ok(note) => data_response(StatusCode::CREATED, "Note created successfully", note),
        Err(err) => domain_error(err, "Failed to create note"),
    }
}

#[utoipa::path(
    get,
    path = "/api/notes",
    tag = "notes",
    security(("bearer_auth" = [])),
    params(("q" = Option<String>, Query, description = "Case-insensitive title/content search")),
    responses(
        (status = 200, description = "Notes retrieved", body = NoteListResponse),
        (status = 401, description = "Unauthorized", body = NoteMessageResponse),
        (status = 500, description = "Server error", body = NoteMessageResponse),
    )
)]
pub async fn get_notes(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    query: Result<Query<NoteFilter>, QueryRejection>,
) -> Response {
    let Query(filter) = match query {
        Ok(query) => query,
        Err(rejection) => return message_response(StatusCode::BAD_REQUEST, rejection.body_text()),
    };

    match NoteService::new(state.db.clone(), state.metrics.clone())
        .list(user.user_id, Some(filter.q.as_str()))
        .await
    {
        Ok(notes) => {
            let count = notes.len();
            (
                StatusCode::OK,
                Json(NoteListResponse {
                    message: "Notes retrieved successfully".to_string(),
                    data: notes,
                    count,
                }),
            )
                .into_response()
        }
        Err(err) => domain_error(err, "Failed to fetch notes"),
    }
}

#[utoipa::path(
    get,
    path = "/api/notes/{id}",
    tag = "notes",
    security(("bearer_auth" = [])),
    params(("id" = String, Path, description = "Note ID")),
    responses(
        (status = 200, description = "Note retrieved", body = NoteResponseEnvelope),
        (status = 400, description = "Invalid note ID", body = NoteMessageResponse),
        (status = 404, description = "Note not found", body = NoteMessageResponse),
        (status = 500, description = "Server error", body = NoteMessageResponse),
    )
)]
pub async fn get_note(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(raw_id): Path<String>,
) -> Response {
    let Some(id) = parse_entity_id(&raw_id) else {
        return message_response(StatusCode::BAD_REQUEST, "Invalid note ID");
    };

    match NoteService::new(state.db.clone(), state.metrics.clone())
        .get(id, user.user_id)
        .await
    {
        Ok(note) => data_response(StatusCode::OK, "Note retrieved successfully", note),
        Err(err) => domain_error(err, "Failed to fetch note"),
    }
}

#[utoipa::path(
    put,
    path = "/api/notes/{id}",
    tag = "notes",
    security(("bearer_auth" = [])),
    params(("id" = String, Path, description = "Note ID")),
    request_body = UpdateNoteRequest,
    responses(
        (status = 200, description = "Note updated", body = NoteResponseEnvelope),
        (status = 400, description = "Invalid note ID or body", body = NoteMessageResponse),
        (status = 404, description = "Note not found", body = NoteMessageResponse),
        (status = 500, description = "Server error", body = NoteMessageResponse),
    )
)]
pub async fn update_note(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(raw_id): Path<String>,
    body: Result<Json<UpdateNoteRequest>, JsonRejection>,
) -> Response {
    let Some(id) = parse_entity_id(&raw_id) else {
        return message_response(StatusCode::BAD_REQUEST, "Invalid note ID");
    };
    let Json(req) = match body {
        Ok(body) => body,
        Err(rejection) => return message_response(StatusCode::BAD_REQUEST, rejection.body_text()),
    };
    if let Err(message) = req.validate() {
        return message_response(StatusCode::BAD_REQUEST, message);
    }

    match NoteService::new(state.db.clone(), state.metrics.clone())
        .update(id, user.user_id, &req)
        .await
    {
        Ok(note) => data_response(StatusCode::OK, "Note updated successfully", note),
        Err(err) => domain_error(err, "Failed to update note"),
    }
}

#[utoipa::path(
    delete,
    path = "/api/notes/{id}",
    tag = "notes",
    security(("bearer_auth" = [])),
    params(("id" = String, Path, description = "Note ID")),
    responses(
        (status = 200, description = "Note deleted", body = NoteMessageResponse),
        (status = 400, description = "Invalid note ID", body = NoteMessageResponse),
        (status = 404, description = "Note not found", body = NoteMessageResponse),
        (status = 500, description = "Server error", body = NoteMessageResponse),
    )
)]
pub async fn delete_note(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(raw_id): Path<String>,
) -> Response {
    let Some(id) = parse_entity_id(&raw_id) else {
        return message_response(StatusCode::BAD_REQUEST, "Invalid note ID");
    };

    match NoteService::new(state.db.clone(), state.metrics.clone())
        .delete(id, user.user_id)
        .await
    {
        Ok(()) => message_response(StatusCode::OK, "Note deleted successfully"),
        Err(err) => domain_error(err, "Failed to delete note"),
    }
}

#[utoipa::path(
    post,
    path = "/api/notes/reorder",
    tag = "notes",
    security(("bearer_auth" = [])),
    request_body = ReorderNotesRequest,
    responses(
        (status = 200, description = "Notes reordered", body = NoteMessageResponse),
        (status = 400, description = "Invalid payload or foreign group", body = NoteMessageResponse),
        (status = 500, description = "Server error", body = NoteMessageResponse),
    )
)]
pub async fn reorder_notes(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Result<Json<ReorderNotesRequest>, JsonRejection>,
) -> Response {
    let Json(req) = match body {
        Ok(body) => body,
        Err(rejection) => return message_response(StatusCode::BAD_REQUEST, rejection.body_text()),
    };
    if let Err(message) = req.validate() {
        return message_response(StatusCode::BAD_REQUEST, message);
    }

    match NoteService::new(state.db.clone(), state.metrics.clone())
        .reorder(user.user_id, &req.items)
        .await
    {
        Ok(()) => message_response(StatusCode::OK, "Notes reordered successfully"),
        Err(err) => domain_error(err, "Failed to reorder notes"),
    }
}

#[utoipa::path(
    post,
    path = "/api/notes/images",
    tag = "notes",
    security(("bearer_auth" = [])),
    request_body(content = UploadNoteImageBody, content_type = "multipart/form-data"),
    responses(
        (status = 200, description = "Image uploaded", body = NoteImageResponse),
        (status = 400, description = "Missing/invalid image or upload failure", body = NoteMessageResponse),
        (status = 401, description = "Unauthorized", body = NoteMessageResponse),
    )
)]
pub async fn upload_note_image(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    multipart: Result<Multipart, MultipartRejection>,
) -> Response {
    let mut multipart = match multipart {
        Ok(multipart) => multipart,
        Err(_) => return message_response(StatusCode::BAD_REQUEST, "No image file provided"),
    };

    let mut upload: Option<(String, Vec<u8>)> = None;
    loop {
        match multipart.next_field().await {
            Ok(Some(field)) => {
                if field.name() != Some("image") {
                    continue;
                }
                let filename = field.file_name().unwrap_or_default().to_string();
                match field.bytes().await {
                    Ok(bytes) => upload = Some((filename, bytes.to_vec())),
                    Err(err) => {
                        error!(error = %err, "failed to read uploaded note image");
                        return message_response(
                            StatusCode::BAD_REQUEST,
                            "failed to read file data",
                        );
                    }
                }
                break;
            }
            Ok(None) => break,
            Err(_) => return message_response(StatusCode::BAD_REQUEST, "No image file provided"),
        }
    }

    let Some((filename, data)) = upload else {
        return message_response(StatusCode::BAD_REQUEST, "No image file provided");
    };

    if let Err(err) = super::service::validate_note_image(&filename, data.len()) {
        return message_response(StatusCode::BAD_REQUEST, err.to_string());
    }

    let service = NoteService::new(state.db.clone(), state.metrics.clone());
    match service
        .upload_image(&state.images, user.user_id, &filename, &data)
        .await
    {
        Ok(url) => (
            StatusCode::OK,
            Json(NoteImageResponse {
                message: "Note image uploaded successfully".to_string(),
                data: NoteImageData { url },
            }),
        )
            .into_response(),
        Err(NoteError::Image(message)) => message_response(StatusCode::BAD_REQUEST, message),
        Err(err) => domain_error(err, "Failed to upload note image"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ids_like_parse_uint_32() {
        assert_eq!(parse_entity_id("0"), Some(0));
        assert_eq!(parse_entity_id("42"), Some(42));
        assert_eq!(parse_entity_id("4294967295"), Some(4_294_967_295));
        assert_eq!(parse_entity_id("4294967296"), None);
        assert_eq!(parse_entity_id("-1"), None);
        assert_eq!(parse_entity_id("+1"), None);
        assert_eq!(parse_entity_id(" 1"), None);
        assert_eq!(parse_entity_id("1.0"), None);
        assert_eq!(parse_entity_id(""), None);
        assert_eq!(parse_entity_id("invalid"), None);
    }
}
