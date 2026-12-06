//! OpenAPI foundation.
//!
//! Domains merge their own utoipa documents through
//! [`super::DomainRoutes::openapi`]. The global spec is served at
//! `/openapi.json` and Swagger UI at `/swagger-ui`.

use utoipa::OpenApi;
use utoipa::openapi::security::{Http, HttpAuthScheme, SecurityScheme};
use utoipa::openapi::{Components, Info, OpenApiBuilder};

use super::DomainRoutes;
use super::health::HealthResponse;

/// Foundation paths only; domains add theirs.
#[derive(OpenApi)]
#[openapi(paths(super::health::health), components(schemas(HealthResponse)))]
struct FoundationApi;

/// Base document with title/version and the bearer security scheme. Domain
/// fragments are merged on top; protected operations should declare
/// `security(("bearer_auth" = []))` in their `#[utoipa::path]` attributes.
pub fn base_openapi() -> utoipa::openapi::OpenApi {
    let components = Components::builder()
        .security_scheme(
            "bearer_auth",
            SecurityScheme::Http(
                Http::builder()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("JWT")
                    .build(),
            ),
        )
        .build();

    let foundation = FoundationApi::openapi();
    OpenApiBuilder::new()
        .info(Info::new("Life Tracker API", "0.1.0"))
        .components(Some(components))
        .build()
        .merge_from(foundation)
}

/// Merge the foundation document with every domain fragment.
pub fn build_openapi(domains: &[DomainRoutes]) -> utoipa::openapi::OpenApi {
    let mut document = base_openapi();
    for domain in domains {
        document.merge(domain.openapi.clone());
    }
    document
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_document_has_info_security_and_health() {
        let document = base_openapi();
        let json = serde_json::to_value(&document).unwrap();
        assert_eq!(json["info"]["title"], "Life Tracker API");
        assert_eq!(json["info"]["version"], "0.1.0");
        assert_eq!(
            json["components"]["securitySchemes"]["bearer_auth"]["scheme"],
            "bearer"
        );
        assert_eq!(
            json["components"]["securitySchemes"]["bearer_auth"]["bearerFormat"],
            "JWT"
        );
        assert!(json["paths"]["/health"].is_object());
    }

    #[test]
    fn domain_fragments_merge() {
        use utoipa::openapi::HttpMethod;

        let mut fragment = utoipa::openapi::OpenApi::default();
        fragment.paths.add_path_operation(
            "/api/example",
            vec![HttpMethod::Get],
            utoipa::openapi::path::Operation::new(),
        );
        let domain =
            DomainRoutes::new(axum::Router::new(), axum::Router::new()).with_openapi(fragment);
        let document = build_openapi(&[domain]);
        let json = serde_json::to_value(&document).unwrap();
        assert!(json["paths"]["/api/example"].is_object());
        assert!(json["paths"]["/health"].is_object());
    }
}
