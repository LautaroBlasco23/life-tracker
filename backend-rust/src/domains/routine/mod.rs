//! `routine` domain port of `backend/internal/domain/routine`.
//!
//! Routines reuse the activity model/repository and the MongoDB record
//! repository owned by the activity module.

pub mod dto;
mod http;
pub mod model;
pub mod repo;
pub mod service;

pub use dto::{
    ActivityIdPosition, CreateRoutineRequest, RoutineActivityItem, RoutineResponse,
    UpdateRoutineRequest,
};
pub use model::{Routine, RoutineActivity};
pub use repo::{RoutineRepository, RoutineUpdates};
pub use service::{RoutineService, decorate_with_metadata};

use crate::server::DomainRoutes;

/// Routine routes (all JWT-protected).
pub fn routes() -> DomainRoutes {
    http::domain_routes()
}
