//! `social` domain port of `backend/internal/domain/social`.
//!
//! Social reads `users`/`auths` directly through local row types, never through
//! separately owned auth/user domains. Public profiles reuse activity
//! models, streak computation and routine repositories.

pub mod dto;
mod http;
pub mod model;
pub mod repo;
pub mod service;
pub mod visibility;

pub use dto::{
    FollowResponse, FollowerItem, PublicActivityCard, PublicProfileResponse, PublicRoutineCard,
    PublicUserCard, SubscribeRequest, SubscriptionResponse,
};
pub use model::{Follow, Subscription};
pub use repo::{AuthRepository, FollowRepository, SubscriptionRepository, UserRepository};
pub use service::{FollowService, ProfileService, SubscriptionService};
pub use visibility::VisibilityService;

use crate::server::DomainRoutes;

/// Social routes (all JWT-protected).
pub fn routes() -> DomainRoutes {
    http::domain_routes()
}
