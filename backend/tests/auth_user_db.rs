//! Database integration tests for the auth + user ports.
//!
//! These tests use the Go suite's `TEST_POSTGRES_DSN` via
//! [`life_tracker_backend::testing`] and skip cleanly when it is unset. They
//! serialize on a process-wide mutex so they never share the database
//! concurrently, and every row they create is namespaced by a random prefix.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use life_tracker_backend::auth::{AuthConfig, decode_claims};
use life_tracker_backend::config::Config;
use life_tracker_backend::database::{Connections, migrations};
use life_tracker_backend::domains::auth::dto::{
    LoginRequest, RegisterRequest, UpdateEmailRequest, UpdatePasswordRequest,
};
use life_tracker_backend::domains::auth::service::AuthService;
use life_tracker_backend::domains::user::model::UpdateUserRequest;
use life_tracker_backend::domains::user::repository::UserRepository;
use life_tracker_backend::domains::user::service::UserService;
use life_tracker_backend::infrastructure::AppMetrics;
use life_tracker_backend::infrastructure::s3::ImageStore;
use life_tracker_backend::server::{self, AppState};
use life_tracker_backend::testing;
use serde_json::Value;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;
use uuid::Uuid;

static DB_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn auth_config() -> AuthConfig {
    AuthConfig::new("auth-user-db-secret-that-is-long-enough!!")
}

fn config() -> Config {
    Config {
        environment: "test".into(),
        jwt_secret: auth_config().secret().to_string(),
        ..Config::default()
    }
}

fn unique_prefix() -> String {
    let suffix = Uuid::new_v4().simple().to_string();
    format!("rt{}", &suffix[..12])
}

async fn test_pool() -> Option<PgPool> {
    let dsn = testing::test_postgres_dsn()?;
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&dsn)
        .await
        .ok()?;
    migrations::run(&pool).await.ok()?;
    Some(pool)
}

async fn cleanup_prefix(pool: &PgPool, prefix: &str) {
    let pattern = format!("{prefix}%");
    let ids: Vec<i64> = sqlx::query_scalar("SELECT user_id FROM auths WHERE email LIKE $1")
        .bind(&pattern)
        .fetch_all(pool)
        .await
        .unwrap_or_default();
    if ids.is_empty() {
        return;
    }

    let _ = sqlx::query("DELETE FROM follows WHERE follower_id = ANY($1) OR followee_id = ANY($1)")
        .bind(&ids)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM refresh_tokens WHERE user_id = ANY($1)")
        .bind(&ids)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM auths WHERE user_id = ANY($1)")
        .bind(&ids)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM users WHERE id = ANY($1)")
        .bind(&ids)
        .execute(pool)
        .await;
}

/// Insert a user + auth row directly (no bcrypt cost).
async fn seed_user(pool: &PgPool, email: &str, username: &str) -> i64 {
    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (first_name, last_name, profile_privacy_status, created_at, updated_at) \
         VALUES ('Test', 'User', 'public', now(), now()) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .expect("insert user");

    sqlx::query(
        "INSERT INTO auths (user_id, email, username, password_hash, created_at, updated_at) \
         VALUES ($1, $2, $3, '', now(), now())",
    )
    .bind(user_id)
    .bind(email)
    .bind(username)
    .execute(pool)
    .await
    .expect("insert auth");

    user_id
}

fn fake_images() -> Arc<ImageStore> {
    let client = aws_sdk_s3::Client::from_conf(
        aws_sdk_s3::Config::builder()
            .behavior_version(aws_sdk_s3::config::BehaviorVersion::latest())
            .region(aws_sdk_s3::config::Region::new("us-east-1"))
            .credentials_provider(aws_sdk_s3::config::Credentials::new(
                "t", "s", None, None, "test",
            ))
            .build(),
    );
    Arc::new(ImageStore::from_client(
        client,
        "bucket",
        "http://127.0.0.1:3000",
        false,
    ))
}

async fn test_app(pool: PgPool) -> Router {
    let mongo = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .expect("mongo client")
        .database("test");
    let mut cfg = config();
    cfg.auth_rate_limit = 1_000;
    cfg.enum_rate_limit = 1_000;
    let state = AppState::new(
        cfg,
        Connections {
            postgres: pool,
            mongo,
        },
        fake_images(),
        AppMetrics::new(),
        auth_config(),
    );
    server::build_router(
        state,
        vec![
            life_tracker_backend::domains::auth::routes(),
            life_tracker_backend::domains::user::routes(),
        ],
    )
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.expect("request");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn auth_service_and_refresh_store_lifecycle() {
    let _guard = DB_LOCK.lock().await;
    let Some(pool) = test_pool().await else {
        eprintln!("skipping: TEST_POSTGRES_DSN is not set");
        return;
    };
    let prefix = unique_prefix();
    let metrics = AppMetrics::new();
    let service = AuthService::new(pool.clone(), auth_config(), &config(), Arc::clone(&metrics));

    let email = format!("{prefix}@example.com");
    let req = RegisterRequest {
        email: email.clone(),
        password: "password123".into(),
        first_name: "John".into(),
        last_name: "Doe".into(),
        username: "MixedCase".into(),
    };

    let (tokens, user_id) = service.register(&req).await.expect("register");
    assert!(user_id > 0);
    assert!(!tokens.access_token.is_empty());
    assert!(!tokens.refresh_token.is_empty());
    assert_eq!(tokens.token_type, "Bearer");
    assert!(tokens.expires_in > 0);

    // Username is stored lowercase and the password is bcrypt-compatible.
    let (stored_username, stored_hash): (String, String) =
        sqlx::query_as("SELECT username, password_hash FROM auths WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .expect("auth row");
    assert_eq!(stored_username, "mixedcase");
    assert!(bcrypt::verify("password123", &stored_hash).unwrap());
    assert!(!bcrypt::verify("wrong", &stored_hash).unwrap());
    assert_eq!(stored_hash.split('$').nth(2), Some("12"));

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_user_registrations_total 1"));
    assert!(text.contains("lifetracker_active_users 1"));
    assert!(text.contains("lifetracker_auth_attempts_total{result=\"success\"} 1"));

    // Login by email and by username (case-insensitive).
    assert!(
        service
            .login(&LoginRequest {
                identifier: email.clone(),
                password: "password123".into(),
            })
            .await
            .is_ok()
    );
    assert!(
        service
            .login(&LoginRequest {
                identifier: "MIXEDCASE".into(),
                password: "password123".into(),
            })
            .await
            .is_ok()
    );
    let invalid = service
        .login(&LoginRequest {
            identifier: email.clone(),
            password: "wrong".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(invalid, "invalid credentials");

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_auth_attempts_total{result=\"success\"} 3"));
    assert!(text.contains("lifetracker_auth_attempts_total{result=\"failure\"} 1"));

    // Registration conflicts.
    assert_eq!(
        service.register(&req).await.unwrap_err(),
        "user already exists"
    );
    let mut username_conflict = req.clone();
    username_conflict.email = format!("{prefix}-other@example.com");
    assert_eq!(
        service.register(&username_conflict).await.unwrap_err(),
        "username already taken"
    );
    let mut bad_username = req.clone();
    bad_username.email = format!("{prefix}-bad@example.com");
    bad_username.username = "Invalid-User!".into();
    assert!(
        service
            .register(&bad_username)
            .await
            .unwrap_err()
            .contains("username must be 3-30 characters")
    );

    // Go only counts the duplicate-email failure; the username conflict and
    // the format error do not touch AuthAttempts.
    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_auth_attempts_total{result=\"failure\"} 2"));

    // Refresh rotates and the old token cannot be replayed.
    let refreshed = service
        .refresh_token(&tokens.refresh_token)
        .await
        .expect("refresh");
    assert_ne!(refreshed.access_token, tokens.access_token);
    let replayed = service
        .refresh_token(&tokens.refresh_token)
        .await
        .unwrap_err();
    assert_eq!(replayed, "invalid refresh token");
    let wrong_type = service
        .refresh_token(&tokens.access_token)
        .await
        .unwrap_err();
    assert_eq!(wrong_type, "invalid token type");
    assert_eq!(
        service.refresh_token("not-a-token").await.unwrap_err(),
        "invalid refresh token"
    );

    // Only the one accepted refresh increments the counter.
    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_token_refreshes_total 1"));

    // Password update: wrong current password then success (revokes sessions).
    assert_eq!(
        service
            .update_password(
                user_id,
                &UpdatePasswordRequest {
                    current_password: "wrong".into(),
                    new_password: "newpassword123".into(),
                },
            )
            .await
            .unwrap_err(),
        "current password is incorrect"
    );
    let password_tokens = service
        .update_password(
            user_id,
            &UpdatePasswordRequest {
                current_password: "password123".into(),
                new_password: "newpassword123".into(),
            },
        )
        .await
        .expect("update password");

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_password_changes_total 1"));

    assert!(
        service
            .refresh_token(&refreshed.refresh_token)
            .await
            .is_err()
    );
    assert!(
        service
            .refresh_token(&password_tokens.refresh_token)
            .await
            .is_ok()
    );

    // Email update guards and success.
    let other_email = format!("{prefix}-taken@example.com");
    seed_user(&pool, &other_email, &format!("{prefix}taken")).await;
    assert_eq!(
        service
            .update_email(
                user_id,
                &UpdateEmailRequest {
                    password: "wrong".into(),
                    new_email: format!("{prefix}-new@example.com"),
                },
            )
            .await
            .unwrap_err(),
        "password is incorrect"
    );
    assert_eq!(
        service
            .update_email(
                user_id,
                &UpdateEmailRequest {
                    password: "newpassword123".into(),
                    new_email: email.clone(),
                },
            )
            .await
            .unwrap_err(),
        "new email is the same as current email"
    );
    assert_eq!(
        service
            .update_email(
                user_id,
                &UpdateEmailRequest {
                    password: "newpassword123".into(),
                    new_email: other_email.clone(),
                },
            )
            .await
            .unwrap_err(),
        "email already in use"
    );

    let new_email = format!("{prefix}-new@example.com");
    let email_tokens = service
        .update_email(
            user_id,
            &UpdateEmailRequest {
                password: "newpassword123".into(),
                new_email: new_email.clone(),
            },
        )
        .await
        .expect("update email");
    let claims = decode_claims(&auth_config(), &email_tokens.access_token).unwrap();
    assert_eq!(claims.email, new_email);

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_email_changes_total 1"));

    // Single-session logout then revoke-all logout.
    assert!(
        service
            .logout(Some(&email_tokens.refresh_token), user_id)
            .await
            .is_ok()
    );
    assert!(
        service
            .refresh_token(&email_tokens.refresh_token)
            .await
            .is_err()
    );

    let (first, _) = service
        .login(&LoginRequest {
            identifier: new_email.clone(),
            password: "newpassword123".into(),
        })
        .await
        .unwrap();
    let (second, _) = service
        .login(&LoginRequest {
            identifier: new_email.clone(),
            password: "newpassword123".into(),
        })
        .await
        .unwrap();
    assert!(service.logout(None, user_id).await.is_ok());
    assert!(service.refresh_token(&first.refresh_token).await.is_err());
    assert!(service.refresh_token(&second.refresh_token).await.is_err());

    // A token for an unknown user id still round-trips the store.
    assert_eq!(
        service
            .update_password(
                9_999_999,
                &UpdatePasswordRequest {
                    current_password: "x".into(),
                    new_password: "newpassword123".into(),
                },
            )
            .await
            .unwrap_err(),
        "password update failed"
    );

    cleanup_prefix(&pool, &prefix).await;
}

#[tokio::test]
async fn user_service_profiles_search_onboarding_and_soft_delete() {
    let _guard = DB_LOCK.lock().await;
    let Some(pool) = test_pool().await else {
        eprintln!("skipping: TEST_POSTGRES_DSN is not set");
        return;
    };
    let prefix = unique_prefix();
    let service = UserService::new(pool.clone(), fake_images(), AppMetrics::new());

    let alice_name = format!("{prefix}a");
    let bob_name = format!("{prefix}b");
    let carol_name = format!("{prefix}c");
    let alice = seed_user(&pool, &format!("{prefix}a@example.com"), &alice_name).await;
    let bob = seed_user(&pool, &format!("{prefix}b@example.com"), &bob_name).await;
    let carol = seed_user(&pool, &format!("{prefix}c@example.com"), &carol_name).await;

    let profile = service
        .get_my_profile(alice, &format!("{prefix}a@example.com"))
        .await
        .expect("profile");
    assert_eq!(profile.id, alice);
    assert_eq!(profile.username, alice_name);
    assert_eq!(profile.first_name, "Test");
    assert!(!profile.onboarding_completed);

    let by_id = service.get_user_by_id(bob).await.expect("by id");
    assert_eq!(by_id.email, format!("{prefix}b@example.com"));

    // Profile update: names, timezone, privacy, then username (lowercased).
    let renamed = format!("{prefix}renamed");
    let updated = service
        .update_profile(
            alice,
            &format!("{prefix}a@example.com"),
            "",
            &UpdateUserRequest {
                first_name: Some("Updated".into()),
                last_name: Some("Name".into()),
                username: Some(renamed.to_uppercase()),
                profile_pic_url: None,
                timezone: Some("Europe/London".into()),
                profile_privacy_status: Some("private".into()),
            },
        )
        .await
        .expect("update profile");
    assert_eq!(updated.first_name, "Updated");
    assert_eq!(updated.last_name, "Name");
    assert_eq!(updated.username, renamed);
    assert_eq!(updated.timezone.as_deref(), Some("Europe/London"));
    assert_eq!(updated.profile_privacy_status, "private");

    // Invalid timezone reaches the service only when binding allowed it.
    assert_eq!(
        service
            .update_profile(
                alice,
                "a@example.com",
                "",
                &UpdateUserRequest {
                    timezone: Some("Not/AZone".into()),
                    ..UpdateUserRequest::default()
                },
            )
            .await
            .unwrap_err(),
        "invalid timezone"
    );

    // Go accepts the special name "Local"; the value is stored verbatim even
    // though chrono_tz cannot perform Local-time calculations.
    let local = service
        .update_profile(
            alice,
            "a@example.com",
            "",
            &UpdateUserRequest {
                timezone: Some("Local".into()),
                ..UpdateUserRequest::default()
            },
        )
        .await
        .expect("Local timezone accepted");
    assert_eq!(local.timezone.as_deref(), Some("Local"));
    let stored_timezone: Option<String> =
        sqlx::query_scalar("SELECT timezone FROM users WHERE id = $1")
            .bind(alice)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored_timezone.as_deref(), Some("Local"));

    // Invalid/taken username.
    assert!(
        service
            .update_profile(
                alice,
                "a@example.com",
                "",
                &UpdateUserRequest {
                    username: Some("bad name!".into()),
                    ..UpdateUserRequest::default()
                },
            )
            .await
            .unwrap_err()
            .contains("username must be 3-30 characters")
    );
    assert_eq!(
        service
            .update_profile(
                alice,
                "a@example.com",
                "",
                &UpdateUserRequest {
                    username: Some(carol_name.clone()),
                    ..UpdateUserRequest::default()
                },
            )
            .await
            .unwrap_err(),
        "username already taken"
    );

    // Onboarding is idempotent and keeps the first timestamp.
    let first = service.complete_onboarding(bob).await.expect("onboarding");
    assert!(first.onboarding_completed);
    let first_at: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT onboarding_completed_at FROM users WHERE id = $1")
            .bind(bob)
            .fetch_one(&pool)
            .await
            .unwrap();
    let second = service
        .complete_onboarding(bob)
        .await
        .expect("onboarding 2");
    assert!(second.onboarding_completed);
    let second_at: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT onboarding_completed_at FROM users WHERE id = $1")
            .bind(bob)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(first_at, second_at);

    // Search excludes the viewer and enriches follow status.
    sqlx::query(
        "INSERT INTO follows (follower_id, followee_id, status, created_at, accepted_at) \
         VALUES ($1, $2, 'accepted', now(), now())",
    )
    .bind(alice)
    .bind(bob)
    .execute(&pool)
    .await
    .expect("follow");

    let cards = service
        .search_users(alice, &prefix, 20)
        .await
        .expect("search");
    assert_eq!(cards.len(), 2, "viewer excluded, carol and bob remain");
    let bob_card = cards.iter().find(|card| card.id == bob).expect("bob card");
    assert_eq!(bob_card.follow_status, "accepted");
    assert!(bob_card.is_following);
    let carol_card = cards.iter().find(|card| card.id == carol).unwrap();
    assert_eq!(carol_card.follow_status, "none");
    assert!(!carol_card.is_following);

    let own = service.search_users(alice, &prefix, 20).await.unwrap();
    assert!(!own.iter().any(|card| card.id == alice));

    // Username lookup is case-insensitive; unknown names are not found.
    let lookup = service
        .get_user_by_username(&bob_name.to_uppercase())
        .await
        .expect("case-insensitive lookup");
    assert_eq!(lookup.id, bob);
    assert!(service.get_user_by_username("ghost-user").await.is_err());

    assert!(service.username_exists(&renamed).await.unwrap());
    assert!(!service.username_exists("ghost-user").await.unwrap());
    assert!(
        service
            .email_exists(&format!("{prefix}a@example.com"))
            .await
            .unwrap()
    );
    assert!(!service.email_exists("ghost@example.com").await.unwrap());

    let all = service.get_all_users().await.expect("all users");
    assert!(all.iter().any(|card| card.id == alice));

    // Repository soft delete hides the user from reads but keeps the row.
    let repo = UserRepository::new(pool.clone());
    repo.delete(carol).await.expect("soft delete");
    assert!(repo.find_by_id(carol).await.is_err());
    assert!(
        !repo
            .find_all()
            .await
            .unwrap()
            .iter()
            .any(|user| user.id == carol)
    );
    assert!(repo.delete(carol).await.is_err());
    let deleted_at: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT deleted_at FROM users WHERE id = $1")
            .bind(carol)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(deleted_at.is_some());

    cleanup_prefix(&pool, &prefix).await;
}

#[tokio::test]
async fn auth_repository_refresh_tokens_lookups_and_updates() {
    let _guard = DB_LOCK.lock().await;
    let Some(pool) = test_pool().await else {
        eprintln!("skipping: TEST_POSTGRES_DSN is not set");
        return;
    };
    let prefix = unique_prefix();
    let repo = life_tracker_backend::domains::auth::repository::AuthRepository::new(pool.clone());

    let email = format!("{prefix}@example.com");
    let username = format!("{prefix}user");
    let user_id = seed_user(&pool, &email, &username).await;
    let other_id = seed_user(
        &pool,
        &format!("{prefix}other@example.com"),
        &format!("{prefix}other"),
    )
    .await;

    // Lookups mirror Go: email exact, username case-insensitive.
    let found = repo.find_by_email(&email).await.expect("by email");
    assert_eq!(found.user_id, user_id);
    assert_eq!(found.username, username);
    assert!(repo.find_by_email("missing@example.com").await.is_err());
    let found = repo
        .find_by_username(&username.to_uppercase())
        .await
        .expect("by username");
    assert_eq!(found.user_id, user_id);
    assert!(
        repo.username_exists(&username.to_uppercase())
            .await
            .unwrap()
    );
    assert!(repo.email_exists(&email).await.unwrap());
    assert!(!repo.email_exists("missing@example.com").await.unwrap());
    assert_eq!(repo.find_by_user_id(user_id).await.unwrap().email, email);

    // Updates touch updated_at and report missing users.
    repo.update_password(user_id, "hash1").await.unwrap();
    repo.update_username(user_id, &format!("{prefix}renamed"))
        .await
        .unwrap();
    repo.update_email(user_id, &format!("{prefix}new@example.com"))
        .await
        .unwrap();
    let updated = repo.find_by_user_id(user_id).await.unwrap();
    assert_eq!(updated.password_hash, "hash1");
    assert_eq!(updated.username, format!("{prefix}renamed"));
    assert_eq!(updated.email, format!("{prefix}new@example.com"));
    assert!(repo.update_password(9_999_999, "x").await.is_err());

    // Refresh-token store: create -> valid -> revoke -> invalid; revoke-all
    // leaves other users untouched.
    let token_hash = format!("{prefix:0<64}");
    let expires = chrono::Utc::now() + chrono::Duration::hours(1);
    repo.create_refresh_token(user_id, &token_hash, expires)
        .await
        .expect("create refresh");
    assert_eq!(
        repo.find_valid_refresh_token(&token_hash)
            .await
            .unwrap()
            .user_id,
        user_id
    );

    repo.revoke_refresh_token(&token_hash).await.unwrap();
    assert!(repo.find_valid_refresh_token(&token_hash).await.is_err());
    assert!(repo.revoke_refresh_token(&token_hash).await.is_err());

    let expired_hash = format!("{prefix:0<63}x");
    repo.create_refresh_token(
        user_id,
        &expired_hash,
        chrono::Utc::now() - chrono::Duration::hours(1),
    )
    .await
    .unwrap();
    assert!(repo.find_valid_refresh_token(&expired_hash).await.is_err());

    let first_hash = format!("{prefix:0<62}aa");
    let second_hash = format!("{prefix:0<62}bb");
    let other_hash = format!("{prefix:0<62}cc");
    for hash in [&first_hash, &second_hash] {
        repo.create_refresh_token(user_id, hash, expires)
            .await
            .unwrap();
    }
    repo.create_refresh_token(other_id, &other_hash, expires)
        .await
        .unwrap();
    repo.revoke_all_refresh_tokens(user_id).await.unwrap();
    assert!(repo.find_valid_refresh_token(&first_hash).await.is_err());
    assert!(repo.find_valid_refresh_token(&second_hash).await.is_err());
    assert!(repo.find_valid_refresh_token(&other_hash).await.is_ok());

    cleanup_prefix(&pool, &prefix).await;
}

#[tokio::test]
async fn http_register_login_profile_and_logout_flow() {
    let _guard = DB_LOCK.lock().await;
    let Some(pool) = test_pool().await else {
        eprintln!("skipping: TEST_POSTGRES_DSN is not set");
        return;
    };
    let prefix = unique_prefix();
    let app = test_app(pool.clone()).await;

    let email = format!("{prefix}a@example.com");
    let username = format!("{prefix}u1");
    let register = serde_json::json!({
        "email": email,
        "password": "password123",
        "firstName": "Alice",
        "lastName": "Anderson",
        "username": username.to_uppercase(),
    });
    let (status, body) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/register")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(register.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["message"], "User registered successfully");
    assert_eq!(body["data"]["user"]["username"], username);
    assert_eq!(body["data"]["user"]["email"], email);
    let access = body["data"]["tokens"]["accessToken"]
        .as_str()
        .unwrap()
        .to_string();

    // Second user for search/lookup.
    let other_email = format!("{prefix}b@example.com");
    let other_username = format!("{prefix}u2");
    let register_other = serde_json::json!({
        "email": other_email,
        "password": "password123",
        "firstName": "Bob",
        "lastName": "Brown",
        "username": other_username,
    });
    let (status, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/register")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(register_other.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let auth = |request: Request<Body>| {
        request.into_parts().pipe(|(mut parts, body)| {
            parts.headers.insert(
                header::AUTHORIZATION,
                format!("Bearer {access}").parse().unwrap(),
            );
            Request::from_parts(parts, body)
        })
    };

    let (status, body) = send(
        &app,
        auth(
            Request::builder()
                .uri("/api/users/me")
                .body(Body::empty())
                .unwrap(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["message"], "Profile retrieved successfully");
    assert_eq!(body["data"]["email"], email);

    let (status, body) = send(
        &app,
        auth(
            Request::builder()
                .method("PUT")
                .uri("/api/users/me")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"firstName":"Updated"}"#))
                .unwrap(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["firstName"], "Updated");

    let (status, body) = send(
        &app,
        auth(
            Request::builder()
                .method("PUT")
                .uri("/api/users/me/onboarding")
                .body(Body::empty())
                .unwrap(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["onboardingCompleted"], true);

    let (status, body) = send(
        &app,
        auth(
            Request::builder()
                .uri(format!("/api/users/search?q={prefix}"))
                .body(Body::empty())
                .unwrap(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["count"], 1);
    assert_eq!(body["data"][0]["username"], other_username);

    let (status, body) = send(
        &app,
        auth(
            Request::builder()
                .uri(format!("/api/users/{other_username}"))
                .body(Body::empty())
                .unwrap(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["data"]["id"].as_i64().unwrap() > 0);
    assert_eq!(body["data"]["username"], other_username);
    assert!(body["data"].get("email").is_none());

    let (status, body) = send(
        &app,
        Request::builder()
            .uri(format!("/api/users/check-username?username={username}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["available"], false);

    let (status, body) = send(
        &app,
        Request::builder()
            .uri(format!("/api/users/check-email?email={email}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["available"], false);

    let (status, body) = send(
        &app,
        auth(
            Request::builder()
                .uri("/api/users")
                .body(Body::empty())
                .unwrap(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["count"].as_u64().unwrap() >= 2);

    let (status, body) = send(
        &app,
        auth(
            Request::builder()
                .uri("/api/users/ghost-user")
                .body(Body::empty())
                .unwrap(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], "user not found");

    // Image handlers fail before touching S3.
    let (status, body) = send(
        &app,
        auth(
            Request::builder()
                .method("DELETE")
                .uri("/api/users/me/image")
                .body(Body::empty())
                .unwrap(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "no profile image to delete");

    let (status, body) = send(
        &app,
        auth(
            Request::builder()
                .method("POST")
                .uri("/api/users/me/image")
                .body(Body::empty())
                .unwrap(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "No image file provided");

    // Login, password change, and logout revocation through HTTP.
    let (status, body) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({"identifier": email, "password": "password123"}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let login_access = body["data"]["tokens"]["accessToken"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = send(
        &app,
        Request::builder()
            .method("PUT")
            .uri("/api/auth/password")
            .header(header::AUTHORIZATION, format!("Bearer {login_access}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"currentPassword":"password123","newPassword":"newpassword123"}"#,
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let new_refresh = body["data"]["refreshToken"].as_str().unwrap().to_string();

    let (status, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/logout")
            .header(header::AUTHORIZATION, format!("Bearer {login_access}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({"refreshToken": new_refresh}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/refresh")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({"refreshToken": new_refresh}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    cleanup_prefix(&pool, &prefix).await;
}

// Tiny helper so the closure above reads cleanly without pulling in a crate.
trait Pipe: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}
impl<T> Pipe for T {}
