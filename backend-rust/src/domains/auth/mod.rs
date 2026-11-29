//! `auth` domain — port of `backend/internal/domain/auth`.
//!
//! Routes (6 registrations):
//!
//! * public (shared auth rate limit): `POST /auth/register`,
//!   `POST /auth/login`, `POST /auth/refresh`
//! * protected: `PUT /auth/password`, `PUT /auth/email`, `POST /auth/logout`
//!
//! Paths are relative to `/api`; OpenAPI paths are absolute.

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{post, put};
use utoipa::OpenApi;

use crate::domains::user::model::UserResponse;
use crate::server::{AppState, DomainRoutes};

pub mod dto;
pub mod model;
pub mod rate_guard;
pub mod repository;
pub mod service;

mod controller;

use controller::{login, logout, refresh_token, register, update_email, update_password};
use dto::{
    AuthErrorResponse, AuthMessageResponse, AuthSessionData, AuthSessionResponse, LoginRequest,
    LogoutRequest, RefreshRequest, RegisterRequest, TokenEnvelope, TokenResponse,
    UpdateEmailRequest, UpdatePasswordRequest,
};

#[derive(OpenApi)]
#[openapi(
    paths(
        controller::register,
        controller::login,
        controller::refresh_token,
        controller::update_password,
        controller::update_email,
        controller::logout,
    ),
    components(schemas(
        RegisterRequest,
        LoginRequest,
        RefreshRequest,
        UpdatePasswordRequest,
        UpdateEmailRequest,
        LogoutRequest,
        TokenResponse,
        AuthSessionData,
        AuthSessionResponse,
        TokenEnvelope,
        AuthMessageResponse,
        AuthErrorResponse,
        UserResponse,
    ))
)]
struct AuthApi;

pub fn routes() -> DomainRoutes {
    // Public auth endpoints are the brute-force / credential-stuffing target:
    // per-IP rate limited by the shared limiter, like Go.
    let public: Router<AppState> = Router::new()
        .route("/auth/register", post(register))
        .route("/auth/login", post(login))
        .route("/auth/refresh", post(refresh_token))
        // Keep Go's global 40 MB cap; axum's extractor default is 2 MB.
        .layer(DefaultBodyLimit::disable());

    let protected: Router<AppState> = Router::new()
        .route("/auth/password", put(update_password))
        .route("/auth/email", put(update_email))
        .route("/auth/logout", post(logout))
        .layer(DefaultBodyLimit::disable());

    DomainRoutes::new(public, protected).with_openapi(AuthApi::openapi())
}
