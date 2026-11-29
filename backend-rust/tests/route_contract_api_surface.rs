//! Cross-backend route contract: the Rust OpenAPI surface must be exactly the
//! Go production route inventory.
//!
//! The Go API is still the behavioral baseline. `backend/tests/e2e/route_contract_test.go`
//! keeps `backend/endpoints/service.json` aligned with the Go router; this test
//! closes the loop by comparing the merged Rust document against the Go route
//! registrations themselves (method + path + public/protected placement).
//!
//! Why the Go `routes/*.go` files and not the per-domain endpoint JSON:
//! those JSON files are descriptive and incomplete (several Go registrations
//! have no entry), while the registration files carry the exact HTTP methods.
//! `service.json` is only a path-shaped inventory, so it cannot prove methods.
//!
//! Comparison is shape-based: Gin's `:id` and utoipa/axum's `{id}` both
//! normalize to `{param}`, exactly like the Go contract test. Operational
//! routes are handled explicitly:
//!
//! * `/health` is documented by the foundation spec and asserted present;
//! * `/openapi.json` and `/swagger-ui` are served by the docs router but are
//!   not API operations, so they must not appear in the document;
//! * `/metrics` lives on the separate internal metrics router
//!   (`server::router::metrics_router`) and is intentionally undocumented.
//!
//! This test reads repository files only. It needs no database and no network.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use life_tracker_backend::domains;
use life_tracker_backend::server::openapi::build_openapi;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

/// One HTTP operation: uppercase method + normalized path.
type Op = (String, String);

/// Go registers 95 `/api` operations across 13 domains. Pinning the count
/// makes an empty or partially merged OpenAPI fragment fail loudly instead of
/// matching an equally empty expectation.
const EXPECTED_API_OPERATIONS: usize = 95;

/// The only `/api` operations Go mounts without JWT. Everything else is
/// protected (registered inside the `protected` group in `server/router.go`).
const EXPECTED_PUBLIC_OPERATIONS: &[(&str, &str)] = &[
    ("POST", "/api/auth/register"),
    ("POST", "/api/auth/login"),
    ("POST", "/api/auth/refresh"),
    ("GET", "/api/users/check-username"),
    ("GET", "/api/users/check-email"),
];

const API_METHODS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "options", "trace",
];

#[derive(Debug, Clone)]
struct GoRoute {
    method: String,
    path: String,
    public: bool,
    source: String,
}

#[derive(Deserialize)]
struct ServiceDocument {
    routes: Vec<String>,
}

fn normalize_segment(segment: &str) -> &str {
    if segment.starts_with(':') || (segment.starts_with('{') && segment.ends_with('}')) {
        "{param}"
    } else {
        segment
    }
}

fn normalize_path(path: &str) -> String {
    let trimmed = path.trim_matches('/');
    let segments: Vec<&str> = trimmed.split('/').map(normalize_segment).collect();
    format!("/{}", segments.join("/"))
}

fn render(ops: &BTreeSet<Op>) -> String {
    ops.iter()
        .map(|(method, path)| format!("  {method} {path}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn repo_backend_dir() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .expect("backend-rust must live inside the repository root")
        .join("backend")
}

/// Parse the Go route registrations, which are the authoritative method/path
/// inventory. Function names decide the protection group, mirroring
/// `server/router.go`: only `RegisterAuthRoutes` and `RegisterPublicUserRoutes`
/// are reached outside the JWT `protected` group.
fn go_route_inventory() -> Vec<GoRoute> {
    let domain_root = repo_backend_dir().join("internal/domain");
    assert!(
        domain_root.is_dir(),
        "Go domain sources not found at {}; this contract test must run inside \
         the life-tracker monorepo",
        domain_root.display()
    );

    let mut files = Vec::new();
    for entry in fs::read_dir(&domain_root).expect("read Go domain directory") {
        let domain_dir = entry.expect("read domain entry").path();
        let routes_dir = domain_dir.join("routes");
        if !routes_dir.is_dir() {
            continue;
        }
        for file in fs::read_dir(&routes_dir).expect("read Go routes directory") {
            let path = file.expect("read routes entry").path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("go") {
                files.push(path);
            }
        }
    }
    files.sort();
    assert_eq!(
        files.len(),
        13,
        "expected one Go routes file per domain, found: {files:#?}"
    );

    let function_re = Regex::new(r"^func\s+(\w+)\s*\(").unwrap();
    let register_function_re = Regex::new(r"^Register\w+Routes$").unwrap();
    let group_re = Regex::new(r#"^(\w+)\s*:=\s*router\.Group\(\s*"([^"]*)""#).unwrap();
    let route_re =
        Regex::new(r#"^(\w+)\.(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS)\(\s*"([^"]*)""#).unwrap();

    let mut routes = Vec::new();
    let mut seen = BTreeSet::new();
    let mut unattributed = Vec::new();

    for file in files {
        let source = file.display().to_string();
        let contents = fs::read_to_string(&file).expect("read Go routes file");
        let mut current_function: Option<String> = None;
        let mut groups: BTreeMap<String, String> = BTreeMap::new();

        for (index, raw) in contents.lines().enumerate() {
            let line = raw.trim();
            let line_number = index + 1;

            if let Some(captures) = function_re.captures(line) {
                let name = captures[1].to_string();
                groups.clear();
                current_function = register_function_re.is_match(&name).then_some(name);
                continue;
            }

            let Some(function) = current_function.as_deref() else {
                // Never let a renamed registration function drop operations
                // from the inventory silently.
                if route_re.is_match(line) {
                    unattributed.push(format!("{source}:{line_number}: {line}"));
                }
                continue;
            };

            if let Some(captures) = group_re.captures(line) {
                groups.insert(captures[1].to_string(), captures[2].to_string());
                continue;
            }

            let Some(captures) = route_re.captures(line) else {
                continue;
            };
            let receiver = &captures[1];
            let prefix = groups.get(receiver).unwrap_or_else(|| {
                panic!(
                    "{source}:{line_number}: route uses unknown group `{receiver}` in {function}"
                )
            });
            let subpath = &captures[3];
            let path = if subpath.is_empty() {
                format!("/api{prefix}")
            } else {
                format!("/api{prefix}{subpath}")
            };

            assert!(
                path.starts_with("/api/"),
                "{source}:{line_number}: unexpected non-/api route {path}"
            );

            let route = GoRoute {
                method: captures[2].to_string(),
                path,
                public: matches!(function, "RegisterAuthRoutes" | "RegisterPublicUserRoutes"),
                source: format!("{source}:{line_number}"),
            };

            let key = (route.method.clone(), normalize_path(&route.path));
            assert!(
                seen.insert(key.clone()),
                "Go registers duplicate operation {} {} (second at {})",
                key.0,
                key.1,
                route.source
            );
            routes.push(route);
        }
    }

    assert!(
        unattributed.is_empty(),
        "route registrations outside a recognized `Register*Routes` function:\n{}",
        unattributed.join("\n")
    );

    routes
}

fn go_operations(routes: &[GoRoute]) -> BTreeMap<Op, bool> {
    routes
        .iter()
        .map(|route| {
            (
                (route.method.clone(), normalize_path(&route.path)),
                route.public,
            )
        })
        .collect()
}

/// Build the Rust surface exactly as `server::router::build_router` does:
/// `domains::all()` merged into one utoipa document.
fn rust_surface() -> (BTreeMap<Op, bool>, BTreeSet<String>) {
    let document = build_openapi(&domains::all());
    let json = serde_json::to_value(&document).expect("OpenAPI document must serialize");

    let paths = json
        .get("paths")
        .and_then(Value::as_object)
        .expect("OpenAPI document must have paths");

    let mut operations = BTreeMap::new();
    let mut non_api_paths = BTreeSet::new();

    for (path, path_item) in paths {
        let normalized = normalize_path(path);
        if !normalized.starts_with("/api/") {
            non_api_paths.insert(normalized);
            continue;
        }

        let Some(methods) = path_item.as_object() else {
            panic!("OpenAPI path item for {path} is not an object");
        };
        for (method, operation) in methods {
            if !API_METHODS.contains(&method.as_str()) {
                continue;
            }
            let protected = operation
                .get("security")
                .and_then(Value::as_array)
                .map(|requirements| {
                    requirements
                        .iter()
                        .any(|requirement| requirement.get("bearer_auth").is_some())
                })
                .unwrap_or(false);

            operations.insert((method.to_ascii_uppercase(), normalized.clone()), protected);
        }
    }

    (operations, non_api_paths)
}

#[test]
fn route_contract_go_inventory_is_complete() {
    let routes = go_route_inventory();
    assert_eq!(
        routes.len(),
        EXPECTED_API_OPERATIONS,
        "Go route inventory changed; update the Rust port and this expectation together"
    );

    let operations = go_operations(&routes);
    assert_eq!(
        operations.len(),
        EXPECTED_API_OPERATIONS,
        "duplicate method+path in the Go route inventory"
    );

    let public: BTreeSet<Op> = operations
        .iter()
        .filter(|(_, is_public)| **is_public)
        .map(|(operation, _)| operation.clone())
        .collect();
    let expected_public: BTreeSet<Op> = EXPECTED_PUBLIC_OPERATIONS
        .iter()
        .map(|(method, path)| (method.to_string(), path.to_string()))
        .collect();
    assert_eq!(
        public, expected_public,
        "Go public route set drifted from the documented exceptions"
    );

    // Guard the parser above against the path-only release artifact: Go's
    // route_contract_test.go already enforces this equality on the Go side.
    let service_path = repo_backend_dir().join("endpoints/service.json");
    let raw = fs::read_to_string(&service_path)
        .unwrap_or_else(|error| panic!("read {}: {error}", service_path.display()));
    let document: ServiceDocument = serde_json::from_str(&raw)
        .unwrap_or_else(|error| panic!("parse {}: {error}", service_path.display()));

    let go_paths: BTreeSet<String> = operations.keys().map(|(_, path)| path.clone()).collect();
    let service_paths: BTreeSet<String> = document
        .routes
        .iter()
        .filter(|route| route.starts_with("/api/"))
        .map(|route| normalize_path(route))
        .collect();

    let missing_from_docs: BTreeSet<String> =
        go_paths.difference(&service_paths).cloned().collect();
    let stale_in_docs: BTreeSet<String> = service_paths.difference(&go_paths).cloned().collect();
    assert!(
        missing_from_docs.is_empty(),
        "Go routes absent from service.json:\n{}",
        missing_from_docs
            .iter()
            .map(|path| format!("  {path}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(
        stale_in_docs.is_empty(),
        "service.json paths with no Go registration:\n{}",
        stale_in_docs
            .iter()
            .map(|path| format!("  {path}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn route_contract_rust_openapi_matches_go_in_both_directions() {
    let go = go_operations(&go_route_inventory());
    let (rust, _) = rust_surface();

    assert_eq!(
        rust.len(),
        EXPECTED_API_OPERATIONS,
        "merged Rust OpenAPI must expose exactly {EXPECTED_API_OPERATIONS} /api operations"
    );

    let go_ops: BTreeSet<Op> = go.keys().cloned().collect();
    let rust_ops: BTreeSet<Op> = rust.keys().cloned().collect();

    let missing: BTreeSet<Op> = go_ops.difference(&rust_ops).cloned().collect();
    let unexpected: BTreeSet<Op> = rust_ops.difference(&go_ops).cloned().collect();

    assert!(
        missing.is_empty(),
        "Go operations missing from the Rust OpenAPI surface:\n{}",
        render(&missing)
    );
    assert!(
        unexpected.is_empty(),
        "Rust OpenAPI operations with no Go registration:\n{}",
        render(&unexpected)
    );
}

#[test]
fn route_contract_protection_matches_go_placement() {
    let go = go_operations(&go_route_inventory());
    let (rust, _) = rust_surface();

    let mut wrong_placements = Vec::new();
    for ((method, path), rust_protected) in &rust {
        let Some(go_public) = go.get(&(method.clone(), path.clone())) else {
            // The both-directions test reports unknown operations; skip here.
            continue;
        };
        let expected_protected = !go_public;
        if *rust_protected != expected_protected {
            let expected = if expected_protected {
                "protected"
            } else {
                "public"
            };
            let actual = if *rust_protected {
                "protected"
            } else {
                "public"
            };
            wrong_placements.push(format!(
                "  {method} {path}: expected {expected}, got {actual}"
            ));
        }
    }

    assert!(
        wrong_placements.is_empty(),
        "Rust OpenAPI security placement differs from Go:\n{}",
        wrong_placements
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    );

    let rust_public: BTreeSet<Op> = rust
        .iter()
        .filter(|(_, protected)| !**protected)
        .map(|(operation, _)| operation.clone())
        .collect();
    let expected_public: BTreeSet<Op> = EXPECTED_PUBLIC_OPERATIONS
        .iter()
        .map(|(method, path)| (method.to_string(), path.to_string()))
        .collect();
    assert_eq!(
        rust_public, expected_public,
        "Rust must expose exactly the documented public operations"
    );
}

#[test]
fn route_contract_operational_paths_are_explicit() {
    let (_, non_api_paths) = rust_surface();
    let expected_non_api: BTreeSet<String> = BTreeSet::from(["/health".to_string()]);

    assert_eq!(
        non_api_paths, expected_non_api,
        "only /health is part of the documented API surface; /metrics lives on \
         the internal metrics router and /openapi.json + /swagger-ui are tooling"
    );

    let document = serde_json::to_value(build_openapi(&domains::all())).unwrap();
    assert!(
        document["paths"]["/health"]["get"].is_object(),
        "/health must stay documented by the foundation OpenAPI"
    );
    for operational in ["/metrics", "/openapi.json", "/swagger-ui"] {
        assert!(
            document["paths"].get(operational).is_none(),
            "{operational} must not be published as an API operation"
        );
    }
}
