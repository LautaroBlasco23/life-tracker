//! `note_group` domain.
//!
//! Ports `backend/internal/domain/note-group`. All six routes are
//! JWT-protected and mounted under `/api`:
//!
//! | Method | Path | Handler |
//! |---|---|---|
//! | POST | `/api/note-groups` | create |
//! | GET | `/api/note-groups` | list (ordered by position) |
//! | GET | `/api/note-groups/{id}` | get |
//! | PUT | `/api/note-groups/{id}` | rename |
//! | POST | `/api/note-groups/reorder` | bulk position updates |
//! | DELETE | `/api/note-groups/{id}` | soft delete + unassign notes |

use axum::Router;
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
        controller::create_note_group,
        controller::get_note_groups,
        controller::get_note_group,
        controller::update_note_group,
        controller::reorder_note_groups,
        controller::delete_note_group,
    ),
    components(schemas(
        dto::CreateNoteGroupRequest,
        dto::UpdateNoteGroupRequest,
        dto::NoteGroupPositionItem,
        dto::ReorderNoteGroupsRequest,
        dto::NoteGroupResponse,
        dto::NoteGroupResponseEnvelope,
        dto::NoteGroupListResponse,
        dto::NoteGroupMessageResponse,
    ))
)]
struct NoteGroupApi;

pub fn routes() -> DomainRoutes {
    let protected = Router::new()
        .route(
            "/note-groups",
            get(controller::get_note_groups).post(controller::create_note_group),
        )
        .route(
            "/note-groups/reorder",
            post(controller::reorder_note_groups),
        )
        .route(
            "/note-groups/{id}",
            get(controller::get_note_group)
                .put(controller::update_note_group)
                .delete(controller::delete_note_group),
        );

    DomainRoutes::new(Router::new(), protected).with_openapi(NoteGroupApi::openapi())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openapi_covers_all_six_routes() {
        let document = NoteGroupApi::openapi();
        let paths = &document.paths.paths;
        // Three unique path templates carry the six operations.
        assert_eq!(paths.len(), 3);

        let collection = &paths["/api/note-groups"];
        assert!(collection.get.is_some());
        assert!(collection.post.is_some());

        let item = &paths["/api/note-groups/{id}"];
        assert!(item.get.is_some());
        assert!(item.put.is_some());
        assert!(item.delete.is_some());

        assert!(paths["/api/note-groups/reorder"].post.is_some());
    }

    #[test]
    fn routes_are_protected_only() {
        let routes = routes();
        assert!(!routes.public.has_routes());
        assert!(routes.protected.has_routes());
    }
}
