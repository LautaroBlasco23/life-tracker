//! Integration tests for the activity, routine and social domains.
//!
//! Database-backed scenarios are skipped unless `TEST_POSTGRES_DSN` and
//! `TEST_MONGO_URI` are exported. All DB work in this file is serialized
//! through one mutex because the test databases are shared.
//!
//! Run with:
//! ```text
//! TEST_POSTGRES_DSN=... TEST_MONGO_URI=... cargo test --test activity_routine_social_db
//! ```

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use chrono::{Duration as ChronoDuration, Utc};
use http_body_util::BodyExt;
use life_tracker_backend::auth::{AuthConfig, issue_token};
use life_tracker_backend::config::Config;
use life_tracker_backend::database::Connections;
use life_tracker_backend::domains::activity::{
    ActivityFilter, ActivityRecord, ActivityRepository, ActivityService, CreateActivityRequest,
    RecordActivityRequest, UpdateActivityRequest,
};
use life_tracker_backend::domains::routine::{
    CreateRoutineRequest, RoutineService, UpdateRoutineRequest,
};
use life_tracker_backend::domains::social::{
    FollowService, ProfileService, SubscribeRequest, SubscriptionService,
};
use life_tracker_backend::infrastructure::metrics::AppMetrics;
use life_tracker_backend::infrastructure::pagination::Pagination;
use life_tracker_backend::infrastructure::s3::ImageStore;
use life_tracker_backend::server::AppState;
use life_tracker_backend::testing;
use life_tracker_backend::testing::TestDatabases;
use mongodb::bson::{Document, doc};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::sync::Mutex;
use tower::ServiceExt;

static DB_LOCK: Mutex<()> = Mutex::const_new(());

async fn setup() -> Option<(TestDatabases, tokio::sync::MutexGuard<'static, ()>)> {
    let guard = DB_LOCK.lock().await;
    let dbs = testing::init().await?;
    clean(&dbs).await;
    Some((dbs, guard))
}

async fn clean(dbs: &TestDatabases) {
    sqlx::query(
        "TRUNCATE TABLE follows, subscriptions, routine_activities, routines, activities, \
         auths, users RESTART IDENTITY CASCADE",
    )
    .execute(&dbs.postgres)
    .await
    .expect("truncate");
    dbs.mongo
        .collection::<Document>("activity_records")
        .delete_many(doc! {})
        .await
        .expect("drop activity records");
}

async fn insert_user(pool: &PgPool, privacy: &str) -> (i64, String) {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO users (first_name, last_name, profile_privacy_status, created_at, updated_at) \
         VALUES ('Test', 'User', $1, now(), now()) RETURNING id",
    )
    .bind(privacy)
    .fetch_one(pool)
    .await
    .expect("insert user");

    let username = format!("user{id}_{privacy}");
    sqlx::query(
        "INSERT INTO auths (user_id, email, username, password_hash, created_at, updated_at) \
         VALUES ($1, $2, $3, 'x', now(), now())",
    )
    .bind(id)
    .bind(format!("{username}@test.local"))
    .bind(&username)
    .execute(pool)
    .await
    .expect("insert auth");

    (id, username)
}

fn create_activity_request(title: &str, frequency: &str, day_time: &str) -> CreateActivityRequest {
    CreateActivityRequest {
        title: title.to_string(),
        description: format!("Description of {title}"),
        frequency: frequency.to_string(),
        day_frequency: String::new(),
        day_time: day_time.to_string(),
        completion_amount: 1,
    }
}

fn message(json: &Value) -> &str {
    json["message"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn activity_crud_records_stats_and_aggregations() {
    let Some((dbs, _guard)) = setup().await else {
        eprintln!("skipping: TEST_POSTGRES_DSN/TEST_MONGO_URI are not set");
        return;
    };

    let metrics = AppMetrics::new();
    let service = ActivityService::new(dbs.postgres.clone(), &dbs.mongo, Arc::clone(&metrics));
    let activity = service
        .create_activity(
            10,
            &create_activity_request("Morning Run", "daily", "morning"),
        )
        .await
        .expect("create activity");
    assert_eq!(activity.title, "Morning Run");
    assert_eq!(activity.user_id, 10);
    assert!(activity.is_active);
    assert_eq!(activity.privacy_status, "private");
    assert!(activity.streak.is_none());
    assert!(!activity.is_completed_today);

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_activities_created_total{frequency=\"daily\"} 1"));
    assert!(text.contains("lifetracker_active_activities 1"));
    assert!(text.contains("lifetracker_activities_by_frequency{frequency=\"daily\"} 1"));
    assert!(text.contains("lifetracker_activities_by_daytime{daytime=\"morning\"} 1"));

    // Ownership and update.
    assert!(service.get_activity(999, activity.id).await.is_err());
    let updated = service
        .update_activity(
            10,
            activity.id,
            &UpdateActivityRequest {
                title: Some("Evening Run".into()),
                description: Some("Updated".into()),
                ..Default::default()
            },
        )
        .await
        .expect("update");
    assert_eq!(updated.title, "Evening Run");
    assert_eq!(updated.description, "Updated");

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_activities_updated_total 1"));

    // Records: two today, one yesterday. The two today records use distinct
    // completion instants because the repository sorts by completionDate only
    // and ties have no stable order.
    let now = Utc::now();
    let yesterday = now - ChronoDuration::days(1);
    let earlier_today = now - ChronoDuration::seconds(1);
    service
        .record_activity(
            10,
            activity.id,
            &RecordActivityRequest {
                completion_date: Some(earlier_today.into()),
                notes: "first".into(),
            },
        )
        .await
        .expect("record 1");
    service
        .record_activity(
            10,
            activity.id,
            &RecordActivityRequest {
                completion_date: Some(now.into()),
                notes: "second".into(),
            },
        )
        .await
        .expect("record 2");
    service
        .record_activity(
            10,
            activity.id,
            &RecordActivityRequest {
                completion_date: Some(yesterday.into()),
                notes: "yesterday".into(),
            },
        )
        .await
        .expect("record 3");

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_activity_completions_total{frequency=\"daily\"} 3"));

    let records = service
        .get_activity_records(10, activity.id, 2)
        .await
        .expect("records");
    assert_eq!(records.len(), 2);
    assert!(records[0].completion_date >= records[1].completion_date);
    assert_eq!(records[0].notes, "second");

    let stats = service
        .get_activity_stats(10, activity.id, chrono_tz::Tz::UTC)
        .await
        .expect("stats");
    assert_eq!(stats.total_completions, 3);
    assert_eq!(stats.current_streak, 2);
    assert_eq!(stats.recent_records.len(), 3);
    assert_eq!(stats.completion_rate, 0.0);

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_activity_streak_days_bucket{le=\"3\"} 1"));
    assert!(text.contains("lifetracker_activity_streak_days_count 1"));

    // List/filter/today views.
    let list = service
        .get_user_activities(10, false, chrono_tz::Tz::UTC)
        .await
        .expect("list");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].today_completions, 2);
    assert!(list[0].is_completed_today);
    assert_eq!(list[0].streak.as_ref().unwrap().current, 2);

    let filtered = service
        .get_user_activities_filtered(
            10,
            &ActivityFilter {
                frequency: "daily".into(),
                ..Default::default()
            },
            chrono_tz::Tz::UTC,
        )
        .await
        .expect("filtered");
    assert_eq!(filtered.len(), 1);

    let today = service
        .get_today_activities(10, chrono_tz::Tz::UTC)
        .await
        .expect("today");
    assert_eq!(today.len(), 1);
    assert_eq!(today[0].today_completions, 2);

    let global = service
        .get_global_streak(10, chrono_tz::Tz::UTC)
        .await
        .expect("global streak");
    assert_eq!(global.current, 2);
    assert_eq!(global.longest, 2);

    // Aggregation pipelines.
    let record_repo =
        life_tracker_backend::domains::activity::ActivityRecordRepository::new(&dbs.mongo);
    let metadata = record_repo
        .get_completion_metadata(10, &[activity.id], chrono_tz::Tz::UTC)
        .await
        .expect("metadata");
    assert_eq!(metadata.today_completions.get(&activity.id), Some(&2));
    assert!(metadata.monthly_completions.contains_key(&activity.id));

    let today_counts = record_repo
        .get_completions_for_date(10, now, chrono_tz::Tz::UTC)
        .await
        .expect("today counts");
    assert_eq!(today_counts.get(&activity.id), Some(&2));

    let (from, to) =
        life_tracker_backend::domains::activity::streak::window(chrono_tz::Tz::UTC, 365);
    let daily = record_repo
        .get_daily_counts(10, &[activity.id], from, to, chrono_tz::Tz::UTC)
        .await
        .expect("daily counts");
    let day =
        life_tracker_backend::domains::activity::time_util::format_day(now, chrono_tz::Tz::UTC);
    assert_eq!(daily.get(&activity.id).and_then(|m| m.get(&day)), Some(&2));

    // Revert today's latest completion.
    service
        .revert_last_completion(10, activity.id, None, chrono_tz::Tz::UTC)
        .await
        .expect("revert");

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_activity_completion_reverts_total 1"));

    let after = service
        .get_activity_stats(10, activity.id, chrono_tz::Tz::UTC)
        .await
        .expect("stats after revert");
    assert_eq!(after.total_completions, 2);
    assert!(
        service
            .revert_last_completion(10, activity.id, Some(yesterday.into()), chrono_tz::Tz::UTC)
            .await
            .is_ok()
    );

    // Soft delete.
    service
        .delete_activity(10, activity.id)
        .await
        .expect("delete");
    assert!(service.get_activity(10, activity.id).await.is_err());

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_activities_deleted_total 1"));
    assert!(text.contains("lifetracker_active_activities 0"));
    assert!(text.contains("lifetracker_activities_by_frequency{frequency=\"daily\"} 0"));
    assert!(text.contains("lifetracker_activities_by_daytime{daytime=\"morning\"} 0"));
}

#[tokio::test]
async fn activity_scheduled_filter_and_reverts_are_consistent() {
    let Some((dbs, _guard)) = setup().await else {
        eprintln!("skipping: TEST_POSTGRES_DSN/TEST_MONGO_URI are not set");
        return;
    };

    let service = ActivityService::new(dbs.postgres.clone(), &dbs.mongo, AppMetrics::new());
    let repo = ActivityRepository::new(dbs.postgres.clone());

    let daily = service
        .create_activity(11, &create_activity_request("Daily", "daily", "morning"))
        .await
        .expect("daily");
    let weekly = service
        .create_activity(
            11,
            &CreateActivityRequest {
                title: "Weekly".into(),
                description: String::new(),
                frequency: "weekly".into(),
                day_frequency: r#"["thursday"]"#.into(),
                day_time: "evening".into(),
                completion_amount: 1,
            },
        )
        .await
        .expect("weekly");

    // 2027-01-07 is a Thursday (future dates keep created_at before the filter).
    let filtered = service
        .get_user_activities_filtered(
            11,
            &ActivityFilter {
                scheduled_for: "2027-01-07".into(),
                ..Default::default()
            },
            chrono_tz::Tz::UTC,
        )
        .await
        .expect("scheduled");
    let ids: HashSet<i64> = filtered.iter().map(|a| a.id).collect();
    assert!(ids.contains(&daily.id));
    assert!(ids.contains(&weekly.id));

    // A non-scheduled weekday drops the weekly activity.
    let filtered = service
        .get_user_activities_filtered(
            11,
            &ActivityFilter {
                scheduled_for: "2027-01-06".into(),
                ..Default::default()
            },
            chrono_tz::Tz::UTC,
        )
        .await
        .expect("scheduled");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].id, daily.id);

    // Invalid date surfaces the Go message.
    let error = service
        .get_user_activities_filtered(
            11,
            &ActivityFilter {
                scheduled_for: "07-01-2027".into(),
                ..Default::default()
            },
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap_err();
    assert_eq!(error.0, "invalid date format, use YYYY-MM-DD");

    // Manual record twice in one day, then revert once.
    let now = Utc::now();
    let mut first = ActivityRecord {
        id: mongodb::bson::oid::ObjectId::new(),
        activity_id: daily.id,
        user_id: 11,
        completion_date: now,
        notes: String::new(),
        created_at: now,
    };
    let mut second = first.clone();
    second.id = mongodb::bson::oid::ObjectId::new();
    second.completion_date = now + ChronoDuration::seconds(1);
    let record_repo =
        life_tracker_backend::domains::activity::ActivityRecordRepository::new(&dbs.mongo);
    record_repo.create(&mut first).await.expect("first");
    record_repo.create(&mut second).await.expect("second");

    service
        .revert_last_completion(11, daily.id, None, chrono_tz::Tz::UTC)
        .await
        .expect("revert");
    let remaining = record_repo.find_all(daily.id, 11).await.expect("remaining");
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, first.id);

    // Update with an invalid weekly day list is a Go-compatible no-op.
    let unchanged = service
        .update_activity(
            11,
            weekly.id,
            &UpdateActivityRequest {
                frequency: Some("weekly".into()),
                day_frequency: Some(r#"["funday"]"#.into()),
                ..Default::default()
            },
        )
        .await
        .expect("noop update");
    assert_eq!(unchanged.day_frequency, r#"["thursday"]"#);
    assert_eq!(
        repo.find_by_id(weekly.id, 11).await.unwrap().title,
        "Weekly"
    );

    // Go's revert deletes exactly one (the latest) record per call, so the
    // second call removes the remaining completion.
    service
        .revert_last_completion(11, daily.id, None, chrono_tz::Tz::UTC)
        .await
        .expect("second revert removes the last today record");
    assert!(
        record_repo
            .find_all(daily.id, 11)
            .await
            .expect("records after second revert")
            .is_empty()
    );

    // Only an empty day is "no completion found to revert".
    let missing = service
        .revert_last_completion(11, daily.id, None, chrono_tz::Tz::UTC)
        .await
        .unwrap_err();
    assert_eq!(missing.0, "no completion found to revert");

    // Target-date revert deletes that day's latest record only.
    let yesterday = now - ChronoDuration::days(1);
    let mut today_record = ActivityRecord {
        id: mongodb::bson::oid::ObjectId::new(),
        activity_id: daily.id,
        user_id: 11,
        completion_date: now,
        notes: String::new(),
        created_at: now,
    };
    let mut yesterday_record = today_record.clone();
    yesterday_record.id = mongodb::bson::oid::ObjectId::new();
    yesterday_record.completion_date = yesterday;
    record_repo.create(&mut today_record).await.expect("today");
    record_repo
        .create(&mut yesterday_record)
        .await
        .expect("yesterday");

    service
        .revert_last_completion(11, daily.id, Some(yesterday.into()), chrono_tz::Tz::UTC)
        .await
        .expect("target-date revert");
    let remaining_after_target = record_repo.find_all(daily.id, 11).await.expect("records");
    assert_eq!(remaining_after_target.len(), 1);
    assert_eq!(remaining_after_target[0].id, today_record.id);

    service
        .revert_last_completion(11, daily.id, None, chrono_tz::Tz::UTC)
        .await
        .expect("revert today");
    assert!(
        record_repo
            .find_all(daily.id, 11)
            .await
            .expect("records after today revert")
            .is_empty()
    );
}

#[tokio::test]
async fn routine_crud_visibility_ownership_and_completion_flags() {
    let Some((dbs, _guard)) = setup().await else {
        eprintln!("skipping: TEST_POSTGRES_DSN/TEST_MONGO_URI are not set");
        return;
    };

    let (owner_id, _) = insert_user(&dbs.postgres, "public").await;
    let (foreign_id, _) = insert_user(&dbs.postgres, "public").await;

    let activity_service =
        ActivityService::new(dbs.postgres.clone(), &dbs.mongo, AppMetrics::new());
    let routine_service = RoutineService::new(dbs.postgres.clone(), Some(&dbs.mongo));

    let act1 = activity_service
        .create_activity(
            owner_id,
            &create_activity_request("Training", "daily", "morning"),
        )
        .await
        .expect("act1");
    let act2 = activity_service
        .create_activity(
            owner_id,
            &create_activity_request("Walk", "daily", "evening"),
        )
        .await
        .expect("act2");
    let foreign = activity_service
        .create_activity(
            foreign_id,
            &create_activity_request("Foreign", "daily", "morning"),
        )
        .await
        .expect("foreign");

    let create = CreateRoutineRequest {
        title: "Health routine".into(),
        description: "Daily habits".into(),
        privacy_status: "private".into(),
        day_time: "morning".into(),
        day_frequency: String::new(),
        activity_ids: vec![
            life_tracker_backend::domains::routine::ActivityIdPosition {
                activity_id: act1.id,
                position: 0,
            },
            life_tracker_backend::domains::routine::ActivityIdPosition {
                activity_id: act2.id,
                position: 1,
            },
        ],
    };
    let routine = routine_service
        .create_routine(owner_id, &create, chrono_tz::Tz::UTC)
        .await
        .expect("create routine");
    assert_eq!(routine.activities.len(), 2);
    assert_eq!(routine.activities[0].activity_title, "Training");
    assert_eq!(routine.activities[0].completion_amount, 1);
    assert_eq!(routine.activities[1].position, 1);
    assert!(!routine.is_completed_today);

    // Foreign activity is rejected.
    let bad = CreateRoutineRequest {
        title: "Bad".into(),
        privacy_status: "private".into(),
        activity_ids: vec![life_tracker_backend::domains::routine::ActivityIdPosition {
            activity_id: foreign.id,
            position: 0,
        }],
        ..Default::default()
    };
    assert!(
        routine_service
            .create_routine(owner_id, &bad, chrono_tz::Tz::UTC)
            .await
            .is_err()
    );

    let mine = routine_service
        .get_my_routines(owner_id, chrono_tz::Tz::UTC)
        .await
        .expect("mine");
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].activities.len(), 2);
    assert!(
        routine_service
            .get_my_routines(foreign_id, chrono_tz::Tz::UTC)
            .await
            .expect("other")
            .is_empty()
    );

    // Private routine is hidden from another user; public one is visible.
    assert!(
        routine_service
            .get_routine(foreign_id, routine.id, chrono_tz::Tz::UTC)
            .await
            .is_err()
    );
    routine_service
        .update_routine(
            owner_id,
            routine.id,
            &UpdateRoutineRequest {
                privacy_status: Some("public".into()),
                title: Some("Public routine".into()),
                ..Default::default()
            },
            chrono_tz::Tz::UTC,
        )
        .await
        .expect("publish");
    let public = routine_service
        .get_routine(foreign_id, routine.id, chrono_tz::Tz::UTC)
        .await
        .expect("public");
    assert_eq!(public.title, "Public routine");

    // Completing the routine's activities flips isCompletedToday.
    activity_service
        .record_activity(owner_id, act1.id, &RecordActivityRequest::default())
        .await
        .expect("record act1");
    activity_service
        .record_activity(owner_id, act2.id, &RecordActivityRequest::default())
        .await
        .expect("record act2");
    let decorated = routine_service
        .get_routine(owner_id, routine.id, chrono_tz::Tz::UTC)
        .await
        .expect("decorated");
    assert!(decorated.is_completed_today);
    assert!(
        decorated
            .activities
            .iter()
            .all(|item| item.today_completions == 1)
    );

    // Membership replacement + ownership.
    let updated = routine_service
        .update_routine(
            owner_id,
            routine.id,
            &UpdateRoutineRequest {
                activity_ids: Some(vec![
                    life_tracker_backend::domains::routine::ActivityIdPosition {
                        activity_id: act2.id,
                        position: 0,
                    },
                ]),
                ..Default::default()
            },
            chrono_tz::Tz::UTC,
        )
        .await
        .expect("replace");
    assert_eq!(updated.activities.len(), 1);
    assert_eq!(updated.activities[0].activity_id, act2.id);

    assert!(
        routine_service
            .delete_routine(foreign_id, routine.id)
            .await
            .is_err()
    );
    routine_service
        .delete_routine(owner_id, routine.id)
        .await
        .expect("delete");
    assert!(
        routine_service
            .get_routine(owner_id, routine.id, chrono_tz::Tz::UTC)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn social_follow_visibility_and_subscriptions() {
    let Some((dbs, _guard)) = setup().await else {
        eprintln!("skipping: TEST_POSTGRES_DSN/TEST_MONGO_URI are not set");
        return;
    };

    let (alice_id, alice_username) = insert_user(&dbs.postgres, "public").await;
    let (bob_id, bob_username) = insert_user(&dbs.postgres, "private").await;

    let follow_service = FollowService::new(dbs.postgres.clone());
    let profile_service = ProfileService::new(dbs.postgres.clone(), &dbs.mongo);
    let subscription_service = SubscriptionService::new(dbs.postgres.clone());
    let activity_service =
        ActivityService::new(dbs.postgres.clone(), &dbs.mongo, AppMetrics::new());
    let routine_service = RoutineService::new(dbs.postgres.clone(), Some(&dbs.mongo));

    // Public follow is immediate; private follow is pending.
    let accepted = follow_service
        .follow(alice_id, &bob_username)
        .await
        .expect("follow bob");
    assert_eq!(accepted.status, "pending");

    let pending = follow_service
        .get_pending_requests(bob_id)
        .await
        .expect("pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].user_id, alice_id);
    assert_eq!(pending[0].username, alice_username);

    // Pending does not count as a follower.
    let (items, total) = follow_service
        .get_followers(bob_id, &bob_username, 25, 0)
        .await
        .expect("followers");
    assert_eq!(total, 0);
    assert!(items.is_empty());

    follow_service
        .accept_follow(bob_id, alice_id)
        .await
        .expect("accept");
    let (items, total) = follow_service
        .get_followers(alice_id, &bob_username, 25, 0)
        .await
        .expect("followers after accept");
    assert_eq!(total, 1);
    assert_eq!(items[0].user_id, alice_id);

    // Self-follow and unknown users.
    assert!(
        follow_service
            .follow(alice_id, &alice_username)
            .await
            .is_err()
    );
    assert!(
        follow_service
            .follow(alice_id, "ghost_user_no_where")
            .await
            .is_err()
    );

    // Private profile shell: locked before follow, unlocked after.
    let (carol_id, _) = insert_user(&dbs.postgres, "public").await;
    let locked = profile_service
        .get_public_profile(carol_id, &bob_username)
        .await
        .expect("locked profile");
    assert!(!locked.can_view_content);
    assert!(locked.activities.is_empty());
    assert_eq!(locked.followers_count, 1);

    let unlocked = profile_service
        .get_public_profile(alice_id, &bob_username)
        .await
        .expect("unlocked profile");
    assert!(unlocked.can_view_content);
    assert!(unlocked.card.is_following);
    assert_eq!(unlocked.card.follow_status, "accepted");

    // Public profile content: standalone activity excluded from routines.
    let public_activity = activity_service
        .create_activity(
            bob_id,
            &create_activity_request("Bob Public", "daily", "morning"),
        )
        .await
        .expect("bob activity");
    sqlx::query("UPDATE activities SET privacy_status = 'public' WHERE id = $1")
        .bind(public_activity.id)
        .execute(&dbs.postgres)
        .await
        .expect("publish activity");

    let routine = routine_service
        .create_routine(
            bob_id,
            &CreateRoutineRequest {
                title: "Bob Routine".into(),
                description: String::new(),
                privacy_status: "public".into(),
                day_time: String::new(),
                day_frequency: String::new(),
                activity_ids: vec![life_tracker_backend::domains::routine::ActivityIdPosition {
                    activity_id: public_activity.id,
                    position: 0,
                }],
            },
            chrono_tz::Tz::UTC,
        )
        .await
        .expect("bob routine");

    let profile = profile_service
        .get_public_profile(alice_id, &bob_username)
        .await
        .expect("profile");
    assert_eq!(profile.public_routines_count, 1);
    assert_eq!(profile.public_activities_count, 0);
    assert_eq!(profile.routines[0].id, routine.id);
    assert!(profile.routines[0].streak.is_some());

    // Subscribe to the activity: clone is private and active.
    let subscription = subscription_service
        .subscribe(
            alice_id,
            &SubscribeRequest {
                source_type: "activity".into(),
                source_id: public_activity.id,
            },
        )
        .await
        .expect("subscribe activity");
    assert_eq!(subscription.source_type, "activity");
    let activity_repo = ActivityRepository::new(dbs.postgres.clone());
    let clone = activity_repo
        .find_by_id_any(subscription.cloned_id)
        .await
        .expect("clone");
    assert_eq!(clone.user_id, alice_id);
    assert_eq!(clone.title, "Bob Public");
    assert_eq!(clone.privacy_status, "private");
    assert!(clone.is_active);

    // Duplicate subscribe returns the same row.
    let duplicate = subscription_service
        .subscribe(
            alice_id,
            &SubscribeRequest {
                source_type: "activity".into(),
                source_id: public_activity.id,
            },
        )
        .await
        .expect("duplicate");
    assert_eq!(duplicate.id, subscription.id);
    let subs = subscription_service
        .get_my_subscriptions(alice_id)
        .await
        .expect("subs");
    assert_eq!(subs.len(), 1);

    // Subscribe to the routine: clones routine + activity membership.
    let routine_sub = subscription_service
        .subscribe(
            alice_id,
            &SubscribeRequest {
                source_type: "routine".into(),
                source_id: routine.id,
            },
        )
        .await
        .expect("subscribe routine");
    assert_eq!(routine_sub.source_type, "routine");
    let routine_repo =
        life_tracker_backend::domains::routine::RoutineRepository::new(dbs.postgres.clone());
    let cloned_routine = routine_repo
        .find_by_id_public(routine_sub.cloned_id)
        .await
        .expect("cloned routine");
    assert_eq!(cloned_routine.user_id, alice_id);
    assert_eq!(cloned_routine.privacy_status, "private");
    assert_eq!(cloned_routine.day_time, "notSpecified");
    let cloned_items = routine_repo
        .get_activities(cloned_routine.id)
        .await
        .expect("cloned items");
    assert_eq!(cloned_items.len(), 1);

    // Unsubscribe (including a missing row: Go succeeds).
    subscription_service
        .unsubscribe(alice_id, subscription.id)
        .await
        .expect("unsubscribe");
    subscription_service
        .unsubscribe(alice_id, 999_999)
        .await
        .expect("missing unsubscribe");
    assert_eq!(
        subscription_service
            .get_my_subscriptions(alice_id)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn http_contract_for_activity_routine_and_social_routes() {
    let Some((dbs, _guard)) = setup().await else {
        eprintln!("skipping: TEST_POSTGRES_DSN/TEST_MONGO_URI are not set");
        return;
    };

    const SECRET: &str = "activity-routine-social-integration-secret";
    let (user_id, username) = insert_user(&dbs.postgres, "public").await;

    let cfg = Config {
        environment: "test".into(),
        jwt_secret: SECRET.into(),
        ..Config::default()
    };
    let s3_conf = aws_sdk_s3::Config::builder()
        .behavior_version(aws_sdk_s3::config::BehaviorVersion::latest())
        .region(aws_sdk_s3::config::Region::new("us-east-1"))
        .credentials_provider(aws_sdk_s3::config::Credentials::new(
            "test", "test", None, None, "test",
        ))
        .build();
    let images = Arc::new(ImageStore::from_client(
        aws_sdk_s3::Client::from_conf(s3_conf),
        "test-bucket",
        "http://localhost:9000",
        false,
    ));
    let state = AppState::new(
        cfg,
        Connections {
            postgres: dbs.postgres.clone(),
            mongo: dbs.mongo.clone(),
        },
        images,
        AppMetrics::new(),
        AuthConfig::new(SECRET),
    );
    let app = life_tracker_backend::server::build_router(
        state,
        vec![
            life_tracker_backend::domains::activity::routes(),
            life_tracker_backend::domains::routine::routes(),
            life_tracker_backend::domains::social::routes(),
        ],
    );

    let token = issue_token(
        &AuthConfig::new(SECRET),
        user_id,
        "test@test.local",
        "access",
        Duration::from_secs(3600),
    )
    .expect("token");

    // Unauthorized.
    let (status, body) = request(&app, "GET", "/api/activities", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], "Authorization header required");

    // Create activity.
    let (status, body) = request(
        &app,
        "POST",
        "/api/activities",
        Some(&token),
        Some(json!({
            "title": "HTTP Activity",
            "description": "Body",
            "frequency": "daily",
            "dayTime": "morning",
            "completionAmount": 1
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(message(&body), "Activity created successfully");
    let activity_id = body["data"]["id"].as_i64().expect("activity id");
    assert_eq!(body["data"]["privacyStatus"], "private");

    // Invalid ID parsing wins over the route.
    let (status, body) = request(
        &app,
        "GET",
        "/api/activities/not-a-number",
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "Invalid activity ID");

    // Today's activities envelope.
    let (status, body) = request(&app, "GET", "/api/activities/today", Some(&token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["count"], 1);
    assert!(body["data"].is_array());

    // Record + records envelopes.
    let (status, body) = request(
        &app,
        "POST",
        &format!("/api/activities/{activity_id}/record"),
        Some(&token),
        Some(json!({"notes": "done"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["data"]["notes"], "done");

    let (status, body) = request(
        &app,
        "GET",
        &format!("/api/activities/{activity_id}/records?limit=1"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["count"], 1);

    // Routine create + list.
    let (status, body) = request(
        &app,
        "POST",
        "/api/routines",
        Some(&token),
        Some(json!({
            "title": "HTTP Routine",
            "privacyStatus": "private",
            "activityIds": [{"activityId": activity_id, "position": 0}]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(message(&body), "Routine created successfully");
    let routine_id = body["data"]["id"].as_i64().expect("routine id");

    let (status, body) = request(&app, "GET", "/api/routines/me", Some(&token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["count"], 1);
    assert_eq!(
        body["data"][0]["activities"][0]["activityTitle"],
        "HTTP Activity"
    );

    // Invalid routine id.
    let (status, body) = request(&app, "GET", "/api/routines/abc", Some(&token), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "Invalid routine ID");

    // Social follow + profile.
    let (status, body) = request(
        &app,
        "POST",
        &format!("/api/follows/{username}"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "cannot follow yourself");

    let (status, body) = request(
        &app,
        "GET",
        &format!("/api/users/{username}/profile"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["username"], username);
    assert_eq!(body["data"]["canViewContent"], true);

    let (status, body) = request(
        &app,
        "GET",
        "/api/users/ghost_user_no_where/profile",
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], "user not found");

    // Subscription envelope. Owners always see their own content, so a
    // private-but-owned activity subscribes successfully.
    let (status, body) = request(
        &app,
        "POST",
        "/api/subscriptions",
        Some(&token),
        Some(json!({"sourceType": "activity", "sourceId": activity_id})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["data"]["sourceType"], "activity");

    // Publish and retry: duplicate subscribe returns the same row.
    sqlx::query("UPDATE activities SET privacy_status = 'public' WHERE id = $1")
        .bind(activity_id)
        .execute(&dbs.postgres)
        .await
        .expect("publish");
    let (status, body) = request(
        &app,
        "POST",
        "/api/subscriptions",
        Some(&token),
        Some(json!({"sourceType": "activity", "sourceId": activity_id})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["data"]["sourceType"], "activity");

    // Cleanup the routine path so the following assertion exercises a real id.
    let (status, _) = request(
        &app,
        "DELETE",
        &format!("/api/routines/{routine_id}"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

async fn request(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = body
        .map(|value| Body::from(value.to_string()))
        .unwrap_or_else(Body::empty);
    let response = app
        .clone()
        .oneshot(builder.body(body).expect("request"))
        .await
        .expect("response");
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

#[allow(dead_code)]
fn assert_pagination_defaults() {
    let params = Pagination::from_query_map(&std::collections::HashMap::new());
    assert_eq!(params.limit, 25);
    assert_eq!(params.offset, 0);
}

#[test]
fn route_trees_merge_without_conflicts() {
    use life_tracker_backend::domains::{activity, routine, social};

    let merged = [activity::routes(), routine::routes(), social::routes()]
        .into_iter()
        .fold(axum::Router::<AppState>::new(), |router, domain| {
            router.merge(domain.public).merge(domain.protected)
        });
    assert!(merged.has_routes());
}

#[test]
fn openapi_fragments_merge_without_panics() {
    use life_tracker_backend::domains::{activity, routine, social};

    let document = life_tracker_backend::server::openapi::build_openapi(&[
        activity::routes(),
        routine::routes(),
        social::routes(),
    ]);
    let json = serde_json::to_value(document).expect("openapi document");
    assert!(json["paths"]["/api/activities"].is_object());
    assert!(json["paths"]["/api/routines"].is_object());
    assert!(json["paths"]["/api/users/{username}/profile"].is_object());
    assert!(json["components"]["schemas"]["ActivityResponse"].is_object());
    assert!(json["components"]["schemas"]["RoutineResponse"].is_object());
    assert!(json["components"]["schemas"]["PublicProfileResponse"].is_object());
}

#[test]
fn openapi_fragments_list_exact_routes() {
    use life_tracker_backend::domains::{activity, routine, social};

    let activity_doc = serde_json::to_value(activity::routes().openapi).expect("activity openapi");
    let routine_doc = serde_json::to_value(routine::routes().openapi).expect("routine openapi");
    let social_doc = serde_json::to_value(social::routes().openapi).expect("social openapi");

    let activity_paths = activity_doc["paths"].as_object().expect("activity paths");
    assert_eq!(activity_paths.len(), 8);
    for path in [
        "/api/activities",
        "/api/activities/today",
        "/api/activities/streak",
        "/api/activities/{id}",
        "/api/activities/{id}/record",
        "/api/activities/{id}/records",
        "/api/activities/{id}/stats",
        "/api/activities/{id}/revert",
    ] {
        assert!(activity_paths.contains_key(path), "missing {path}");
    }
    assert!(activity_paths["/api/activities"].get("post").is_some());
    assert!(activity_paths["/api/activities"].get("get").is_some());
    assert!(activity_paths["/api/activities/{id}"].get("get").is_some());
    assert!(activity_paths["/api/activities/{id}"].get("put").is_some());
    assert!(
        activity_paths["/api/activities/{id}"]
            .get("delete")
            .is_some()
    );

    let routine_paths = routine_doc["paths"].as_object().expect("routine paths");
    assert_eq!(routine_paths.len(), 3);
    for path in ["/api/routines", "/api/routines/me", "/api/routines/{id}"] {
        assert!(routine_paths.contains_key(path), "missing {path}");
    }
    assert!(routine_paths["/api/routines"].get("post").is_some());
    assert!(routine_paths["/api/routines/me"].get("get").is_some());
    assert!(routine_paths["/api/routines/{id}"].get("get").is_some());
    assert!(routine_paths["/api/routines/{id}"].get("patch").is_some());
    assert!(routine_paths["/api/routines/{id}"].get("delete").is_some());

    let social_paths = social_doc["paths"].as_object().expect("social paths");
    assert_eq!(social_paths.len(), 9);
    for path in [
        "/api/follows/{username}",
        "/api/follows/pending",
        "/api/follows/pending/{followerId}/accept",
        "/api/follows/pending/{followerId}/reject",
        "/api/users/{username}/profile",
        "/api/users/{username}/followers",
        "/api/users/{username}/following",
        "/api/subscriptions",
        "/api/subscriptions/{id}",
    ] {
        assert!(social_paths.contains_key(path), "missing {path}");
    }
    assert!(
        social_paths["/api/follows/{username}"]
            .get("post")
            .is_some()
    );
    assert!(
        social_paths["/api/follows/{username}"]
            .get("delete")
            .is_some()
    );
    assert!(social_paths["/api/subscriptions"].get("post").is_some());
    assert!(social_paths["/api/subscriptions"].get("get").is_some());
    assert!(
        social_paths["/api/subscriptions/{id}"]
            .get("delete")
            .is_some()
    );
}
