//! HTTP handlers for the `auth` domain, mirroring
//! `backend/internal/domain/auth/controller/auth_controller.go`.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;

use crate::auth::AuthenticatedUser;
use crate::domains::auth::rate_guard::AuthRateLimit;
use crate::domains::user::service::UserService;
use crate::server::AppState;

use super::dto::{
    AuthErrorResponse, AuthMessageResponse, AuthSessionResponse, LoginRequest, LogoutRequest,
    RefreshRequest, RegisterRequest, TokenEnvelope, UpdateEmailRequest, UpdatePasswordRequest,
    validate_login, validate_refresh, validate_register, validate_update_email,
    validate_update_password,
};
use super::service::AuthService;

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": message.into() }))).into_response()
}

fn ok<T: serde::Serialize>(status: StatusCode, body: T) -> Response {
    (status, Json(body)).into_response()
}

fn parse_body<T: DeserializeOwned>(body: &[u8]) -> Option<T> {
    serde_json::from_slice(body).ok()
}

fn auth_service(state: &AppState) -> AuthService {
    AuthService::new(
        state.db.clone(),
        state.auth.clone(),
        &state.config,
        state.metrics.clone(),
    )
}

fn user_service(state: &AppState) -> UserService {
    UserService::new(
        state.db.clone(),
        state.images.clone(),
        state.metrics.clone(),
    )
}

#[utoipa::path(
    post,
    path = "/api/auth/register",
    tag = "auth",
    request_body = RegisterRequest,
    responses(
        (status = 201, description = "User registered", body = AuthSessionResponse),
        (status = 400, description = "Invalid request or registration failure", body = AuthErrorResponse),
        (status = 429, description = "Rate limited", body = AuthErrorResponse),
    )
)]
pub async fn register(
    State(state): State<AppState>,
    _rate: AuthRateLimit,
    body: Bytes,
) -> Response {
    let Some(req): Option<RegisterRequest> = parse_body(&body) else {
        return error(StatusCode::BAD_REQUEST, "Invalid request");
    };
    if !validate_register(&req) {
        return error(StatusCode::BAD_REQUEST, "Invalid request");
    }

    let service = auth_service(&state);
    let (tokens, user_id) = match service.register(&req).await {
        Ok(result) => result,
        Err(message) => return error(StatusCode::BAD_REQUEST, message),
    };

    let profile = user_service(&state).get_user_by_id(user_id).await.ok();
    let message = "User registered successfully";
    match profile {
        Some(user) => ok(
            StatusCode::CREATED,
            serde_json::json!({"message": message, "data": {"tokens": tokens, "user": user}}),
        ),
        None => ok(
            StatusCode::CREATED,
            serde_json::json!({"message": message, "data": tokens}),
        ),
    }
}

#[utoipa::path(
    post,
    path = "/api/auth/login",
    tag = "auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Login successful", body = AuthSessionResponse),
        (status = 400, description = "Invalid request", body = AuthErrorResponse),
        (status = 401, description = "Invalid credentials", body = AuthErrorResponse),
        (status = 429, description = "Rate limited", body = AuthErrorResponse),
    )
)]
pub async fn login(State(state): State<AppState>, _rate: AuthRateLimit, body: Bytes) -> Response {
    let Some(req): Option<LoginRequest> = parse_body(&body) else {
        return error(StatusCode::BAD_REQUEST, "Invalid request");
    };
    if !validate_login(&req) {
        return error(StatusCode::BAD_REQUEST, "Invalid request");
    }

    let service = auth_service(&state);
    let (tokens, user_id) = match service.login(&req).await {
        Ok(result) => result,
        Err(message) => return error(StatusCode::UNAUTHORIZED, message),
    };

    let profile = user_service(&state).get_user_by_id(user_id).await.ok();
    let message = "Login successful";
    match profile {
        Some(user) => ok(
            StatusCode::OK,
            serde_json::json!({"message": message, "data": {"tokens": tokens, "user": user}}),
        ),
        None => ok(
            StatusCode::OK,
            serde_json::json!({"message": message, "data": tokens}),
        ),
    }
}

#[utoipa::path(
    post,
    path = "/api/auth/refresh",
    tag = "auth",
    request_body = RefreshRequest,
    responses(
        (status = 200, description = "Token refreshed", body = TokenEnvelope),
        (status = 400, description = "Invalid request", body = AuthErrorResponse),
        (status = 401, description = "Invalid refresh token", body = AuthErrorResponse),
        (status = 429, description = "Rate limited", body = AuthErrorResponse),
    )
)]
pub async fn refresh_token(
    State(state): State<AppState>,
    _rate: AuthRateLimit,
    body: Bytes,
) -> Response {
    let Some(req): Option<RefreshRequest> = parse_body(&body) else {
        return error(StatusCode::BAD_REQUEST, "Invalid request");
    };
    if !validate_refresh(&req) {
        return error(StatusCode::BAD_REQUEST, "Invalid request");
    }

    let service = auth_service(&state);
    match service.refresh_token(&req.refresh_token).await {
        Ok(tokens) => ok(
            StatusCode::OK,
            TokenEnvelope {
                message: "Token refreshed successfully".into(),
                data: tokens,
            },
        ),
        Err(message) => error(StatusCode::UNAUTHORIZED, message),
    }
}

#[utoipa::path(
    put,
    path = "/api/auth/password",
    tag = "auth",
    security(("bearer_auth" = [])),
    request_body = UpdatePasswordRequest,
    responses(
        (status = 200, description = "Password updated", body = TokenEnvelope),
        (status = 400, description = "Invalid request or update failure", body = AuthErrorResponse),
        (status = 401, description = "Missing or invalid token", body = AuthErrorResponse),
    )
)]
pub async fn update_password(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Bytes,
) -> Response {
    let Some(req): Option<UpdatePasswordRequest> = parse_body(&body) else {
        return error(StatusCode::BAD_REQUEST, "Invalid request");
    };
    if !validate_update_password(&req) {
        return error(StatusCode::BAD_REQUEST, "Invalid request");
    }

    let service = auth_service(&state);
    match service.update_password(user.user_id, &req).await {
        Ok(tokens) => ok(
            StatusCode::OK,
            TokenEnvelope {
                message: "Password updated successfully".into(),
                data: tokens,
            },
        ),
        Err(message) => error(StatusCode::BAD_REQUEST, message),
    }
}

#[utoipa::path(
    put,
    path = "/api/auth/email",
    tag = "auth",
    security(("bearer_auth" = [])),
    request_body = UpdateEmailRequest,
    responses(
        (status = 200, description = "Email updated", body = TokenEnvelope),
        (status = 400, description = "Invalid request or update failure", body = AuthErrorResponse),
        (status = 401, description = "Missing or invalid token", body = AuthErrorResponse),
    )
)]
pub async fn update_email(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Bytes,
) -> Response {
    let Some(req): Option<UpdateEmailRequest> = parse_body(&body) else {
        return error(StatusCode::BAD_REQUEST, "Invalid request");
    };
    if !validate_update_email(&req) {
        return error(StatusCode::BAD_REQUEST, "Invalid request");
    }

    let service = auth_service(&state);
    match service.update_email(user.user_id, &req).await {
        Ok(tokens) => ok(
            StatusCode::OK,
            TokenEnvelope {
                message: "Email updated successfully".into(),
                data: tokens,
            },
        ),
        Err(message) => error(StatusCode::BAD_REQUEST, message),
    }
}

#[utoipa::path(
    post,
    path = "/api/auth/logout",
    tag = "auth",
    security(("bearer_auth" = [])),
    request_body = LogoutRequest,
    responses(
        (status = 200, description = "Logged out", body = AuthMessageResponse),
        (status = 401, description = "Missing or invalid token", body = AuthErrorResponse),
        (status = 500, description = "Session revocation failure", body = AuthErrorResponse),
    )
)]
pub async fn logout(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Bytes,
) -> Response {
    // An absent or malformed body means "revoke all sessions".
    let req: LogoutRequest = serde_json::from_slice(&body).unwrap_or_default();

    let service = auth_service(&state);
    match service
        .logout(req.refresh_token.as_deref(), user.user_id)
        .await
    {
        Ok(()) => ok(
            StatusCode::OK,
            AuthMessageResponse {
                message: "Logged out successfully".into(),
            },
        ),
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to revoke session",
        ),
    }
}
