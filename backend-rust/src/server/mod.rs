//! HTTP server: shared state, domain contract, health, OpenAPI and router.

pub mod domain;
pub mod health;
pub mod openapi;
pub mod rate_limit;
pub mod router;

pub use domain::{AppState, DomainRoutes, RateLimits};
pub use router::{build_router, metrics_router};
