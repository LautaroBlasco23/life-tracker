//! Foundation for the Life Tracker Rust backend.
//!
//! This crate deliberately contains infrastructure only: configuration,
//! database bootstrap, JWT plumbing, HTTP middleware, S3/secrets/metrics
//! adapters, the shared [`AppState`], and the [`DomainRoutes`] contract that
//! business domains implement. It mirrors `backend/` (the Go API), which
//! remains the behavioral baseline until each domain is ported.
//!
//! See `README.md` for the architecture and the domain contract.

pub mod auth;
pub mod config;
pub mod database;
pub mod domains;
pub mod infrastructure;
pub mod middleware;
pub mod server;
pub mod testing;

pub use auth::AuthConfig;
pub use config::Config;
pub use server::{AppState, DomainRoutes};
