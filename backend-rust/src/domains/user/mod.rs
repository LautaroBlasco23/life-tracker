//! `user` domain — port of `backend/internal/domain/user`.
//!
//! Routes (10 registrations):
//!
//! * protected: `GET /users/me`, `PUT /users/me`, `PUT /users/me/onboarding`,
//!   `POST /users/me/image`, `DELETE /users/me/image`, `GET /users`,
//!   `GET /users/search`, `GET /users/{username}`
//! * public (enumeration rate limit): `GET /users/check-username`,
//!   `GET /users/check-email`
//!
//! Paths are relative to `/api`; OpenAPI paths are absolute.

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post, put};
use utoipa::OpenApi;

use crate::server::{AppState, DomainRoutes};

pub mod model;
pub mod repository;
pub mod service;

mod controller;

use controller::{
    check_email_availability, check_username_availability, complete_onboarding,
    delete_profile_image, get_all_users, get_my_profile, get_user_or_profile, search_users,
    update_profile, upload_profile_image,
};
use model::{
    EmailAvailability, ProfileImageUpload, PublicUserCard, UpdateUserRequest, UserCardEnvelope,
    UserEnvelope, UserErrorResponse, UserMessageResponse, UserResponse, UserSearchResponse,
    UsernameAvailability, UsersListResponse,
};

#[derive(OpenApi)]
#[openapi(
    paths(
        controller::get_my_profile,
        controller::update_profile,
        controller::complete_onboarding,
        controller::get_all_users,
        controller::get_user_or_profile,
        controller::upload_profile_image,
        controller::delete_profile_image,
        controller::search_users,
        controller::check_username_availability,
        controller::check_email_availability,
    ),
    components(schemas(
        UserResponse,
        PublicUserCard,
        UpdateUserRequest,
        UserEnvelope,
        UsersListResponse,
        UserSearchResponse,
        UserCardEnvelope,
        UsernameAvailability,
        EmailAvailability,
        UserMessageResponse,
        UserErrorResponse,
        ProfileImageUpload,
    ))
)]
struct UserApi;

pub fn routes() -> DomainRoutes {
    // Public availability checks leak account existence; keep them on the
    // shared per-IP enumeration limiter (Go's `EnumRateLimit`).
    let public: Router<AppState> = Router::new()
        .route("/users/check-username", get(check_username_availability))
        .route("/users/check-email", get(check_email_availability));

    let protected: Router<AppState> = Router::new()
        .route("/users/me", get(get_my_profile).put(update_profile))
        .route("/users/me/onboarding", put(complete_onboarding))
        .route(
            "/users/me/image",
            post(upload_profile_image).delete(delete_profile_image),
        )
        .route("/users", get(get_all_users))
        .route("/users/search", get(search_users))
        .route("/users/{username}", get(get_user_or_profile))
        // Axum's extractor default is 2 MB; Go allows 10 MB avatars under the
        // global 40 MB body cap (enforced by the central router).
        .layer(DefaultBodyLimit::disable());

    DomainRoutes::new(public, protected).with_openapi(UserApi::openapi())
}
