//! `sticky_note` domain.
//!
//! Ports `backend/internal/domain/sticky-note`. All five routes are
//! JWT-protected and mounted under `/api`:
//!
//! | Method | Path | Handler |
//! |---|---|---|
//! | POST | `/api/sticky-notes` | create (title and/or description) |
//! | GET | `/api/sticky-notes` | list newest-first with `count` |
//! | GET | `/api/sticky-notes/{id}` | get |
//! | PUT | `/api/sticky-notes/{id}` | partial update |
//! | DELETE | `/api/sticky-notes/{id}` | soft delete |

use axum::Router;
use axum::routing::get;
use utoipa::OpenApi;

use crate::server::DomainRoutes;

mod controller;
pub mod dto;
pub mod model;
pub mod repository;
pub mod service;

#[derive(OpenApi)]
#[openapi(
    paths(
        controller::create_sticky_note,
        controller::get_sticky_notes,
        controller::get_sticky_note,
        controller::update_sticky_note,
        controller::delete_sticky_note,
    ),
    components(schemas(
        dto::CreateStickyNoteRequest,
        dto::UpdateStickyNoteRequest,
        dto::StickyNoteResponse,
        dto::StickyNoteResponseEnvelope,
        dto::StickyNoteListResponse,
        dto::StickyNoteMessageResponse,
    ))
)]
struct StickyNoteApi;

pub fn routes() -> DomainRoutes {
    let protected = Router::new()
        .route(
            "/sticky-notes",
            get(controller::get_sticky_notes).post(controller::create_sticky_note),
        )
        .route(
            "/sticky-notes/{id}",
            get(controller::get_sticky_note)
                .put(controller::update_sticky_note)
                .delete(controller::delete_sticky_note),
        );

    DomainRoutes::new(Router::new(), protected).with_openapi(StickyNoteApi::openapi())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openapi_covers_all_five_routes() {
        let document = StickyNoteApi::openapi();
        let paths = &document.paths.paths;
        // Two unique path templates carry the five operations.
        assert_eq!(paths.len(), 2);

        let collection = &paths["/api/sticky-notes"];
        assert!(collection.get.is_some());
        assert!(collection.post.is_some());

        let item = &paths["/api/sticky-notes/{id}"];
        assert!(item.get.is_some());
        assert!(item.put.is_some());
        assert!(item.delete.is_some());
    }

    #[test]
    fn routes_are_protected_only() {
        let routes = routes();
        assert!(!routes.public.has_routes());
        assert!(routes.protected.has_routes());
    }
}
