//! Social HTTP handlers, envelopes and OpenAPI fragment.

use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Serialize;
use utoipa::{OpenApi, ToSchema};

use crate::auth::AuthenticatedUser;
use crate::domains::activity::error_response;
use crate::infrastructure::pagination::{Page, Pagination};
use crate::server::{AppState, DomainRoutes};

use super::dto::{
    FollowResponse, FollowerItem, FollowerPage, PublicActivityCard, PublicProfileResponse,
    PublicRoutineCard, PublicUserCard, SubscribeRequest, SubscriptionResponse,
    subscribe_request_is_valid,
};
use super::service::{FollowService, ProfileService, SubscriptionService};

#[derive(Debug, Serialize, ToSchema)]
pub struct SocialErrorResponse {
    pub error: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SocialMessageEnvelope {
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FollowEnvelope {
    pub data: FollowResponse,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FollowerListEnvelope {
    pub data: Vec<FollowerItem>,
    pub count: u64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FollowerPageEnvelope {
    pub data: FollowerPage,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SubscriptionEnvelope {
    pub data: SubscriptionResponse,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SubscriptionListEnvelope {
    pub data: Vec<SubscriptionResponse>,
    pub count: u64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ProfileEnvelope {
    pub data: PublicProfileResponse,
}

fn parse_query(raw: Option<String>) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    if let Some(raw) = raw {
        for (key, value) in url::form_urlencoded::parse(raw.as_bytes()) {
            map.entry(key.into_owned()).or_insert(value.into_owned());
        }
    }
    map
}

fn parse_follower_id(raw: &str) -> Result<i64, Box<Response>> {
    raw.parse::<u32>().map(i64::from).map_err(|_| {
        Box::new(error_response(
            StatusCode::BAD_REQUEST,
            "Invalid follower ID",
        ))
    })
}

fn parse_subscription_id(raw: &str) -> Result<i64, Box<Response>> {
    raw.parse::<u32>().map(i64::from).map_err(|_| {
        Box::new(error_response(
            StatusCode::BAD_REQUEST,
            "Invalid subscription ID",
        ))
    })
}

pub async fn follow(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(username): Path<String>,
) -> Response {
    match FollowService::new(state.db.clone())
        .follow(user.user_id, &username)
        .await
    {
        Ok(response) => (StatusCode::OK, Json(FollowEnvelope { data: response })).into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

pub async fn unfollow(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(username): Path<String>,
) -> Response {
    match FollowService::new(state.db.clone())
        .unfollow(user.user_id, &username)
        .await
    {
        Ok(()) => (
            StatusCode::OK,
            Json(SocialMessageEnvelope {
                message: "Unfollowed successfully".into(),
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

pub async fn get_pending_requests(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Response {
    match FollowService::new(state.db.clone())
        .get_pending_requests(user.user_id)
        .await
    {
        Ok(items) => {
            let count = items.len() as u64;
            (
                StatusCode::OK,
                Json(FollowerListEnvelope { data: items, count }),
            )
                .into_response()
        }
        Err(err) => error_response(StatusCode::INTERNAL_SERVER_ERROR, err.0),
    }
}

pub async fn accept_follow(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(follower_id): Path<String>,
) -> Response {
    let follower_id = match parse_follower_id(&follower_id) {
        Ok(id) => id,
        Err(response) => return *response,
    };
    match FollowService::new(state.db.clone())
        .accept_follow(user.user_id, follower_id)
        .await
    {
        Ok(()) => (
            StatusCode::OK,
            Json(SocialMessageEnvelope {
                message: "Follow request accepted".into(),
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

pub async fn reject_follow(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(follower_id): Path<String>,
) -> Response {
    let follower_id = match parse_follower_id(&follower_id) {
        Ok(id) => id,
        Err(response) => return *response,
    };
    match FollowService::new(state.db.clone())
        .reject_follow(user.user_id, follower_id)
        .await
    {
        Ok(()) => (
            StatusCode::OK,
            Json(SocialMessageEnvelope {
                message: "Follow request rejected".into(),
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

pub async fn get_followers(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(username): Path<String>,
    RawQuery(raw): RawQuery,
) -> Response {
    let params = Pagination::from_query_map(&parse_query(raw));
    match FollowService::new(state.db.clone())
        .get_followers(user.user_id, &username, params.limit, params.offset)
        .await
    {
        Ok((items, total)) => {
            let page = Page::new(Some(items), total, params);
            (
                StatusCode::OK,
                Json(FollowerPageEnvelope {
                    data: FollowerPage::from_page(page),
                }),
            )
                .into_response()
        }
        Err(err) => error_response(StatusCode::FORBIDDEN, err.0),
    }
}

pub async fn get_following(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(username): Path<String>,
    RawQuery(raw): RawQuery,
) -> Response {
    let params = Pagination::from_query_map(&parse_query(raw));
    match FollowService::new(state.db.clone())
        .get_following(user.user_id, &username, params.limit, params.offset)
        .await
    {
        Ok((items, total)) => {
            let page = Page::new(Some(items), total, params);
            (
                StatusCode::OK,
                Json(FollowerPageEnvelope {
                    data: FollowerPage::from_page(page),
                }),
            )
                .into_response()
        }
        Err(err) => error_response(StatusCode::FORBIDDEN, err.0),
    }
}

pub async fn subscribe(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Bytes,
) -> Response {
    let Ok(req) = serde_json::from_slice::<SubscribeRequest>(&body) else {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    };
    if !subscribe_request_is_valid(&req) {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    }

    match SubscriptionService::new(state.db.clone())
        .subscribe(user.user_id, &req)
        .await
    {
        Ok(response) => (
            StatusCode::CREATED,
            Json(SubscriptionEnvelope { data: response }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

pub async fn get_my_subscriptions(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Response {
    match SubscriptionService::new(state.db.clone())
        .get_my_subscriptions(user.user_id)
        .await
    {
        Ok(subs) => {
            let count = subs.len() as u64;
            (
                StatusCode::OK,
                Json(SubscriptionListEnvelope { data: subs, count }),
            )
                .into_response()
        }
        Err(err) => error_response(StatusCode::INTERNAL_SERVER_ERROR, err.0),
    }
}

pub async fn unsubscribe(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Response {
    let subscription_id = match parse_subscription_id(&id) {
        Ok(id) => id,
        Err(response) => return *response,
    };
    match SubscriptionService::new(state.db.clone())
        .unsubscribe(user.user_id, subscription_id)
        .await
    {
        Ok(()) => (
            StatusCode::OK,
            Json(SocialMessageEnvelope {
                message: "Unsubscribed successfully".into(),
            }),
        )
            .into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.0),
    }
}

pub async fn get_user_profile(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(username): Path<String>,
) -> Response {
    match ProfileService::new(state.db.clone(), &state.mongo)
        .get_public_profile(user.user_id, &username)
        .await
    {
        Ok(profile) => (StatusCode::OK, Json(ProfileEnvelope { data: profile })).into_response(),
        Err(err) => error_response(StatusCode::NOT_FOUND, err.0),
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(
        follow_doc,
        unfollow_doc,
        get_pending_requests_doc,
        accept_follow_doc,
        reject_follow_doc,
        get_followers_doc,
        get_following_doc,
        subscribe_doc,
        get_my_subscriptions_doc,
        unsubscribe_doc,
        get_user_profile_doc,
    ),
    components(schemas(
        FollowResponse,
        SubscribeRequest,
        SubscriptionResponse,
        FollowerItem,
        FollowerPage,
        PublicUserCard,
        PublicRoutineCard,
        PublicActivityCard,
        PublicProfileResponse,
        SocialErrorResponse,
        SocialMessageEnvelope,
        FollowEnvelope,
        FollowerListEnvelope,
        FollowerPageEnvelope,
        SubscriptionEnvelope,
        SubscriptionListEnvelope,
        ProfileEnvelope,
    ))
)]
struct SocialApi;

pub fn protected_router() -> Router<AppState> {
    Router::new()
        .route("/follows/{username}", post(follow).delete(unfollow))
        .route("/follows/pending", get(get_pending_requests))
        .route("/follows/pending/{followerId}/accept", post(accept_follow))
        .route("/follows/pending/{followerId}/reject", post(reject_follow))
        .route("/users/{username}/profile", get(get_user_profile))
        .route("/users/{username}/followers", get(get_followers))
        .route("/users/{username}/following", get(get_following))
        .route("/subscriptions", post(subscribe).get(get_my_subscriptions))
        .route("/subscriptions/{id}", delete(unsubscribe))
}

pub fn openapi() -> utoipa::openapi::OpenApi {
    SocialApi::openapi()
}

#[utoipa::path(
    post,
    path = "/api/follows/{username}",
    params(("username" = String, Path, description = "Target username")),
    responses(
        (status = 200, description = "Follow relationship", body = FollowEnvelope),
        (status = 400, description = "Invalid request", body = SocialErrorResponse),
        (status = 401, description = "Unauthorized", body = SocialErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "social"
)]
#[allow(dead_code)]
fn follow_doc() {}

#[utoipa::path(
    delete,
    path = "/api/follows/{username}",
    params(("username" = String, Path, description = "Target username")),
    responses(
        (status = 200, description = "Unfollowed", body = SocialMessageEnvelope),
        (status = 400, description = "Invalid request", body = SocialErrorResponse),
        (status = 401, description = "Unauthorized", body = SocialErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "social"
)]
#[allow(dead_code)]
fn unfollow_doc() {}

#[utoipa::path(
    get,
    path = "/api/follows/pending",
    responses(
        (status = 200, description = "Pending follow requests", body = FollowerListEnvelope),
        (status = 401, description = "Unauthorized", body = SocialErrorResponse),
        (status = 500, description = "Server error", body = SocialErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "social"
)]
#[allow(dead_code)]
fn get_pending_requests_doc() {}

#[utoipa::path(
    post,
    path = "/api/follows/pending/{followerId}/accept",
    params(("followerId" = String, Path, description = "Follower user ID")),
    responses(
        (status = 200, description = "Follow request accepted", body = SocialMessageEnvelope),
        (status = 400, description = "Invalid request", body = SocialErrorResponse),
        (status = 401, description = "Unauthorized", body = SocialErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "social"
)]
#[allow(dead_code)]
fn accept_follow_doc() {}

#[utoipa::path(
    post,
    path = "/api/follows/pending/{followerId}/reject",
    params(("followerId" = String, Path, description = "Follower user ID")),
    responses(
        (status = 200, description = "Follow request rejected", body = SocialMessageEnvelope),
        (status = 400, description = "Invalid request", body = SocialErrorResponse),
        (status = 401, description = "Unauthorized", body = SocialErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "social"
)]
#[allow(dead_code)]
fn reject_follow_doc() {}

#[utoipa::path(
    get,
    path = "/api/users/{username}/followers",
    params(
        ("username" = String, Path, description = "Target username"),
        ("limit" = Option<i64>, Query, description = "Page size (default 25, max 100)"),
        ("offset" = Option<i64>, Query, description = "Page offset"),
    ),
    responses(
        (status = 200, description = "Followers page", body = FollowerPageEnvelope),
        (status = 401, description = "Unauthorized", body = SocialErrorResponse),
        (status = 403, description = "Access denied", body = SocialErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "social"
)]
#[allow(dead_code)]
fn get_followers_doc() {}

#[utoipa::path(
    get,
    path = "/api/users/{username}/following",
    params(
        ("username" = String, Path, description = "Target username"),
        ("limit" = Option<i64>, Query, description = "Page size (default 25, max 100)"),
        ("offset" = Option<i64>, Query, description = "Page offset"),
    ),
    responses(
        (status = 200, description = "Following page", body = FollowerPageEnvelope),
        (status = 401, description = "Unauthorized", body = SocialErrorResponse),
        (status = 403, description = "Access denied", body = SocialErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "social"
)]
#[allow(dead_code)]
fn get_following_doc() {}

#[utoipa::path(
    post,
    path = "/api/subscriptions",
    request_body = SubscribeRequest,
    responses(
        (status = 201, description = "Subscribed", body = SubscriptionEnvelope),
        (status = 400, description = "Invalid request", body = SocialErrorResponse),
        (status = 401, description = "Unauthorized", body = SocialErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "social"
)]
#[allow(dead_code)]
fn subscribe_doc() {}

#[utoipa::path(
    get,
    path = "/api/subscriptions",
    responses(
        (status = 200, description = "Subscriptions", body = SubscriptionListEnvelope),
        (status = 401, description = "Unauthorized", body = SocialErrorResponse),
        (status = 500, description = "Server error", body = SocialErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "social"
)]
#[allow(dead_code)]
fn get_my_subscriptions_doc() {}

#[utoipa::path(
    delete,
    path = "/api/subscriptions/{id}",
    params(("id" = String, Path, description = "Subscription ID")),
    responses(
        (status = 200, description = "Unsubscribed", body = SocialMessageEnvelope),
        (status = 400, description = "Invalid request", body = SocialErrorResponse),
        (status = 401, description = "Unauthorized", body = SocialErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "social"
)]
#[allow(dead_code)]
fn unsubscribe_doc() {}

#[utoipa::path(
    get,
    path = "/api/users/{username}/profile",
    params(("username" = String, Path, description = "Target username")),
    responses(
        (status = 200, description = "Public profile", body = ProfileEnvelope),
        (status = 401, description = "Unauthorized", body = SocialErrorResponse),
        (status = 404, description = "User not found", body = SocialErrorResponse),
    ),
    security(("bearer_auth" = [])),
    tag = "social"
)]
#[allow(dead_code)]
fn get_user_profile_doc() {}

pub fn domain_routes() -> DomainRoutes {
    DomainRoutes::new(Router::<AppState>::new(), protected_router()).with_openapi(openapi())
}
