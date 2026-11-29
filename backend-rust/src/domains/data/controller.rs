//! HTTP controllers for the data domain, ported from
//! `backend/internal/domain/data/controller/data_controller.go`.

use axum::Json;
use axum::extract::{FromRequest, Multipart, Request, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::Local;

use crate::auth::AuthenticatedUser;
use crate::server::AppState;

use super::backup_service;
use super::dto::{ErrorResponse, ImportBackupForm, RestoreResponse, WorkbookBinary};
use super::import_service::{self, MAX_IMPORT_BYTES};

const XLSX_CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

/// Stream the user's full backup as an XLSX workbook.
#[utoipa::path(
    get,
    path = "/api/users/me/data/export",
    tag = "data",
    responses(
        (
            status = 200,
            description = "XLSX backup workbook",
            body = WorkbookBinary,
            content_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        ),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 500, description = "Failed to generate backup", body = ErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
pub async fn export_data(user: AuthenticatedUser, State(state): State<AppState>) -> Response {
    let bytes = match backup_service::export(&state.db, &state.mongo, user.user_id).await {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::error!(error = %error, user_id = user.user_id, "failed to generate backup");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to generate backup",
            );
        }
    };

    let filename = format!(
        "life-tracker-backup-{}.xlsx",
        Local::now().format("%Y-%m-%d")
    );
    let disposition = format!("attachment; filename=\"{filename}\"");

    let mut response = (StatusCode::OK, bytes).into_response();
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(XLSX_CONTENT_TYPE));
    headers.insert(
        CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition)
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    response
}

/// Perform a full restore from an uploaded XLSX backup: the user's current
/// data is deleted and replaced with the file's contents.
#[utoipa::path(
    post,
    path = "/api/users/me/data/import",
    tag = "data",
    request_body(
        content = ImportBackupForm,
        description = "XLSX backup workbook (32 MB maximum)",
        content_type = "multipart/form-data"
    ),
    responses(
        (status = 200, description = "Data restored successfully", body = RestoreResponse),
        (status = 400, description = "Invalid or missing backup file", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
pub async fn import_data(
    user: AuthenticatedUser,
    State(state): State<AppState>,
    request: Request,
) -> Response {
    let mut multipart = match Multipart::from_request(request, &state).await {
        Ok(multipart) => multipart,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "File is required"),
    };

    let mut file_data = None;
    loop {
        let field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(_) => return json_error(StatusCode::BAD_REQUEST, "File is required"),
        };
        if field.name() != Some("file") || field.file_name().is_none() {
            continue;
        }
        match field.bytes().await {
            Ok(bytes) => {
                if bytes.len() > MAX_IMPORT_BYTES {
                    return json_error(StatusCode::BAD_REQUEST, "File is too large");
                }
                file_data = Some(bytes.to_vec());
                break;
            }
            Err(_) => {
                return json_error(StatusCode::BAD_REQUEST, "Could not read uploaded file");
            }
        }
    }

    let Some(file_data) = file_data else {
        return json_error(StatusCode::BAD_REQUEST, "File is required");
    };

    match import_service::restore(&state.db, &state.mongo, user.user_id, &file_data).await {
        Ok(counts) => (
            StatusCode::OK,
            Json(RestoreResponse {
                message: "Data restored successfully".to_string(),
                data: counts,
            }),
        )
            .into_response(),
        Err(error) => json_error(StatusCode::BAD_REQUEST, error),
    }
}

fn json_error(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(ErrorResponse {
            error: message.into(),
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xlsx_content_type_matches_go() {
        assert_eq!(
            XLSX_CONTENT_TYPE,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        );
    }

    #[test]
    fn json_error_has_go_envelope() {
        let response = json_error(StatusCode::BAD_REQUEST, "File is required");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
    }

    #[test]
    fn import_limit_is_32_mib() {
        assert_eq!(MAX_IMPORT_BYTES, 32 * 1024 * 1024);
    }
}
