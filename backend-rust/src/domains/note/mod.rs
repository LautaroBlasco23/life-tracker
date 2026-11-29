//! `note` domain.
//!
//! Ports `backend/internal/domain/note`. All seven routes are JWT-protected and
//! mounted under `/api` by the central server:
//!
//! | Method | Path | Handler |
//! |---|---|---|
//! | POST | `/api/notes` | create |
//! | GET | `/api/notes` | list (`?q=`) |
//! | GET | `/api/notes/{id}` | get |
//! | PUT | `/api/notes/{id}` | partial update |
//! | POST | `/api/notes/reorder` | bulk position/group assignment |
//! | POST | `/api/notes/images` | multipart image upload |
//! | DELETE | `/api/notes/{id}` | soft delete |
//!
//! Note images are stored through [`crate::server::AppState::images`]; the
//! handler never writes note rows for uploads.

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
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
        controller::create_note,
        controller::get_notes,
        controller::get_note,
        controller::update_note,
        controller::reorder_notes,
        controller::upload_note_image,
        controller::delete_note,
    ),
    components(schemas(
        dto::CreateNoteRequest,
        dto::UpdateNoteRequest,
        dto::NotePositionItem,
        dto::ReorderNotesRequest,
        dto::NoteFilter,
        dto::NoteResponse,
        dto::NoteResponseEnvelope,
        dto::NoteListResponse,
        dto::NoteMessageResponse,
        dto::NoteImageData,
        dto::NoteImageResponse,
        dto::UploadNoteImageBody,
    ))
)]
struct NoteApi;

/// Note routes. The image upload lives on its own router so axum's default
/// 2 MB extractor limit is disabled there; the global 40 MB body limit (Go's
/// `MAX_BODY_BYTES`) still applies in production, and the service enforces the
/// 10 MB image cap with the same message as Go.
pub fn routes() -> DomainRoutes {
    let upload = Router::new()
        .route("/notes/images", post(controller::upload_note_image))
        .layer(DefaultBodyLimit::disable());

    let protected = Router::new()
        .route(
            "/notes",
            get(controller::get_notes).post(controller::create_note),
        )
        .route("/notes/reorder", post(controller::reorder_notes))
        .route(
            "/notes/{id}",
            get(controller::get_note)
                .put(controller::update_note)
                .delete(controller::delete_note),
        )
        .merge(upload);

    DomainRoutes::new(Router::new(), protected).with_openapi(NoteApi::openapi())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openapi_covers_all_seven_routes() {
        let document = NoteApi::openapi();
        let paths = &document.paths.paths;
        // Four unique path templates carry the seven operations.
        assert_eq!(paths.len(), 4);

        let collection = &paths["/api/notes"];
        assert!(collection.get.is_some());
        assert!(collection.post.is_some());

        let item = &paths["/api/notes/{id}"];
        assert!(item.get.is_some());
        assert!(item.put.is_some());
        assert!(item.delete.is_some());

        assert!(paths["/api/notes/reorder"].post.is_some());
        assert!(paths["/api/notes/images"].post.is_some());
    }

    #[test]
    fn routes_are_protected_only() {
        let routes = routes();
        assert!(!routes.public.has_routes());
        assert!(routes.protected.has_routes());
    }
}
