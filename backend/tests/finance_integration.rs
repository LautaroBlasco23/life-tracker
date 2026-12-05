//! Regression and integration tests for the Rust finance port.
//!
//! Database-backed tests require `TEST_POSTGRES_DSN` and `TEST_MONGO_URI`
//! (the same variables as the Go suite) and skip otherwise. Every test uses a
//! unique MongoDB database, so tests never share mutable database state even
//! when executed concurrently.

use std::sync::Arc;
use std::time::Duration;

use chrono::{Datelike, Duration as ChronoDuration, NaiveDate, TimeZone, Utc};
use mongodb::Database;
use mongodb::bson::oid::ObjectId;
use serde_json::{Value, json};
use tower::ServiceExt;

use life_tracker_backend::auth::{AuthConfig, issue_token};
use life_tracker_backend::config::Config;
use life_tracker_backend::database::Connections;
use life_tracker_backend::domains::finance;
use life_tracker_backend::domains::finance::dto::{
    CreatePaymentRequest, CreateTransactionRequest, UpdateTransactionRequest,
};
use life_tracker_backend::domains::finance::model::{self, Payment, Transaction};
use life_tracker_backend::domains::finance::repository::{
    PaymentFilter, PaymentRepository, TransactionFilter, TransactionRepository,
};
use life_tracker_backend::domains::finance::service::FinanceService;
use life_tracker_backend::domains::finance::util::{month_name, to_bson_millis};
use life_tracker_backend::infrastructure::{AppMetrics, ImageStore};
use life_tracker_backend::server::{AppState, build_router};
use life_tracker_backend::testing;

/// Serialises test-database bootstrap (migrations + index creation) without
/// sharing a Mongo client across `#[tokio::test]` runtimes: a client is bound
/// to the runtime that created it, so each test must own a fresh one.
static INIT_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct TestDatabase {
    database: Database,
}

impl TestDatabase {
    async fn cleanup(self) {
        let _ = self.database.drop().await;
    }

    fn service(&self) -> FinanceService {
        FinanceService::new(&self.database, AppMetrics::new())
    }

    fn transactions(&self) -> TransactionRepository {
        TransactionRepository::new(&self.database)
    }

    fn payments(&self) -> PaymentRepository {
        PaymentRepository::new(&self.database)
    }
}

/// Unique database per test; `None` skips the test when TEST_* is unset.
async fn test_database() -> Option<TestDatabase> {
    let guard = INIT_LOCK.lock().await;
    let resources = testing::init().await;
    drop(guard);
    let resources = resources?;
    let name = format!(
        "life_tracker_finance_test_{}_{}",
        std::process::id(),
        ObjectId::new().to_hex()
    );
    Some(TestDatabase {
        database: resources.mongo.client().database(&name),
    })
}

fn category(name: &str) -> &str {
    assert!(
        model::is_valid_category_name(name),
        "test category must exist"
    );
    name
}

fn create_request(
    transaction_type: &str,
    frequency: &str,
    amount: f64,
    category_name: &str,
) -> CreateTransactionRequest {
    CreateTransactionRequest {
        date: None,
        transaction_type: transaction_type.into(),
        frequency: frequency.into(),
        payment_frequency: String::new(),
        description: String::new(),
        amount,
        category: category_name.into(),
    }
}

fn fixed_request(
    transaction_type: &str,
    category_name: &str,
    payment_frequency: &str,
) -> CreateTransactionRequest {
    CreateTransactionRequest {
        date: None,
        transaction_type: transaction_type.into(),
        frequency: "fixed".into(),
        payment_frequency: payment_frequency.into(),
        description: "Recurring bill".into(),
        amount: 9999.0,
        category: category_name.into(),
    }
}

fn at(year: i32, month: u32, day: u32, hour: u32) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(year, month, day, hour, 0, 0).unwrap()
}

// ===========================================================================
// Repository integration tests
// ===========================================================================

#[tokio::test]
async fn transaction_repository_crud_scopes_by_user() {
    let Some(db) = test_database().await else {
        return;
    };
    let repository = db.transactions();
    let now = Utc::now();

    let mut transaction = Transaction {
        id: ObjectId::new(),
        user_id: 10,
        transaction_type: "income".into(),
        frequency: "variable".into(),
        payment_frequency: String::new(),
        amount: 200.0,
        category: category("Primary Income").into(),
        description: String::new(),
        date: now,
        created_at: now,
        updated_at: now,
    };
    repository.create(&mut transaction).await.unwrap();
    assert_eq!(
        repository
            .find_by_id(transaction.id, 10)
            .await
            .unwrap()
            .amount,
        200.0
    );
    assert!(
        repository
            .find_by_id(transaction.id, 999)
            .await
            .unwrap_err()
            .is_transaction_not_found()
    );

    let updates = mongodb::bson::doc! { "amount": 300.0, "category": "Side Income" };
    repository.update(transaction.id, updates).await.unwrap();
    let updated = repository.find_by_id(transaction.id, 10).await.unwrap();
    assert_eq!(updated.amount, 300.0);
    assert_eq!(updated.category, "Side Income");

    assert!(
        repository
            .delete(transaction.id, 999)
            .await
            .unwrap_err()
            .is_transaction_not_found()
    );
    repository.delete(transaction.id, 10).await.unwrap();
    assert!(
        repository
            .find_by_id(transaction.id, 10)
            .await
            .unwrap_err()
            .is_transaction_not_found()
    );

    db.cleanup().await;
}

#[tokio::test]
async fn transaction_repository_filters_sort_and_limit() {
    let Some(db) = test_database().await else {
        return;
    };
    let repository = db.transactions();
    let now = Utc::now();

    let seeds = [
        (
            "income",
            "variable",
            100.0,
            "Primary Income",
            now - ChronoDuration::hours(2),
            20,
        ),
        ("outcome", "variable", 50.0, "Food & Groceries", now, 20),
        (
            "outcome",
            "fixed",
            500.0,
            "Housing & Utilities",
            now - ChronoDuration::hours(48),
            20,
        ),
        ("income", "variable", 999.0, "Primary Income", now, 999),
    ];
    for (index, (transaction_type, frequency, amount, category_name, date, user_id)) in
        seeds.into_iter().enumerate()
    {
        let mut transaction = Transaction {
            id: ObjectId::new(),
            user_id,
            transaction_type: transaction_type.into(),
            frequency: frequency.into(),
            payment_frequency: if frequency == "fixed" {
                "monthly".into()
            } else {
                String::new()
            },
            amount,
            category: category_name.into(),
            description: format!("seed {index}"),
            date,
            created_at: now,
            updated_at: now,
        };
        repository.create(&mut transaction).await.unwrap();
    }

    let income = repository
        .find_by_filter(
            TransactionFilter {
                user_id: 20,
                transaction_type: Some("income".into()),
                ..Default::default()
            },
            0,
        )
        .await
        .unwrap();
    assert_eq!(income.len(), 1);
    assert_eq!(income[0].transaction_type, "income");

    let fixed = repository
        .find_by_filter(
            TransactionFilter {
                user_id: 20,
                frequency: Some("fixed".into()),
                ..Default::default()
            },
            0,
        )
        .await
        .unwrap();
    assert_eq!(fixed.len(), 1);

    let food = repository
        .find_by_filter(
            TransactionFilter {
                user_id: 20,
                category: Some("Food & Groceries".into()),
                ..Default::default()
            },
            0,
        )
        .await
        .unwrap();
    assert_eq!(food.len(), 1);
    assert_eq!(food[0].amount, 50.0);

    let all = repository
        .find_by_filter(
            TransactionFilter {
                user_id: 20,
                ..Default::default()
            },
            0,
        )
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
    // Sorted date-descending.
    assert!(all[0].date >= all[1].date);
    assert!(all[1].date >= all[2].date);

    let limited = repository
        .find_by_filter(
            TransactionFilter {
                user_id: 20,
                ..Default::default()
            },
            2,
        )
        .await
        .unwrap();
    assert_eq!(limited.len(), 2);

    let ranged = repository
        .find_by_filter(
            TransactionFilter {
                user_id: 20,
                start_date: Some(now - ChronoDuration::hours(3)),
                end_date: Some(now - ChronoDuration::hours(1)),
                ..Default::default()
            },
            0,
        )
        .await
        .unwrap();
    assert_eq!(ranged.len(), 1);
    assert_eq!(ranged[0].category, "Primary Income");

    let none = repository
        .find_by_filter(
            TransactionFilter {
                user_id: 20,
                category: Some("NotACategory".into()),
                ..Default::default()
            },
            0,
        )
        .await
        .unwrap();
    assert!(none.is_empty());

    db.cleanup().await;
}

#[tokio::test]
async fn transaction_repository_aggregates_by_type_and_category() {
    let Some(db) = test_database().await else {
        return;
    };
    let repository = db.transactions();
    let now = Utc::now();
    let start = now - ChronoDuration::days(7);
    let end = now;

    let seeds = [
        ("income", 100.0, "Primary Income", now),
        (
            "income",
            100.0,
            "Primary Income",
            now - ChronoDuration::days(1),
        ),
        (
            "income",
            100.0,
            "Primary Income",
            now - ChronoDuration::days(2),
        ),
        ("outcome", 50.0, "Food & Groceries", now),
        (
            "outcome",
            100.0,
            "Food & Groceries",
            now - ChronoDuration::days(1),
        ),
        (
            "outcome",
            150.0,
            "Housing & Utilities",
            now - ChronoDuration::days(2),
        ),
        (
            "income",
            9999.0,
            "Primary Income",
            now - ChronoDuration::days(30),
        ),
    ];
    for (transaction_type, amount, category_name, date) in seeds {
        let mut transaction = Transaction {
            id: ObjectId::new(),
            user_id: 60,
            transaction_type: transaction_type.into(),
            frequency: "variable".into(),
            payment_frequency: String::new(),
            amount,
            category: category_name.into(),
            description: String::new(),
            date,
            created_at: now,
            updated_at: now,
        };
        repository.create(&mut transaction).await.unwrap();
    }
    let mut other_user = Transaction {
        id: ObjectId::new(),
        user_id: 999,
        transaction_type: "income".into(),
        frequency: "variable".into(),
        payment_frequency: String::new(),
        amount: 8888.0,
        category: "Primary Income".into(),
        description: String::new(),
        date: now,
        created_at: now,
        updated_at: now,
    };
    repository.create(&mut other_user).await.unwrap();

    let results = repository.aggregate(60, start, end).await.unwrap();
    assert_eq!(results.len(), 3);
    let income = results
        .iter()
        .find(|result| result.transaction_type == "income" && result.category == "Primary Income")
        .unwrap();
    assert_eq!(income.total, 300.0);
    assert_eq!(income.count, 3);

    let future = repository
        .aggregate(
            60,
            now + ChronoDuration::days(365),
            now + ChronoDuration::days(366),
        )
        .await
        .unwrap();
    assert!(future.is_empty());

    db.cleanup().await;
}

#[tokio::test]
async fn transaction_repository_aggregates_monthly_in_request_timezone() {
    let Some(db) = test_database().await else {
        return;
    };
    let repository = db.transactions();
    let now = Utc::now();
    let year = now.year();
    let january = at(year, 1, 15, 0);
    let february = at(year, 2, 15, 0);

    let seeds = [
        ("income", 100.0, "Primary Income", january),
        ("income", 100.0, "Primary Income", january),
        ("outcome", 50.0, "Food & Groceries", january),
        ("income", 200.0, "Primary Income", february),
    ];
    for (transaction_type, amount, category_name, date) in seeds {
        let mut transaction = Transaction {
            id: ObjectId::new(),
            user_id: 70,
            transaction_type: transaction_type.into(),
            frequency: "variable".into(),
            payment_frequency: String::new(),
            amount,
            category: category_name.into(),
            description: String::new(),
            date,
            created_at: now,
            updated_at: now,
        };
        repository.create(&mut transaction).await.unwrap();
    }
    let mut other = Transaction {
        id: ObjectId::new(),
        user_id: 999,
        transaction_type: "income".into(),
        frequency: "variable".into(),
        payment_frequency: String::new(),
        amount: 9999.0,
        category: "Primary Income".into(),
        description: String::new(),
        date: january,
        created_at: now,
        updated_at: now,
    };
    repository.create(&mut other).await.unwrap();

    let results = repository
        .aggregate_monthly(70, year, chrono_tz::Tz::UTC)
        .await
        .unwrap();
    assert_eq!(results.len(), 3);
    let january_income = results
        .iter()
        .find(|result| result.month == 1 && result.transaction_type == "income")
        .unwrap();
    assert_eq!(january_income.total, 200.0);
    assert_eq!(january_income.count, 2);

    let previous_year = repository
        .aggregate_monthly(70, year - 1, chrono_tz::Tz::UTC)
        .await
        .unwrap();
    assert!(previous_year.is_empty());

    db.cleanup().await;
}

#[tokio::test]
async fn transaction_aggregation_tolerates_missing_group_fields() {
    let Some(db) = test_database().await else {
        return;
    };
    let collection = db
        .database
        .collection::<mongodb::bson::Document>("transactions");
    let now_utc = Utc::now();
    let now = to_bson_millis(now_utc);

    // No `type`/`category`: MongoDB groups them under null; the decoder must
    // fall back to Go's zero values instead of dropping the row.
    collection
        .insert_one(mongodb::bson::doc! {
            "userId": 77i64,
            "frequency": "variable",
            "amount": 10.0,
            "date": now,
            "createdAt": now,
            "updatedAt": now,
        })
        .await
        .unwrap();
    collection
        .insert_one(mongodb::bson::doc! {
            "userId": 77i64,
            "type": "income",
            "amount": 5.0,
            "date": now,
            "createdAt": now,
            "updatedAt": now,
        })
        .await
        .unwrap();

    let results = db
        .transactions()
        .aggregate(77, now_utc, now_utc)
        .await
        .unwrap();
    assert_eq!(results.len(), 2);

    let missing_both = results
        .iter()
        .find(|result| result.transaction_type.is_empty() && result.category.is_empty())
        .unwrap();
    assert_eq!(missing_both.total, 10.0);
    assert_eq!(missing_both.count, 1);

    let missing_category = results
        .iter()
        .find(|result| result.transaction_type == "income" && result.category.is_empty())
        .unwrap();
    assert_eq!(missing_category.total, 5.0);

    db.cleanup().await;
}

#[tokio::test]
async fn monthly_aggregation_uses_request_timezone_for_year_boundaries() {
    let Some(db) = test_database().await else {
        return;
    };
    let repository = db.transactions();

    // 2026-01-01 00:30 UTC is still 2025-12-31 in New York, so the 2025
    // aggregation must include it in December while the UTC aggregation must
    // not include it at all.
    let mut transaction = Transaction {
        id: ObjectId::new(),
        user_id: 78,
        transaction_type: "income".into(),
        frequency: "variable".into(),
        payment_frequency: String::new(),
        amount: 42.0,
        category: "Side Income".into(),
        description: String::new(),
        date: at(2026, 1, 1, 0) + ChronoDuration::minutes(30),
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };
    repository.create(&mut transaction).await.unwrap();

    let new_york = repository
        .aggregate_monthly(78, 2025, chrono_tz::America::New_York)
        .await
        .unwrap();
    assert_eq!(new_york.len(), 1);
    assert_eq!(new_york[0].month, 12);
    assert_eq!(new_york[0].total, 42.0);

    let utc_2025 = repository
        .aggregate_monthly(78, 2025, chrono_tz::Tz::UTC)
        .await
        .unwrap();
    assert!(utc_2025.is_empty());

    let utc_2026 = repository
        .aggregate_monthly(78, 2026, chrono_tz::Tz::UTC)
        .await
        .unwrap();
    assert_eq!(utc_2026.len(), 1);
    assert_eq!(utc_2026[0].month, 1);

    db.cleanup().await;
}

#[tokio::test]
async fn payment_repository_crud_and_current_period_lookup() {
    let Some(db) = test_database().await else {
        return;
    };
    let repository = db.payments();
    let now = Utc::now();
    let transaction_id = ObjectId::new();
    let other_transaction_id = ObjectId::new();

    let mut current = Payment {
        id: ObjectId::new(),
        transaction_id,
        user_id: 110,
        amount: 100.0,
        date: now,
        created_at: now,
    };
    repository.create(&mut current).await.unwrap();

    let mut last_month = Payment {
        id: ObjectId::new(),
        transaction_id,
        user_id: 110,
        amount: 200.0,
        date: now - ChronoDuration::days(40),
        created_at: now,
    };
    repository.create(&mut last_month).await.unwrap();

    let mut other_user = Payment {
        id: ObjectId::new(),
        transaction_id,
        user_id: 999,
        amount: 300.0,
        date: now,
        created_at: now,
    };
    repository.create(&mut other_user).await.unwrap();

    let mut unrelated = Payment {
        id: ObjectId::new(),
        transaction_id: other_transaction_id,
        user_id: 110,
        amount: 400.0,
        date: now,
        created_at: now,
    };
    repository.create(&mut unrelated).await.unwrap();

    let monthly = repository
        .find_current_period_payment(transaction_id, 110, "monthly")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(monthly.id, current.id);

    assert!(
        repository
            .find_current_period_payment(transaction_id, 110, "yearly")
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        repository
            .find_current_period_payment(other_transaction_id, 999, "monthly")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        repository
            .find_current_period_payment(ObjectId::new(), 110, "monthly")
            .await
            .unwrap()
            .is_none()
    );

    let listed = repository
        .find_by_transaction_id(transaction_id, 110)
        .await
        .unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed[0].date >= listed[1].date);

    let filtered = repository
        .find_by_filter(
            PaymentFilter {
                user_id: 110,
                transaction_id: Some(transaction_id),
                start_date: Some(now - ChronoDuration::hours(1)),
                end_date: Some(now + ChronoDuration::hours(1)),
            },
            0,
        )
        .await
        .unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].id, current.id);

    assert!(
        repository
            .delete(current.id, 999)
            .await
            .unwrap_err()
            .is_payment_not_found()
    );
    repository.delete(current.id, 110).await.unwrap();

    db.cleanup().await;
}

#[tokio::test]
async fn payment_repository_aggregates_by_transaction_and_date_range() {
    let Some(db) = test_database().await else {
        return;
    };
    let repository = db.payments();
    let now = Utc::now();
    let transaction_one = ObjectId::new();
    let transaction_two = ObjectId::new();

    for index in 0..3 {
        let mut payment = Payment {
            id: ObjectId::new(),
            transaction_id: transaction_one,
            user_id: 140,
            amount: 100.0,
            date: now - ChronoDuration::days(index),
            created_at: now,
        };
        repository.create(&mut payment).await.unwrap();
    }
    for index in 0..2 {
        let mut payment = Payment {
            id: ObjectId::new(),
            transaction_id: transaction_two,
            user_id: 140,
            amount: 200.0,
            date: now - ChronoDuration::days(index),
            created_at: now,
        };
        repository.create(&mut payment).await.unwrap();
    }
    let mut other_user = Payment {
        id: ObjectId::new(),
        transaction_id: transaction_one,
        user_id: 999,
        amount: 9999.0,
        date: now,
        created_at: now,
    };
    repository.create(&mut other_user).await.unwrap();

    let results = repository
        .aggregate_by_transaction(&[transaction_one, transaction_two], 140)
        .await
        .unwrap();
    assert_eq!(results.len(), 2);
    let first = results
        .iter()
        .find(|result| result.transaction_id == transaction_one)
        .unwrap();
    assert_eq!(first.total, 300.0);
    assert_eq!(first.count, 3);

    assert!(
        repository
            .aggregate_by_transaction(&[], 140)
            .await
            .unwrap()
            .is_empty()
    );

    let ranged = repository
        .aggregate_by_date_range(140, now - ChronoDuration::days(7), now)
        .await
        .unwrap();
    assert_eq!(ranged.len(), 2);

    let none = repository
        .aggregate_by_date_range(
            140,
            now + ChronoDuration::days(365),
            now + ChronoDuration::days(366),
        )
        .await
        .unwrap();
    assert!(none.is_empty());

    db.cleanup().await;
}

#[tokio::test]
async fn delete_by_transaction_only_removes_scoped_payments() {
    let Some(db) = test_database().await else {
        return;
    };
    let repository = db.payments();
    let now = Utc::now();
    let transaction_id = ObjectId::new();

    for index in 0..3 {
        let mut payment = Payment {
            id: ObjectId::new(),
            transaction_id,
            user_id: 130,
            amount: 100.0 * (index as f64 + 1.0),
            date: now - ChronoDuration::days(index),
            created_at: now,
        };
        repository.create(&mut payment).await.unwrap();
    }
    let mut other_user = Payment {
        id: ObjectId::new(),
        transaction_id,
        user_id: 999,
        amount: 888.0,
        date: now,
        created_at: now,
    };
    repository.create(&mut other_user).await.unwrap();

    repository
        .delete_by_transaction_id(transaction_id, 130)
        .await
        .unwrap();
    assert!(
        repository
            .find_by_transaction_id(transaction_id, 130)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(repository.find_by_id(other_user.id, 999).await.is_ok());

    db.cleanup().await;
}

// ===========================================================================
// Service integration tests
// ===========================================================================

#[tokio::test]
async fn service_creates_and_reads_transactions_with_ownership() {
    let Some(db) = test_database().await else {
        return;
    };
    let service = db.service();

    let variable = service
        .create_transaction(
            100,
            &create_request("income", "variable", 300.0, "Side Income"),
        )
        .await
        .unwrap();
    assert_eq!(variable.amount, 300.0);
    assert_eq!(variable.transaction_type, "income");
    assert!(variable.payment_frequency.is_empty());

    let fetched = service.get_transaction(100, &variable.id).await.unwrap();
    assert_eq!(fetched.id, variable.id);
    assert!(service.get_transaction(999, &variable.id).await.is_err());
    assert!(
        service
            .get_transaction(100, "not-an-object-id")
            .await
            .is_err()
    );

    let fixed = service
        .create_transaction(
            100,
            &fixed_request("outcome", "Housing & Utilities", "monthly"),
        )
        .await
        .unwrap();
    assert_eq!(fixed.amount, 0.0);
    assert_eq!(fixed.payment_frequency, "monthly");

    let defaulted = service
        .create_transaction(100, &fixed_request("outcome", "Housing & Utilities", ""))
        .await
        .unwrap();
    assert_eq!(defaulted.payment_frequency, "monthly");

    let invalid = service
        .create_transaction(
            100,
            &create_request("income", "variable", 10.0, "NotACategory"),
        )
        .await
        .unwrap_err();
    assert_eq!(invalid.message(), "invalid category");

    let custom_date = at(2025, 3, 15, 0);
    let mut request = create_request("outcome", "variable", 50.0, "Food & Groceries");
    request.date = Some(custom_date);
    let dated = service.create_transaction(100, &request).await.unwrap();
    assert_eq!(dated.date, custom_date);

    db.cleanup().await;
}

#[tokio::test]
async fn service_lists_transactions_with_type_filter_and_default_month() {
    let Some(db) = test_database().await else {
        return;
    };
    let service = db.service();

    for request in [
        create_request("income", "variable", 100.0, "Side Income"),
        create_request("outcome", "variable", 50.0, "Food & Groceries"),
        create_request("income", "variable", 200.0, "Investments"),
    ] {
        service.create_transaction(101, &request).await.unwrap();
    }

    let all = service
        .get_transactions(
            101,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            0,
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert_eq!(all.len(), 3);

    let income = service
        .get_transactions(
            101,
            Some("income".into()),
            None,
            None,
            None,
            None,
            None,
            None,
            0,
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert_eq!(income.len(), 2);
    assert!(
        income
            .iter()
            .all(|transaction| transaction.transaction_type == "income")
    );

    let other_user = service
        .get_transactions(
            888,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            0,
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert!(other_user.is_empty());

    db.cleanup().await;
}

#[tokio::test]
async fn service_updates_and_deletes_transactions_with_validation() {
    let Some(db) = test_database().await else {
        return;
    };
    let metrics = AppMetrics::new();
    let service = FinanceService::new(&db.database, Arc::clone(&metrics));
    let created = service
        .create_transaction(
            102,
            &create_request("outcome", "variable", 80.0, "Food & Groceries"),
        )
        .await
        .unwrap();

    let text = metrics.render().expect("metrics");
    assert!(text.contains(
        "lifetracker_transactions_created_total{category=\"Food & Groceries\",type=\"outcome\"} 1"
    ));
    assert!(text.contains(
        "lifetracker_transaction_amount_bucket{category=\"Food & Groceries\",type=\"outcome\",le=\"100\"} 1"
    ));
    assert!(text.contains(
        "lifetracker_transaction_amount_bucket{category=\"Food & Groceries\",type=\"outcome\",le=\"50000\"} 1"
    ));

    let updated = service
        .update_transaction(
            102,
            &created.id,
            &UpdateTransactionRequest {
                amount: Some(120.0),
                category: Some("Transportation".into()),
                description: Some("Updated".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.amount, 120.0);
    assert_eq!(updated.category_name, "Transportation");

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_transactions_updated_total 1"));

    let invalid = service
        .update_transaction(
            102,
            &created.id,
            &UpdateTransactionRequest {
                category: Some("Bogus Category".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert_eq!(invalid.message(), "invalid category");

    assert!(
        service
            .update_transaction(
                102,
                "000000000000000000000001",
                &UpdateTransactionRequest {
                    amount: Some(50.0),
                    ..Default::default()
                },
            )
            .await
            .is_err()
    );
    assert!(
        service
            .update_transaction(
                999,
                &created.id,
                &UpdateTransactionRequest {
                    amount: Some(50.0),
                    ..Default::default()
                },
            )
            .await
            .is_err()
    );

    service.delete_transaction(102, &created.id).await.unwrap();
    assert!(service.get_transaction(102, &created.id).await.is_err());

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_transactions_deleted_total 1"));
    assert!(text.contains("lifetracker_transactions_updated_total 1"));

    assert!(
        service
            .delete_transaction(102, "000000000000000000000002")
            .await
            .is_err()
    );

    db.cleanup().await;
}

#[tokio::test]
async fn service_delete_cascades_payments() {
    let Some(db) = test_database().await else {
        return;
    };
    let service = db.service();
    let fixed = service
        .create_transaction(
            103,
            &fixed_request("outcome", "Housing & Utilities", "monthly"),
        )
        .await
        .unwrap();
    service
        .create_payment(
            103,
            &CreatePaymentRequest {
                transaction_id: fixed.id.clone(),
                amount: 1200.0,
                date: None,
            },
        )
        .await
        .unwrap();

    service.delete_transaction(103, &fixed.id).await.unwrap();
    assert!(service.get_transaction(103, &fixed.id).await.is_err());
    let payments = service
        .get_payments(103, Some(&fixed.id), None, None, 0)
        .await
        .unwrap();
    assert!(payments.is_empty());

    db.cleanup().await;
}

#[tokio::test]
async fn service_payment_lifecycle_enforces_fixed_and_period_rules() {
    let Some(db) = test_database().await else {
        return;
    };
    let metrics = AppMetrics::new();
    let service = FinanceService::new(&db.database, Arc::clone(&metrics));
    let fixed = service
        .create_transaction(
            104,
            &fixed_request("outcome", "Housing & Utilities", "monthly"),
        )
        .await
        .unwrap();
    let variable = service
        .create_transaction(
            104,
            &create_request("outcome", "variable", 50.0, "Food & Groceries"),
        )
        .await
        .unwrap();

    let payment = service
        .create_payment(
            104,
            &CreatePaymentRequest {
                transaction_id: fixed.id.clone(),
                amount: 1200.0,
                date: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(payment.amount, 1200.0);
    assert_eq!(payment.transaction_id, fixed.id);

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_fixed_transactions_total{type=\"outcome\"} 1"));
    assert!(text.contains("lifetracker_payments_created_total{type=\"outcome\"} 1"));
    assert!(text.contains("lifetracker_payment_amount_bucket{type=\"outcome\",le=\"5000\"} 1"));
    assert!(text.contains("lifetracker_total_outcome_amount 1200"));
    assert!(!text.contains("lifetracker_total_income_amount 1200"));

    let duplicate = service
        .create_payment(
            104,
            &CreatePaymentRequest {
                transaction_id: fixed.id.clone(),
                amount: 1200.0,
                date: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        duplicate.message(),
        "payment already exists for this period"
    );

    let variable_payment = service
        .create_payment(
            104,
            &CreatePaymentRequest {
                transaction_id: variable.id.clone(),
                amount: 50.0,
                date: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        variable_payment.message(),
        "payments can only be created for fixed transactions"
    );

    let missing = service
        .create_payment(
            104,
            &CreatePaymentRequest {
                transaction_id: "000000000000000000000099".into(),
                amount: 100.0,
                date: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(missing.message(), "transaction not found");

    service.delete_payment(104, &payment.id).await.unwrap();

    let text = metrics.render().expect("metrics");
    assert!(text.contains("lifetracker_payments_deleted_total 1"));
    // Failed creates (duplicate, variable, missing) must not bump the counter.
    assert!(text.contains("lifetracker_payments_created_total{type=\"outcome\"} 1"));

    assert!(
        service
            .delete_payment(104, "000000000000000000000003")
            .await
            .is_err()
    );

    db.cleanup().await;
}

#[tokio::test]
async fn service_payment_date_filters_use_utc_midnight_bounds() {
    let Some(db) = test_database().await else {
        return;
    };
    let service = db.service();
    let fixed = service
        .create_transaction(
            205,
            &fixed_request("outcome", "Housing & Utilities", "monthly"),
        )
        .await
        .unwrap();

    let payment_date = at(2026, 1, 31, 12);
    let payment = service
        .create_payment(
            205,
            &CreatePaymentRequest {
                transaction_id: fixed.id.clone(),
                amount: 100.0,
                date: Some(payment_date),
            },
        )
        .await
        .unwrap();
    assert_eq!(payment.date, payment_date);

    // Go parses payment query dates with time.Parse (UTC midnight) and uses
    // them verbatim, so the end date is only inclusive at 00:00:00 UTC.
    let same_day = service
        .get_payments(
            205,
            Some(&fixed.id),
            Some(NaiveDate::from_ymd_opt(2026, 1, 31).unwrap()),
            Some(NaiveDate::from_ymd_opt(2026, 1, 31).unwrap()),
            0,
        )
        .await
        .unwrap();
    assert!(same_day.is_empty());

    let through_next_midnight = service
        .get_payments(
            205,
            Some(&fixed.id),
            Some(NaiveDate::from_ymd_opt(2026, 1, 31).unwrap()),
            Some(NaiveDate::from_ymd_opt(2026, 2, 1).unwrap()),
            0,
        )
        .await
        .unwrap();
    assert_eq!(through_next_midnight.len(), 1);
    assert_eq!(through_next_midnight[0].id, payment.id);

    let previous_day = service
        .get_payments(
            205,
            Some(&fixed.id),
            Some(NaiveDate::from_ymd_opt(2026, 1, 30).unwrap()),
            Some(NaiveDate::from_ymd_opt(2026, 1, 31).unwrap()),
            0,
        )
        .await
        .unwrap();
    assert!(previous_day.is_empty());

    db.cleanup().await;
}

#[tokio::test]
async fn service_fixed_transactions_include_payment_aggregations() {
    let Some(db) = test_database().await else {
        return;
    };
    let service = db.service();

    let rent = service
        .create_transaction(
            201,
            &fixed_request("outcome", "Housing & Utilities", "monthly"),
        )
        .await
        .unwrap();
    let salary = service
        .create_transaction(201, &fixed_request("income", "Primary Income", "monthly"))
        .await
        .unwrap();
    service
        .create_transaction(
            201,
            &create_request("outcome", "variable", 42.0, "Food & Groceries"),
        )
        .await
        .unwrap();
    service
        .create_transaction(
            202,
            &fixed_request("outcome", "Housing & Utilities", "monthly"),
        )
        .await
        .unwrap();

    service
        .create_payment(
            201,
            &CreatePaymentRequest {
                transaction_id: rent.id.clone(),
                amount: 1200.0,
                date: None,
            },
        )
        .await
        .unwrap();

    let fixed = service
        .get_fixed_transactions(201, None, None, chrono_tz::Tz::UTC)
        .await
        .unwrap();
    assert_eq!(fixed.len(), 2);
    let rent_view = fixed.iter().find(|entry| entry.id == rent.id).unwrap();
    let salary_view = fixed.iter().find(|entry| entry.id == salary.id).unwrap();
    assert_eq!(rent_view.total_paid, 1200.0);
    assert_eq!(salary_view.total_paid, 0.0);
    assert!(rent_view.current_period_payment.is_some());
    assert!(salary_view.current_period_payment.is_none());
    assert!(rent_view.payments.is_empty());

    let now = Utc::now();
    let month_fixed = service
        .get_fixed_transactions(201, Some(now.month()), Some(now.year()), chrono_tz::Tz::UTC)
        .await
        .unwrap();
    assert_eq!(month_fixed.len(), 2);
    assert_eq!(
        month_fixed
            .iter()
            .map(|entry| entry.total_paid)
            .sum::<f64>(),
        1200.0
    );

    let none = service
        .get_fixed_transactions(999, None, None, chrono_tz::Tz::UTC)
        .await
        .unwrap();
    assert!(none.is_empty());

    let detail = service
        .get_fixed_transaction_with_payments(201, &rent.id)
        .await
        .unwrap();
    assert_eq!(detail.total_paid, 1200.0);
    assert_eq!(detail.payments.len(), 1);
    assert_eq!(detail.payments[0].amount, 1200.0);
    assert!(detail.current_period_payment.is_some());

    let untouched = service
        .get_fixed_transaction_with_payments(201, &salary.id)
        .await
        .unwrap();
    assert_eq!(untouched.total_paid, 0.0);
    assert!(untouched.payments.is_empty());

    let variable = service
        .create_transaction(
            201,
            &create_request("outcome", "variable", 10.0, "Food & Groceries"),
        )
        .await
        .unwrap();
    assert!(
        service
            .get_fixed_transaction_with_payments(201, &variable.id)
            .await
            .is_err()
    );
    assert!(
        service
            .get_fixed_transaction_with_payments(999, &rent.id)
            .await
            .is_err()
    );

    db.cleanup().await;
}

#[tokio::test]
async fn service_movements_merge_variable_payments_and_pending_bills() {
    let Some(db) = test_database().await else {
        return;
    };
    let service = db.service();
    let user_id = 108;
    let now = Utc::now();

    let fixed_a = service
        .create_transaction(
            user_id,
            &fixed_request("outcome", "Housing & Utilities", "monthly"),
        )
        .await
        .unwrap();
    let fixed_b = service
        .create_transaction(
            user_id,
            &fixed_request("income", "Primary Income", "monthly"),
        )
        .await
        .unwrap();
    service
        .create_payment(
            user_id,
            &CreatePaymentRequest {
                transaction_id: fixed_b.id.clone(),
                amount: 800.0,
                date: Some(now - ChronoDuration::days(40)),
            },
        )
        .await
        .unwrap();
    let fixed_c = service
        .create_transaction(
            user_id,
            &fixed_request("outcome", "Taxes & Fees", "monthly"),
        )
        .await
        .unwrap();
    service
        .create_payment(
            user_id,
            &CreatePaymentRequest {
                transaction_id: fixed_c.id.clone(),
                amount: 100.0,
                date: None,
            },
        )
        .await
        .unwrap();

    let mut income = create_request("income", "variable", 500.0, "Side Income");
    income.date = Some(now - ChronoDuration::hours(1));
    service.create_transaction(user_id, &income).await.unwrap();
    let mut outcome = create_request("outcome", "variable", 50.0, "Food & Groceries");
    outcome.date = Some(now - ChronoDuration::days(7));
    service.create_transaction(user_id, &outcome).await.unwrap();

    let (movements, total) = service
        .get_movements(
            user_id,
            None,
            None,
            None,
            None,
            None,
            None,
            0,
            0,
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert_eq!(total, 6);
    assert_eq!(movements.len(), 6);
    assert_eq!(movements[0].source_type, "payment");
    assert_eq!(movements[0].amount, 100.0);
    assert!(movements[0].date >= movements[1].date);

    let pending: Vec<_> = movements
        .iter()
        .filter(|movement| movement.source_type == "fixed")
        .collect();
    assert_eq!(pending.len(), 2);
    let pending_a = pending
        .iter()
        .find(|movement| movement.transaction_id == fixed_a.id)
        .unwrap();
    let pending_b = pending
        .iter()
        .find(|movement| movement.transaction_id == fixed_b.id)
        .unwrap();
    assert!(!pending_a.paid);
    assert_eq!(pending_a.amount, 0.0);
    assert!(!pending_b.paid);
    assert_eq!(pending_b.amount, 800.0);
    assert!(
        pending
            .iter()
            .all(|movement| movement.transaction_id != fixed_c.id)
    );

    let month = now.month();
    let year = now.year();
    let (date_filtered, _) = service
        .get_movements(
            user_id,
            None,
            None,
            None,
            None,
            Some(month),
            Some(year),
            0,
            0,
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert!(
        date_filtered
            .iter()
            .all(|movement| movement.source_type != "fixed")
    );

    let (food, food_total) = service
        .get_movements(
            user_id,
            None,
            Some("Food & Groceries".to_string()),
            None,
            None,
            None,
            None,
            0,
            0,
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert_eq!(food_total, 1);
    assert_eq!(food[0].amount, 50.0);

    let (income_only, income_total) = service
        .get_movements(
            user_id,
            Some("income".to_string()),
            None,
            None,
            None,
            None,
            None,
            0,
            0,
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert_eq!(income_total, 3);
    assert!(
        income_only
            .iter()
            .all(|movement| movement.transaction_type == "income")
    );

    let (page_one, total) = service
        .get_movements(
            user_id,
            None,
            None,
            None,
            None,
            None,
            None,
            2,
            0,
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert_eq!(total, 6);
    assert_eq!(page_one.len(), 2);
    let (page_two, _) = service
        .get_movements(
            user_id,
            None,
            None,
            None,
            None,
            None,
            None,
            2,
            2,
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert_eq!(page_two.len(), 2);
    assert_ne!(page_one[0].id, page_two[0].id);
    let (past_end, _) = service
        .get_movements(
            user_id,
            None,
            None,
            None,
            None,
            None,
            None,
            2,
            999,
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert!(past_end.is_empty());

    let (none, none_total) = service
        .get_movements(
            888,
            None,
            None,
            None,
            None,
            None,
            None,
            0,
            0,
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert_eq!(none_total, 0);
    assert!(none.is_empty());

    db.cleanup().await;
}

#[tokio::test]
async fn service_summary_includes_variable_and_fixed_payment_totals() {
    let Some(db) = test_database().await else {
        return;
    };
    let service = db.service();
    let today = Utc::now().date_naive();

    let start = at(2026, 1, 1, 0);
    for request in [
        CreateTransactionRequest {
            date: Some(start),
            transaction_type: "income".into(),
            frequency: "variable".into(),
            amount: 1000.0,
            category: "Side Income".into(),
            ..Default::default()
        },
        CreateTransactionRequest {
            date: Some(start),
            transaction_type: "income".into(),
            frequency: "variable".into(),
            amount: 500.0,
            category: "Investments".into(),
            ..Default::default()
        },
        CreateTransactionRequest {
            date: Some(start),
            transaction_type: "outcome".into(),
            frequency: "variable".into(),
            amount: 200.0,
            category: "Food & Groceries".into(),
            ..Default::default()
        },
    ] {
        service.create_transaction(107, &request).await.unwrap();
    }

    let fixed = service
        .create_transaction(
            107,
            &CreateTransactionRequest {
                date: Some(start),
                transaction_type: "outcome".into(),
                frequency: "fixed".into(),
                payment_frequency: "monthly".into(),
                amount: 0.0,
                category: "Housing & Utilities".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    service
        .create_payment(
            107,
            &CreatePaymentRequest {
                transaction_id: fixed.id,
                amount: 300.0,
                date: Some(start),
            },
        )
        .await
        .unwrap();

    let summary = service
        .get_finance_summary(
            107,
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 1, 31).unwrap(),
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert_eq!(summary.period, "2026-01-01 to 2026-01-31");
    assert_eq!(summary.total_income, 1500.0);
    assert_eq!(summary.total_outcome, 500.0);
    assert_eq!(summary.balance, 1000.0);
    assert_eq!(summary.income_by_category.len(), 2);
    assert_eq!(summary.outcome_by_category.len(), 2);

    let housing = summary
        .outcome_by_category
        .iter()
        .find(|entry| entry.category_name == "Housing & Utilities")
        .unwrap();
    // The fixed transaction itself contributes 0 with count 1, then its
    // payment contributes 300 with count 1 (Go's Aggregate matches every
    // transaction in range, including fixed rows).
    assert_eq!(housing.total, 300.0);
    assert_eq!(housing.count, 2);
    assert!((housing.percentage - 60.0).abs() < 1e-9);

    let other_user = service
        .get_finance_summary(
            888,
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 1, 31).unwrap(),
            chrono_tz::Tz::UTC,
        )
        .await
        .unwrap();
    assert_eq!(other_user.total_income, 0.0);
    assert_eq!(other_user.total_outcome, 0.0);
    assert!(other_user.income_by_category.is_empty());
    assert!(other_user.outcome_by_category.is_empty());

    // Keep `today` referenced so the test documents that the range is fixed
    // and independent of the current date.
    let _ = today;

    db.cleanup().await;
}

#[tokio::test]
async fn service_monthly_stats_return_twelve_months() {
    let Some(db) = test_database().await else {
        return;
    };
    let service = db.service();
    let year = Utc::now().year();

    service
        .create_transaction(
            401,
            &create_request("income", "variable", 500.0, "Side Income"),
        )
        .await
        .unwrap();
    service
        .create_transaction(
            401,
            &create_request("outcome", "variable", 200.0, "Food & Groceries"),
        )
        .await
        .unwrap();

    let stats = service
        .get_monthly_stats(401, year, chrono_tz::Tz::UTC)
        .await
        .unwrap();
    assert_eq!(stats.len(), 12);
    let current = stats
        .iter()
        .find(|entry| entry.month == month_name(Utc::now().month()))
        .unwrap();
    assert_eq!(current.year, year);
    assert_eq!(current.total_income, 500.0);
    assert_eq!(current.total_outcome, 200.0);
    assert_eq!(current.balance, 300.0);
    assert_eq!(current.transaction_count, 2);

    let previous = service
        .get_monthly_stats(401, year - 1, chrono_tz::Tz::UTC)
        .await
        .unwrap();
    assert_eq!(previous.len(), 12);
    assert!(previous.iter().all(|entry| entry.balance == 0.0));

    let other_user = service
        .get_monthly_stats(402, year, chrono_tz::Tz::UTC)
        .await
        .unwrap();
    assert!(other_user.iter().all(|entry| entry.balance == 0.0));

    db.cleanup().await;
}

// ===========================================================================
// HTTP integration tests (central JWT + axum routing)
// ===========================================================================

const JWT_SECRET: &str = "finance-integration-test-secret-0123456789";

fn app_state(database: Database) -> AppState {
    let postgres = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_lazy("postgres://postgres:postgres@127.0.0.1:5432/postgres?sslmode=disable")
        .expect("lazy pool");
    let s3_config = aws_sdk_s3::config::Builder::new()
        .behavior_version(aws_config::BehaviorVersion::latest())
        .region(aws_config::Region::new("us-east-1"))
        .credentials_provider(aws_credential_types::Credentials::new(
            "test", "test", None, None, "test",
        ))
        .build();
    let images = ImageStore::from_client(
        aws_sdk_s3::Client::from_conf(s3_config),
        "test-bucket",
        "http://127.0.0.1",
        false,
    );

    AppState::new(
        Config::default(),
        Connections {
            postgres,
            mongo: database,
        },
        Arc::new(images),
        AppMetrics::new(),
        AuthConfig::new(JWT_SECRET),
    )
}

fn token(user_id: i64) -> String {
    issue_token(
        &AuthConfig::new(JWT_SECRET),
        user_id,
        "finance@example.com",
        "access",
        Duration::from_secs(3600),
    )
    .unwrap()
}

async fn send(
    router: axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (u16, Value) {
    let mut builder = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let body = match body {
        Some(value) => axum::body::Body::from(serde_json::to_vec(&value).unwrap()),
        None => axum::body::Body::empty(),
    };
    let response = router.oneshot(builder.body(body).unwrap()).await.unwrap();
    let status = response.status().as_u16();
    let bytes = http_body_util::BodyExt::collect(response.into_body())
        .await
        .unwrap()
        .to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, value)
}

#[tokio::test]
async fn http_requires_jwt_for_every_finance_route() {
    let Some(db) = test_database().await else {
        return;
    };
    let router = build_router(app_state(db.database.clone()), vec![finance::routes()]);

    let routes = [
        ("GET", "/api/finances/categories"),
        ("POST", "/api/finances/transactions"),
        ("GET", "/api/finances/transactions"),
        ("GET", "/api/finances/transactions/000000000000000000000000"),
        ("PUT", "/api/finances/transactions/000000000000000000000000"),
        (
            "DELETE",
            "/api/finances/transactions/000000000000000000000000",
        ),
        ("GET", "/api/finances/fixed-transactions"),
        (
            "GET",
            "/api/finances/fixed-transactions/000000000000000000000000",
        ),
        ("GET", "/api/finances/movements"),
        ("POST", "/api/finances/payments"),
        ("GET", "/api/finances/payments"),
        ("DELETE", "/api/finances/payments/000000000000000000000000"),
        (
            "GET",
            "/api/finances/summary?start_date=2026-01-01&end_date=2026-01-31",
        ),
        ("GET", "/api/finances/monthly-stats"),
    ];

    for (method, uri) in routes {
        let (status, body) = send(router.clone(), method, uri, None, None).await;
        assert_eq!(status, 401, "{method} {uri}");
        assert_eq!(body["error"], "Authorization header required");
    }

    let (status, _) = send(
        router,
        "GET",
        "/api/finances/categories",
        Some("not-a-jwt"),
        None,
    )
    .await;
    assert_eq!(status, 401);

    db.cleanup().await;
}

#[tokio::test]
async fn http_categories_and_transaction_contract() {
    let Some(db) = test_database().await else {
        return;
    };
    let router = build_router(app_state(db.database.clone()), vec![finance::routes()]);
    let auth = token(1);

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/categories",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["message"], "Categories retrieved successfully");
    assert_eq!(body["count"], 12);
    assert_eq!(body["data"].as_array().unwrap().len(), 12);

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/categories?type=income&frequency=fixed",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["count"], 1);
    assert_eq!(body["data"][0]["name"], "Primary Income");
    assert_eq!(body["data"][0]["applicableToFreq"], "fixed");

    let (status, created) = send(
        router.clone(),
        "POST",
        "/api/finances/transactions",
        Some(&auth),
        Some(json!({
            "type": "income",
            "frequency": "variable",
            "amount": 500.0,
            "category": "Side Income",
            "description": "Freelance"
        })),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(created["message"], "Transaction created successfully");
    assert_eq!(created["data"]["type"], "income");
    assert_eq!(created["data"]["categoryName"], "Side Income");
    assert_eq!(created["data"]["amount"], 500.0);
    assert_eq!(created["data"]["userId"], 1);
    assert!(created["data"].get("paymentFrequency").is_none());
    let id = created["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = send(
        router.clone(),
        "GET",
        &format!("/api/finances/transactions/{id}"),
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["id"], id);

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/transactions",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["count"], 1);
    assert_eq!(body["data"].as_array().unwrap().len(), 1);

    let (status, body) = send(
        router.clone(),
        "PUT",
        &format!("/api/finances/transactions/{id}"),
        Some(&auth),
        Some(json!({ "amount": 650.0, "description": "Updated" })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["message"], "Transaction updated successfully");
    assert_eq!(body["data"]["amount"], 650.0);
    assert_eq!(body["data"]["description"], "Updated");

    let (status, body) = send(
        router.clone(),
        "DELETE",
        &format!("/api/finances/transactions/{id}"),
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["message"], "Transaction deleted successfully");

    let (status, body) = send(
        router,
        "GET",
        &format!("/api/finances/transactions/{id}"),
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(body["error"], "transaction not found");

    db.cleanup().await;
}

#[tokio::test]
async fn http_validation_errors_match_go_messages_and_statuses() {
    let Some(db) = test_database().await else {
        return;
    };
    let router = build_router(app_state(db.database.clone()), vec![finance::routes()]);
    let auth = token(1);

    let cases = [
        (json!({"invalid": "json"}), "Invalid request"),
        (json!({"type": "income"}), "Invalid request"),
        (
            json!({"type": "invalid", "frequency": "variable", "amount": 10, "category": "Side Income"}),
            "Invalid request",
        ),
        (
            json!({"type": "income", "frequency": "variable", "amount": -5, "category": "Side Income"}),
            "Invalid request",
        ),
        (
            json!({"type": "income", "frequency": "variable", "amount": 5, "category": "Nope"}),
            "invalid category",
        ),
    ];
    for (payload, expected) in cases {
        let (status, body) = send(
            router.clone(),
            "POST",
            "/api/finances/transactions",
            Some(&auth),
            Some(payload),
        )
        .await;
        assert_eq!(status, 400);
        assert_eq!(body["error"], expected);
    }

    let (status, body) = send(
        router.clone(),
        "POST",
        "/api/finances/transactions",
        Some(&auth),
        Some(json!({"type": "income", "frequency": "variable", "amount": 5, "category": "Side Income", "description": "x".repeat(501)})),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"], "Invalid request");

    let (status, body) = send(
        router.clone(),
        "PUT",
        "/api/finances/transactions/000000000000000000000000",
        Some(&auth),
        Some(json!({"amount": "not-a-number"})),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"], "Invalid request");

    let (status, body) = send(
        router.clone(),
        "PUT",
        "/api/finances/transactions/000000000000000000000000",
        Some(&auth),
        Some(json!({"amount": 10})),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"], "transaction not found");

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/transactions/invalid-id",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(body["error"], "invalid transaction ID");

    let (status, body) = send(
        router,
        "GET",
        "/api/finances/payments?transaction_id=invalid",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"], "Invalid transaction_id format");

    db.cleanup().await;
}

#[tokio::test]
async fn http_fixed_transactions_payments_and_ownership() {
    let Some(db) = test_database().await else {
        return;
    };
    let router = build_router(app_state(db.database.clone()), vec![finance::routes()]);
    let owner = token(1);
    let stranger = token(2);

    let (status, created) = send(
        router.clone(),
        "POST",
        "/api/finances/transactions",
        Some(&owner),
        Some(json!({
            "type": "outcome",
            "frequency": "fixed",
            "amount": 1200.0,
            "category": "Housing & Utilities"
        })),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(created["data"]["amount"], 0.0);
    assert_eq!(created["data"]["paymentFrequency"], "monthly");
    let fixed_id = created["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/fixed-transactions",
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["count"], 1);
    assert_eq!(body["data"][0]["totalPaid"], 0.0);
    assert!(body["data"][0].get("currentPeriodPayment").is_none());

    let (status, body) = send(
        router.clone(),
        "POST",
        "/api/finances/payments",
        Some(&owner),
        Some(json!({ "transactionId": fixed_id, "amount": 1200.0 })),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(body["message"], "Payment created successfully");
    assert_eq!(body["data"]["transactionId"], fixed_id);
    let payment_id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = send(
        router.clone(),
        "POST",
        "/api/finances/payments",
        Some(&owner),
        Some(json!({ "transactionId": fixed_id, "amount": 1200.0 })),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"], "payment already exists for this period");

    let (status, body) = send(
        router.clone(),
        "GET",
        &format!("/api/finances/fixed-transactions/{fixed_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["totalPaid"], 1200.0);
    assert_eq!(body["data"]["payments"].as_array().unwrap().len(), 1);
    assert!(body["data"].get("currentPeriodPayment").is_some());

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/payments",
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["count"], 1);
    assert_eq!(body["data"][0]["amount"], 1200.0);

    // Ownership: another authenticated user must not see or mutate the bill.
    let (status, body) = send(
        router.clone(),
        "GET",
        &format!("/api/finances/fixed-transactions/{fixed_id}"),
        Some(&stranger),
        None,
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(body["error"], "transaction not found");

    let (status, _) = send(
        router.clone(),
        "DELETE",
        &format!("/api/finances/payments/{payment_id}"),
        Some(&stranger),
        None,
    )
    .await;
    assert_eq!(status, 400);

    let (status, body) = send(
        router,
        "DELETE",
        &format!("/api/finances/payments/{payment_id}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["message"], "Payment deleted successfully");

    db.cleanup().await;
}

#[tokio::test]
async fn http_movements_summary_and_monthly_stats_contract() {
    let Some(db) = test_database().await else {
        return;
    };
    let router = build_router(app_state(db.database.clone()), vec![finance::routes()]);
    let auth = token(1);

    let (status, _) = send(
        router.clone(),
        "POST",
        "/api/finances/transactions",
        Some(&auth),
        Some(json!({
            "type": "income",
            "frequency": "variable",
            "amount": 500.0,
            "category": "Side Income"
        })),
    )
    .await;
    assert_eq!(status, 201);

    let (status, fixed) = send(
        router.clone(),
        "POST",
        "/api/finances/transactions",
        Some(&auth),
        Some(json!({
            "type": "outcome",
            "frequency": "fixed",
            "category": "Housing & Utilities"
        })),
    )
    .await;
    assert_eq!(status, 201);
    let fixed_id = fixed["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/movements?limit=10",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["message"], "Movements retrieved successfully");
    assert_eq!(body["total"], 2);
    assert_eq!(body["count"], 2);
    let pending = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|movement| movement["sourceType"] == "fixed")
        .unwrap();
    assert_eq!(pending["paid"], false);
    assert_eq!(pending["transactionId"], fixed_id);

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/movements?limit=1&offset=1",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["count"], 1);
    assert_eq!(body["total"], 2);

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/movements?limit=abc&offset=-1&month=99",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["total"], 2);

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/summary",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(
        body["error"],
        "start_date and end_date are required (format: 2006-01-02)"
    );

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/summary?start_date=01-01-2024&end_date=2024-01-31",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"], "Invalid start_date format");

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/summary?start_date=2024-01-01&end_date=31-01-2024",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"], "Invalid end_date format");

    let today = Utc::now().date_naive();
    let (status, body) = send(
        router.clone(),
        "GET",
        &format!(
            "/api/finances/summary?start_date={}&end_date={}",
            today.format("%Y-%m-%d"),
            today.format("%Y-%m-%d")
        ),
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["message"], "Finance summary retrieved successfully");
    assert_eq!(body["data"]["period"], format!("{} to {}", today, today));
    assert!(body["data"]["incomeByCategory"].is_array());
    assert!(body["data"]["outcomeByCategory"].is_array());

    let year = Utc::now().year();
    let (status, body) = send(
        router.clone(),
        "GET",
        &format!("/api/finances/monthly-stats?year={year}"),
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["year"], year);
    assert_eq!(body["data"].as_array().unwrap().len(), 12);
    assert_eq!(body["data"][0]["month"], "January");

    let (status, body) = send(
        router.clone(),
        "GET",
        "/api/finances/monthly-stats",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["year"], year);

    for invalid in ["not-a-number", "1999", "2101"] {
        let (status, body) = send(
            router.clone(),
            "GET",
            &format!("/api/finances/monthly-stats?year={invalid}"),
            Some(&auth),
            None,
        )
        .await;
        assert_eq!(status, 400);
        assert_eq!(body["error"], "Invalid year");
    }

    db.cleanup().await;
}

#[tokio::test]
async fn http_payment_validation_and_not_found_cases() {
    let Some(db) = test_database().await else {
        return;
    };
    let router = build_router(app_state(db.database.clone()), vec![finance::routes()]);
    let auth = token(1);

    for payload in [
        json!({ "amount": 100.0 }),
        json!({ "transactionId": "000000000000000000000000", "amount": 0 }),
        json!({ "transactionId": "000000000000000000000000", "amount": -1 }),
        json!({ "transactionId": "not-an-id", "amount": 10 }),
    ] {
        let (status, body) = send(
            router.clone(),
            "POST",
            "/api/finances/payments",
            Some(&auth),
            Some(payload),
        )
        .await;
        assert_eq!(status, 400);
        assert!(body["error"].is_string());
    }

    let (status, body) = send(
        router.clone(),
        "POST",
        "/api/finances/payments",
        Some(&auth),
        Some(json!({ "transactionId": "000000000000000000000000", "amount": 100 })),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"], "transaction not found");

    let (status, body) = send(
        router,
        "DELETE",
        "/api/finances/payments/invalid-id",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"], "invalid payment ID");

    db.cleanup().await;
}

#[tokio::test]
async fn http_timezone_header_affects_month_filtering() {
    let Some(db) = test_database().await else {
        return;
    };
    let router = build_router(app_state(db.database.clone()), vec![finance::routes()]);
    let auth = token(1);

    // Create a transaction on 1 February at 00:30 UTC. In America/New_York it
    // is still 31 January, so a January filter for that timezone must include
    // it while a UTC January filter must not.
    let created = life_tracker_backend::domains::finance::FinanceService::new(
        &db.database,
        AppMetrics::new(),
    )
    .create_transaction(
        1,
        &CreateTransactionRequest {
            date: Some(Utc.with_ymd_and_hms(2026, 2, 1, 0, 30, 0).unwrap()),
            transaction_type: "income".into(),
            frequency: "variable".into(),
            payment_frequency: String::new(),
            description: String::new(),
            amount: 77.0,
            category: "Side Income".into(),
        },
    )
    .await
    .unwrap();
    assert!(!created.id.is_empty());

    let uri = "/api/finances/transactions?month=1&year=2026";
    let (status, utc) = send(router.clone(), "GET", uri, Some(&auth), None).await;
    assert_eq!(status, 200);
    assert_eq!(utc["count"], 0);

    let request = axum::http::Request::builder()
        .method("GET")
        .uri(uri)
        .header("authorization", format!("Bearer {auth}"))
        .header("x-timezone", "America/New_York")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = http_body_util::BodyExt::collect(response.into_body())
        .await
        .unwrap()
        .to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, 200);
    assert_eq!(body["count"], 1);

    db.cleanup().await;
}
