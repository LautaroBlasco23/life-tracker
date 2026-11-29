//! `data` domain: full XLSX backup export and restore.
//!
//! Ports `backend/internal/domain/data` (controller, DTO, routes and the
//! workbook engine). The two protected routes are the exact Go registrations:
//!
//! * `GET  /api/users/me/data/export`
//! * `POST /api/users/me/data/import`
//!
//! Paths are relative to `/api` for the router and absolute for OpenAPI. The
//! central server applies JWT once, so the handlers do not add auth
//! middleware.

mod backup_service;
mod calendar;
mod controller;
mod dto;
mod import_service;
mod model;
mod schema;
mod values;
mod workbook;

use axum::Router;
use axum::routing::{get, post};
use utoipa::OpenApi;

use crate::server::{AppState, DomainRoutes};

#[derive(OpenApi)]
#[openapi(
    paths(controller::export_data, controller::import_data),
    components(schemas(
        dto::RestoreCounts,
        dto::RestoreResponse,
        dto::ErrorResponse,
        dto::ImportBackupForm,
        dto::WorkbookBinary,
    ))
)]
struct DataApi;

/// Register the data export/import endpoints on the protected router.
pub fn routes() -> DomainRoutes {
    let protected = Router::new()
        .route("/users/me/data/export", get(controller::export_data))
        .route("/users/me/data/import", post(controller::import_data));

    DomainRoutes::new(Router::<AppState>::new(), protected).with_openapi(DataApi::openapi())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openapi_documents_both_endpoints_and_binary_payloads() {
        let document = DataApi::openapi();
        let json = serde_json::to_value(&document).unwrap();

        let export = &json["paths"]["/api/users/me/data/export"]["get"];
        assert!(export.is_object(), "export path missing");
        assert_eq!(export["security"][0]["bearer_auth"], serde_json::json!([]));
        assert_eq!(
            export["responses"]["200"]["content"]["application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"]
                ["schema"]["$ref"],
            "#/components/schemas/WorkbookBinary"
        );
        assert_eq!(
            json["components"]["schemas"]["WorkbookBinary"]["type"],
            "string"
        );
        assert_eq!(
            json["components"]["schemas"]["WorkbookBinary"]["format"],
            "binary"
        );

        let import = &json["paths"]["/api/users/me/data/import"]["post"];
        assert!(import.is_object(), "import path missing");
        assert_eq!(
            import["requestBody"]["content"]["multipart/form-data"]["schema"]["$ref"],
            "#/components/schemas/ImportBackupForm"
        );
        assert_eq!(
            json["components"]["schemas"]["ImportBackupForm"]["properties"]["file"]["format"],
            "binary"
        );
    }

    #[test]
    fn routes_are_protected_only() {
        let domain = routes();
        assert!(!domain.public.has_routes());
        assert!(domain.protected.has_routes());
    }
}
