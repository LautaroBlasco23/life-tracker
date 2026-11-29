//! `time` domain: logged durations and aggregated statistics.
//!
//! Ports `backend/internal/domain/time` to axum + sqlx. Paths are relative to
//! `/api`; JWT is applied once by the central server.

pub mod dto;
pub mod filter;
pub mod handlers;
pub mod model;
pub mod repository;
pub mod service;
mod support;

pub use handlers::routes;
pub use service::TimeService;
