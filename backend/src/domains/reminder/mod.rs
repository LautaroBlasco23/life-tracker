//! `reminder` domain: one-time tasks with a completable window.
//!
//! Ports the original Go backend to axum + sqlx. Paths are relative
//! to `/api`; JWT is applied once by the central server. There is deliberately
//! no scheduler — the Go backend has none.

pub mod dto;
pub mod handlers;
pub mod model;
pub mod repository;
pub mod service;
mod support;

pub use handlers::routes;
pub use service::ReminderService;
