//! `calendar` domain: materialized weekly recurring events.
//!
//! Ports `backend/internal/domain/calendar` (controller/service/repository/
//! model/dto) to axum + sqlx. Paths are relative to `/api`; JWT is applied once
//! by the central server, so handlers only take [`AuthenticatedUser`].
//!
//! [`AuthenticatedUser`]: crate::auth::AuthenticatedUser

pub mod dto;
pub mod handlers;
pub mod model;
pub mod recurrence;
pub mod repository;
pub mod service;
mod support;

pub use handlers::routes;
pub use service::CalendarService;
