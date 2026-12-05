//! HTTP middleware, ordered to match the Go router:
//!
//! RequestID → RequestLogger → Recovery → SecurityHeaders → CORS →
//! BodySizeLimit → Timezone → Prometheus.
//!
//! The server applies them with `Router::layer` in reverse order (CORS sits
//! outside the Rust body-limit layer so 413 responses keep CORS headers; see
//! `server::router`).

pub mod auth;
pub mod context;
pub mod cors;
pub mod prometheus;
pub mod rate_limit;
pub mod recovery;
pub mod request_id;
pub mod request_logger;
pub mod security_headers;
pub mod timezone;

pub use auth::jwt_auth_middleware;
pub use context::{REQUEST_ID_HEADER, RequestContext};
pub use cors::{CorsPolicy, cors_middleware};
pub use prometheus::prometheus_middleware;
pub use rate_limit::{RateLimitDecision, RateLimiter};
pub use recovery::recovery_middleware;
pub use request_id::request_id_middleware;
pub use request_logger::request_logger_middleware;
pub use security_headers::security_headers_middleware;
pub use timezone::{Timezone, timezone_middleware};
