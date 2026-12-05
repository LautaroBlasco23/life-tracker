//! Domain registry.
//!
//! Every Go domain already has a module here with an empty [`routes`]
//! placeholder. Implementers replace files **inside their own module
//! directory** only; this central registry and `Cargo.toml` are complete and
//! must not be edited by domain agents.
//!
//! Each module exposes exactly:
//!
//! ```ignore
//! pub fn routes() -> DomainRoutes {
//!     let public = Router::new()
//!         .route("/auth/login", post(login));
//!     let protected = Router::new()
//!         .route("/auth/password", put(update_password));
//!     DomainRoutes::new(public, protected).with_openapi(AuthApi::openapi())
//! }
//! ```
//!
//! Paths are relative to `/api` (`/auth/login`, not `/api/auth/login`).
//! Public and protected route sets must be disjoint, and no two domains may
//! register the same method+path (axum panics otherwise). Protected handlers
//! receive the authenticated user with the `AuthenticatedUser` extractor.

use crate::server::DomainRoutes;

pub mod activity;
pub mod auth;
pub mod calendar;
pub mod data;
pub mod finance;
pub mod note;
pub mod note_group;
pub mod reminder;
pub mod routine;
pub mod social;
pub mod sticky_note;
pub mod time;
pub mod user;

/// All registered domains, in the same order as the Go router's `/api` group.
///
/// The modules are placeholders (empty routers) until each domain is ported.
pub fn all() -> Vec<DomainRoutes> {
    vec![
        activity::routes(),
        auth::routes(),
        calendar::routes(),
        data::routes(),
        finance::routes(),
        note::routes(),
        note_group::routes(),
        reminder::routes(),
        routine::routes(),
        social::routes(),
        sticky_note::routes(),
        time::routes(),
        user::routes(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_is_mergeable() {
        let domains = all();
        assert_eq!(domains.len(), 13);

        // Merging the registry must not panic or produce duplicate paths.
        let merged = domains.into_iter().fold(
            axum::Router::<crate::server::AppState>::new(),
            |acc, domain| acc.merge(domain.public).merge(domain.protected),
        );
        let _ = merged;
    }
}
