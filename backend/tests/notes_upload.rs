//! Multipart image-upload contract tests for `POST /api/notes/images`.
//!
//! These tests never touch PostgreSQL (they use a lazy pool) and stand in for
//! S3 with a tiny local HTTP server, mirroring the Go suite's fake image store
//! through the real `AppState.images` adapter. All requests are authenticated
//! through the same JWT middleware the production router applies.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use life_tracker_backend::auth::{AuthConfig, issue_token};
use life_tracker_backend::config::Config;
use life_tracker_backend::database::Connections;
use life_tracker_backend::domains::{note, note_group, sticky_note};
use life_tracker_backend::infrastructure::AppMetrics;
use life_tracker_backend::infrastructure::s3::ImageStore;
use life_tracker_backend::server::{self, AppState};
use serde_json::Value;
use sqlx::postgres::PgPoolOptions;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tower::ServiceExt;

const SECRET: &str = "notes-upload-test-secret-value-1234567";
const USER_ID: i64 = 778;

async fn upload_app(endpoint: Option<String>) -> Router {
    // Lazy pool: the upload handler never queries PostgreSQL.
    let pool = PgPoolOptions::new()
        .connect_lazy("postgres://postgres:postgres@127.0.0.1:5/none")
        .expect("lazy pool");
    let mongo = mongodb::Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .expect("lazy mongo")
        .database("life_tracker_test");
    let cfg = Config {
        environment: "test".to_string(),
        aws_endpoint_url: endpoint.unwrap_or_default(),
        s3_bucket: "images".to_string(),
        s3_public_url: "http://cdn.test/".to_string(),
        ..Default::default()
    };
    let images = Arc::new(ImageStore::new(&cfg).await.expect("image store"));
    let auth = AuthConfig::new(SECRET);
    let state = AppState::new(
        cfg,
        Connections {
            postgres: pool,
            mongo,
        },
        images,
        AppMetrics::new(),
        auth,
    );
    server::build_router(
        state,
        vec![note::routes(), note_group::routes(), sticky_note::routes()],
    )
}

fn token() -> String {
    issue_token(
        &AuthConfig::new(SECRET),
        USER_ID,
        "upload@example.com",
        "access",
        Duration::from_secs(3_600),
    )
    .expect("issue token")
}

fn multipart(field: &str, filename: &str, content: &[u8]) -> (String, Vec<u8>) {
    const BOUNDARY: &str = "----life-tracker-test-boundary";
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(content);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={BOUNDARY}"), body)
}

async fn post_image(app: &Router, content_type: &str, body: Vec<u8>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/notes/images")
        .header(header::AUTHORIZATION, format!("Bearer {}", token()))
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(body))
        .expect("request");
    let response = app.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

#[tokio::test]
async fn requires_authentication() {
    let app = upload_app(None).await;
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/notes/images")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=x")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn missing_image_file_is_bad_request() {
    let app = upload_app(None).await;
    let empty = Vec::new();
    let (status, body) = post_image(&app, "multipart/form-data; boundary=none", empty).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["message"], "No image file provided");

    // A multipart part with the wrong field name is ignored, like Gin's
    // `FormFile("image")` lookup.
    let (content_type, payload) = multipart("other", "screenshot.png", b"fake png bytes");
    let (status, body) = post_image(&app, &content_type, payload).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["message"], "No image file provided");
}

#[tokio::test]
async fn rejects_files_over_10mb() {
    let app = upload_app(None).await;
    let oversized = vec![0u8; 10 * 1024 * 1024 + 1];
    let (content_type, payload) = multipart("image", "screenshot.png", &oversized);
    let (status, body) = post_image(&app, &content_type, payload).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["message"], "file size exceeds 10MB limit");
}

#[tokio::test]
async fn rejects_disallowed_extensions() {
    let app = upload_app(None).await;
    let (content_type, payload) = multipart("image", "animation.gif", b"gif bytes");
    let (status, body) = post_image(&app, &content_type, payload).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body["message"],
        "invalid file type, only JPG, PNG, and WebP are allowed"
    );
}

#[tokio::test]
async fn uploads_through_the_state_image_store() {
    let addr = spawn_mock_s3(MockResponse::Success).await;
    let app = upload_app(Some(format!("http://{addr}"))).await;

    let (content_type, payload) = multipart("image", "screenshot.PNG", b"fake png bytes");
    let (status, body) = post_image(&app, &content_type, payload).await;

    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["message"], "Note image uploaded successfully");
    let url = body["data"]["url"].as_str().expect("url");
    let prefix = format!("http://cdn.test/images/notes/{USER_ID}/");
    assert!(url.starts_with(&prefix), "unexpected url {url}");
    assert!(url.ends_with(".png"), "extension must be lowercased: {url}");
}

#[tokio::test]
async fn store_failure_surfaces_as_bad_request() {
    let addr = spawn_mock_s3(MockResponse::AccessDenied).await;
    let app = upload_app(Some(format!("http://{addr}"))).await;

    let (content_type, payload) = multipart("image", "screenshot.png", b"fake png bytes");
    let (status, body) = post_image(&app, &content_type, payload).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = body["message"].as_str().expect("message");
    assert!(
        message.starts_with("failed to upload image:"),
        "unexpected message: {message}"
    );
}

#[derive(Clone, Copy)]
enum MockResponse {
    Success,
    AccessDenied,
}

/// Minimal HTTP/1.1 server that accepts one PutObject request per connection.
async fn spawn_mock_s3(response: MockResponse) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock s3");
    let addr = listener.local_addr().expect("mock s3 addr");
    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let _ = handle_connection(socket, response).await;
            });
        }
    });
    addr
}

async fn handle_connection(mut socket: TcpStream, response: MockResponse) -> std::io::Result<()> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];

    let header_end = loop {
        if let Some(index) = find_header_end(&buffer) {
            break index;
        }
        let read = socket.read(&mut chunk).await?;
        if read == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..read]);
    };

    let headers = String::from_utf8_lossy(&buffer[..header_end]).to_ascii_lowercase();
    let content_length = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);

    if headers.contains("expect: 100-continue") {
        socket.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
    }

    let body_start = header_end + 4;
    let mut remaining = content_length.saturating_sub(buffer.len().saturating_sub(body_start));
    while remaining > 0 {
        let read = socket.read(&mut chunk).await?;
        if read == 0 {
            return Ok(());
        }
        remaining = remaining.saturating_sub(read);
    }

    let response_bytes: Vec<u8> = match response {
        MockResponse::Success => {
            b"HTTP/1.1 200 OK\r\nETag: \"mock\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_vec()
        }
        MockResponse::AccessDenied => {
            let body =
                b"<Error><Code>AccessDenied</Code><Message>denied by the mock</Message></Error>";
            let mut response = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .into_bytes();
            response.extend_from_slice(body);
            response
        }
    };
    socket.write_all(&response_bytes).await?;
    socket.shutdown().await
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}
