//! Shared application state and the domain routing contract.

use std::sync::Arc;

use axum::Router;
use mongodb::Database;
use sqlx::PgPool;
use utoipa::openapi::OpenApi;

use crate::auth::AuthConfig;
use crate::config::Config;
use crate::database::Connections;
use crate::infrastructure::{AppMetrics, ImageStore};
use crate::middleware::RateLimiter;

/// Per-process fixed-window limiters shared by all routes of a class, matching
/// Go's package-level `AuthRateLimit` / `EnumRateLimit` limiter instances.
#[derive(Debug, Clone)]
pub struct RateLimits {
    pub auth: Arc<RateLimiter>,
    pub enumeration: Arc<RateLimiter>,
}

impl RateLimits {
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            auth: RateLimiter::new(
                cfg.auth_rate_limit,
                crate::middleware::rate_limit::DEFAULT_WINDOW,
            ),
            enumeration: RateLimiter::new(
                cfg.enum_rate_limit,
                crate::middleware::rate_limit::DEFAULT_WINDOW,
            ),
        }
    }
}

/// Everything a domain handler may need. Cloned cheaply per request by axum.
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
    pub mongo: Database,
    pub images: Arc<ImageStore>,
    pub metrics: Arc<AppMetrics>,
    pub auth: AuthConfig,
    pub rate_limits: RateLimits,
}

impl AppState {
    pub fn new(
        config: Config,
        connections: Connections,
        images: Arc<ImageStore>,
        metrics: Arc<AppMetrics>,
        auth: AuthConfig,
    ) -> Self {
        let rate_limits = RateLimits::from_config(&config);
        Self {
            config: Arc::new(config),
            db: connections.postgres,
            mongo: connections.mongo,
            images,
            metrics,
            auth,
            rate_limits,
        }
    }
}

/// The contract every business domain implements.
///
/// A domain exposes a single `pub fn routes() -> DomainRoutes` returning:
///
/// * `public` — routes mounted under `/api` **without** authentication
///   (paths relative to `/api`, e.g. `/auth/login`);
/// * `protected` — routes mounted under `/api` with the JWT middleware applied
///   once by the central server;
/// * `openapi` — an optional utoipa document whose paths/schemas are merged
///   into the global spec. Build it with `#[derive(utoipa::OpenApi)]` and
///   `MyApi::openapi()`, or leave it empty.
///
/// Both routers use [`AppState`]; the central server applies state after
/// merging. Route paths must be disjoint between domains (axum panics on
/// duplicate method+path) and between `public` and `protected` within a
/// domain.
///
/// Router paths are relative to the `/api` nest (`/auth/login`). OpenAPI
/// path attributes are absolute (`/api/auth/login`) because the spec has no
/// base path.
#[derive(Clone)]
pub struct DomainRoutes {
    pub public: Router<AppState>,
    pub protected: Router<AppState>,
    pub openapi: OpenApi,
}

impl DomainRoutes {
    /// Build with an empty OpenAPI fragment.
    pub fn new(public: Router<AppState>, protected: Router<AppState>) -> Self {
        Self {
            public,
            protected,
            openapi: OpenApi::default(),
        }
    }

    /// Attach this domain's OpenAPI fragment.
    pub fn with_openapi(mut self, openapi: OpenApi) -> Self {
        self.openapi = openapi;
        self
    }
}
