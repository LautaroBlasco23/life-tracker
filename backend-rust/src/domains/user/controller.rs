//! HTTP handlers for the `user` domain, mirroring
//! `backend/internal/domain/user/controller/user_controller.go`.
//!
//! Status codes, messages and envelopes are preserved. Handlers receive the
//! authenticated principal from the central JWT middleware.

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{FromRequest, Multipart, Path, Query, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::auth::AuthenticatedUser;
use crate::domains::auth::rate_guard::EnumRateLimit;
use crate::domains::user::service::{UserService, is_valid_timezone};
use crate::server::AppState;

use super::model::{
    EmailAvailability, ProfileImageUpload, PublicUserCard, UpdateUserRequest, UserCardEnvelope,
    UserEnvelope, UserErrorResponse, UserMessageResponse, UserSearchResponse, UsernameAvailability,
    UsersListResponse,
};

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": message.into() }))).into_response()
}

fn ok<T: serde::Serialize>(status: StatusCode, body: T) -> Response {
    (status, Json(body)).into_response()
}

fn parse_body<T: DeserializeOwned>(body: &[u8]) -> Option<T> {
    serde_json::from_slice(body).ok()
}

fn user_service(state: &AppState) -> UserService {
    UserService::new(
        state.db.clone(),
        state.images.clone(),
        state.metrics.clone(),
    )
}

fn rune_len(value: &str) -> usize {
    value.chars().count()
}

/// Gin binding equivalent for `dto.UpdateUserRequest`.
fn valid_update_request(req: &UpdateUserRequest) -> bool {
    if let Some(value) = &req.first_name
        && !(2..=50).contains(&rune_len(value))
    {
        return false;
    }
    if let Some(value) = &req.last_name
        && !(2..=50).contains(&rune_len(value))
    {
        return false;
    }
    if let Some(value) = &req.username
        && !(3..=30).contains(&rune_len(value))
    {
        return false;
    }
    if let Some(value) = &req.timezone
        // `omitempty` skips an empty value; the service reports `invalid timezone`.
        && !value.is_empty()
        && !is_valid_timezone(value)
    {
        return false;
    }
    if let Some(value) = &req.profile_privacy_status
        && !value.is_empty()
        && value != "public"
        && value != "private"
    {
        return false;
    }
    true
}

#[utoipa::path(
    get,
    path = "/api/users/me",
    tag = "users",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Profile retrieved", body = UserEnvelope),
        (status = 401, description = "Missing or invalid token", body = UserErrorResponse),
        (status = 404, description = "User not found", body = UserErrorResponse),
    )
)]
pub async fn get_my_profile(State(state): State<AppState>, user: AuthenticatedUser) -> Response {
    let service = user_service(&state);
    match service.get_my_profile(user.user_id, &user.email).await {
        Ok(profile) => ok(
            StatusCode::OK,
            UserEnvelope {
                message: "Profile retrieved successfully".into(),
                data: profile,
            },
        ),
        Err(message) => error(StatusCode::NOT_FOUND, message),
    }
}

#[utoipa::path(
    put,
    path = "/api/users/me",
    tag = "users",
    security(("bearer_auth" = [])),
    request_body = UpdateUserRequest,
    responses(
        (status = 200, description = "Profile updated", body = UserEnvelope),
        (status = 400, description = "Invalid request or update failure", body = UserErrorResponse),
        (status = 401, description = "Missing or invalid token", body = UserErrorResponse),
    )
)]
pub async fn update_profile(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Bytes,
) -> Response {
    let Some(req): Option<UpdateUserRequest> = parse_body(&body) else {
        return error(StatusCode::BAD_REQUEST, "Invalid request");
    };
    if !valid_update_request(&req) {
        return error(StatusCode::BAD_REQUEST, "Invalid request");
    }

    let service = user_service(&state);
    // The Go JWT middleware never populates "username"; the controller reads an
    // empty string in production.
    match service
        .update_profile(user.user_id, &user.email, "", &req)
        .await
    {
        Ok(profile) => ok(
            StatusCode::OK,
            UserEnvelope {
                message: "Profile updated successfully".into(),
                data: profile,
            },
        ),
        Err(message) => error(StatusCode::BAD_REQUEST, message),
    }
}

#[utoipa::path(
    put,
    path = "/api/users/me/onboarding",
    tag = "users",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Onboarding completed", body = UserEnvelope),
        (status = 400, description = "User not found or update failure", body = UserErrorResponse),
        (status = 401, description = "Missing or invalid token", body = UserErrorResponse),
    )
)]
pub async fn complete_onboarding(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Response {
    let service = user_service(&state);
    match service.complete_onboarding(user.user_id).await {
        Ok(profile) => ok(
            StatusCode::OK,
            UserEnvelope {
                message: "Onboarding completed successfully".into(),
                data: profile,
            },
        ),
        Err(message) => error(StatusCode::BAD_REQUEST, message),
    }
}

#[utoipa::path(
    get,
    path = "/api/users",
    tag = "users",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Users retrieved", body = UsersListResponse),
        (status = 401, description = "Missing or invalid token", body = UserErrorResponse),
        (status = 500, description = "Fetch failure", body = UserErrorResponse),
    )
)]
pub async fn get_all_users(State(state): State<AppState>) -> Response {
    let service = user_service(&state);
    match service.get_all_users().await {
        Ok(users) => ok(
            StatusCode::OK,
            UsersListResponse {
                message: "Users retrieved successfully".into(),
                count: users.len(),
                data: users,
            },
        ),
        Err(message) => error(StatusCode::INTERNAL_SERVER_ERROR, message),
    }
}

#[utoipa::path(
    get,
    path = "/api/users/{username}",
    tag = "users",
    security(("bearer_auth" = [])),
    params(("username" = String, Path, description = "Username or numeric user id")),
    responses(
        (status = 200, description = "Public user card", body = UserCardEnvelope),
        (status = 401, description = "Missing or invalid token", body = UserErrorResponse),
        (status = 404, description = "User not found", body = UserErrorResponse),
    )
)]
pub async fn get_user_or_profile(
    State(state): State<AppState>,
    Path(param): Path<String>,
) -> Response {
    let service = user_service(&state);

    let profile = match param.parse::<u32>() {
        Ok(id) => service.get_user_by_id(i64::from(id)).await,
        Err(_) => service.get_user_by_username(&param).await,
    };

    let profile = match profile {
        Ok(profile) => profile,
        Err(message) => return error(StatusCode::NOT_FOUND, message),
    };

    // Public card only: never expose email on user lookup.
    let card = PublicUserCard {
        profile_pic_url: profile.profile_pic_url,
        username: profile.username,
        first_name: profile.first_name,
        last_name: profile.last_name,
        profile_privacy_status: profile.profile_privacy_status,
        follow_status: "none".into(),
        id: profile.id,
        is_following: false,
    };
    ok(StatusCode::OK, UserCardEnvelope { data: card })
}

#[utoipa::path(
    post,
    path = "/api/users/me/image",
    tag = "users",
    security(("bearer_auth" = [])),
    request_body(content = ProfileImageUpload, content_type = "multipart/form-data"),
    responses(
        (status = 200, description = "Profile image uploaded", body = UserEnvelope),
        (status = 400, description = "Missing/invalid image or upload failure", body = UserErrorResponse),
        (status = 401, description = "Missing or invalid token", body = UserErrorResponse),
    )
)]
pub async fn upload_profile_image(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    request: Request,
) -> Response {
    let mut multipart = match Multipart::from_request(request, &state).await {
        Ok(multipart) => multipart,
        Err(_) => return error(StatusCode::BAD_REQUEST, "No image file provided"),
    };

    let mut uploaded: Option<(String, Vec<u8>)> = None;
    loop {
        match multipart.next_field().await {
            Ok(Some(field)) => {
                let is_image = field.name() == Some("image");
                let filename = field.file_name().unwrap_or_default().to_string();
                if is_image {
                    match field.bytes().await {
                        Ok(bytes) => uploaded = Some((filename, bytes.to_vec())),
                        Err(_) => return error(StatusCode::BAD_REQUEST, "No image file provided"),
                    }
                    break;
                }
            }
            Ok(None) => break,
            Err(_) => return error(StatusCode::BAD_REQUEST, "No image file provided"),
        }
    }

    let Some((filename, data)) = uploaded else {
        return error(StatusCode::BAD_REQUEST, "No image file provided");
    };

    let service = user_service(&state);
    match service
        .upload_profile_image(user.user_id, &filename, &data)
        .await
    {
        Ok(profile) => ok(
            StatusCode::OK,
            UserEnvelope {
                message: "Profile image uploaded successfully".into(),
                data: profile,
            },
        ),
        Err(message) => error(StatusCode::BAD_REQUEST, message),
    }
}

#[utoipa::path(
    delete,
    path = "/api/users/me/image",
    tag = "users",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Profile image deleted", body = UserMessageResponse),
        (status = 400, description = "No image or delete failure", body = UserErrorResponse),
        (status = 401, description = "Missing or invalid token", body = UserErrorResponse),
    )
)]
pub async fn delete_profile_image(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Response {
    let service = user_service(&state);
    match service.delete_profile_image(user.user_id).await {
        Ok(()) => ok(
            StatusCode::OK,
            UserMessageResponse {
                message: "Profile image deleted successfully".into(),
            },
        ),
        Err(message) => error(StatusCode::BAD_REQUEST, message),
    }
}

#[derive(Debug, Deserialize)]
pub struct SearchParams {
    pub q: Option<String>,
    pub limit: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/users/search",
    tag = "users",
    security(("bearer_auth" = [])),
    params(
        ("q" = String, Query, description = "Username prefix (1-30 characters)"),
        ("limit" = Option<i64>, Query, description = "1-50, defaults to 25"),
    ),
    responses(
        (status = 200, description = "Matching users", body = UserSearchResponse),
        (status = 400, description = "Invalid query parameters", body = UserErrorResponse),
        (status = 401, description = "Missing or invalid token", body = UserErrorResponse),
        (status = 500, description = "Search failure", body = UserErrorResponse),
    )
)]
pub async fn search_users(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    query: Result<Query<SearchParams>, QueryRejection>,
) -> Response {
    let Query(params) = match query {
        Ok(query) => query,
        Err(_) => return error(StatusCode::BAD_REQUEST, "Invalid query parameters"),
    };

    let Some(query) = params.q.as_deref().filter(|q| !q.is_empty()) else {
        return error(StatusCode::BAD_REQUEST, "Invalid query parameters");
    };
    if rune_len(query) > 30 {
        return error(StatusCode::BAD_REQUEST, "Invalid query parameters");
    }

    let limit = match params.limit.as_deref() {
        None => 25,
        Some(raw) => match raw.parse::<i64>() {
            Ok(0) => 25,
            Ok(value) if (1..=50).contains(&value) => value,
            _ => return error(StatusCode::BAD_REQUEST, "Invalid query parameters"),
        },
    };

    let service = user_service(&state);
    match service.search_users(user.user_id, query, limit).await {
        Ok(cards) => ok(
            StatusCode::OK,
            UserSearchResponse {
                count: cards.len(),
                data: cards,
            },
        ),
        Err(message) => error(StatusCode::INTERNAL_SERVER_ERROR, message),
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct AvailabilityParams {
    pub username: Option<String>,
    pub email: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/users/check-username",
    tag = "users",
    params(("username" = String, Query, description = "Username to check")),
    responses(
        (status = 200, description = "Availability", body = UsernameAvailability),
        (status = 400, description = "Missing username parameter", body = UserErrorResponse),
        (status = 429, description = "Rate limited", body = UserErrorResponse),
        (status = 500, description = "Check failure", body = UserErrorResponse),
    )
)]
pub async fn check_username_availability(
    State(state): State<AppState>,
    _rate: EnumRateLimit,
    query: Result<Query<AvailabilityParams>, QueryRejection>,
) -> Response {
    let Query(params) = match query {
        Ok(query) => query,
        Err(_) => {
            return error(
                StatusCode::BAD_REQUEST,
                "username query parameter is required",
            );
        }
    };

    let Some(username) = params.username.filter(|value| !value.is_empty()) else {
        return error(
            StatusCode::BAD_REQUEST,
            "username query parameter is required",
        );
    };

    let service = user_service(&state);
    match service.username_exists(&username).await {
        Ok(exists) => ok(
            StatusCode::OK,
            UsernameAvailability {
                available: !exists,
                username,
            },
        ),
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to check username availability",
        ),
    }
}

#[utoipa::path(
    get,
    path = "/api/users/check-email",
    tag = "users",
    params(("email" = String, Query, description = "Email to check")),
    responses(
        (status = 200, description = "Availability", body = EmailAvailability),
        (status = 400, description = "Missing email parameter", body = UserErrorResponse),
        (status = 429, description = "Rate limited", body = UserErrorResponse),
        (status = 500, description = "Check failure", body = UserErrorResponse),
    )
)]
pub async fn check_email_availability(
    State(state): State<AppState>,
    _rate: EnumRateLimit,
    query: Result<Query<AvailabilityParams>, QueryRejection>,
) -> Response {
    let Query(params) = match query {
        Ok(query) => query,
        Err(_) => return error(StatusCode::BAD_REQUEST, "email query parameter is required"),
    };

    let Some(email) = params.email.filter(|value| !value.is_empty()) else {
        return error(StatusCode::BAD_REQUEST, "email query parameter is required");
    };

    let service = user_service(&state);
    match service.email_exists(&email).await {
        Ok(exists) => ok(
            StatusCode::OK,
            EmailAvailability {
                available: !exists,
                email,
            },
        ),
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to check email availability",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_binding_accepts_local_timezone_like_go() {
        let local = UpdateUserRequest {
            timezone: Some("Local".into()),
            ..UpdateUserRequest::default()
        };
        assert!(valid_update_request(&local));

        let iana = UpdateUserRequest {
            timezone: Some("Europe/London".into()),
            ..UpdateUserRequest::default()
        };
        assert!(valid_update_request(&iana));

        let invalid = UpdateUserRequest {
            timezone: Some("Not/AZone".into()),
            ..UpdateUserRequest::default()
        };
        assert!(!valid_update_request(&invalid));
    }
}
