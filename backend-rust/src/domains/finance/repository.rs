//! MongoDB repositories for transactions and payments.
//!
//! Query shapes, sort orders, limit semantics, aggregation pipelines and BSON
//! date boundaries are ported 1:1 from
//! `backend/internal/domain/finance/repository/finance_repository.go`.

use chrono::{DateTime, Datelike, Utc};
use chrono_tz::Tz;
use futures::TryStreamExt;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{Bson, Document, doc};
use mongodb::{Collection, Database};

use super::model::{PAYMENT_FREQUENCY_BIMONTHLY, PAYMENT_FREQUENCY_YEARLY, Transaction};
use super::util::to_bson_millis;

/// Repository failures. Not-found variants preserve the Go sentinel errors;
/// every other database failure is surfaced as a generic database error.
#[derive(Debug, thiserror::Error)]
pub enum RepositoryError {
    #[error("transaction not found")]
    TransactionNotFound,
    #[error("payment not found")]
    PaymentNotFound,
    #[error("database error: {0}")]
    Database(#[from] mongodb::error::Error),
}

impl RepositoryError {
    pub fn is_transaction_not_found(&self) -> bool {
        matches!(self, Self::TransactionNotFound)
    }

    pub fn is_payment_not_found(&self) -> bool {
        matches!(self, Self::PaymentNotFound)
    }
}

#[derive(Debug, Clone, Default)]
pub struct TransactionFilter {
    pub user_id: i64,
    pub transaction_type: Option<String>,
    pub frequency: Option<String>,
    pub category: Option<String>,
    pub start_date: Option<DateTime<Utc>>,
    pub end_date: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default)]
pub struct PaymentFilter {
    pub user_id: i64,
    pub transaction_id: Option<ObjectId>,
    pub start_date: Option<DateTime<Utc>>,
    pub end_date: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AggregationResult {
    pub transaction_type: String,
    pub category: String,
    pub total: f64,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MonthlyAggregationResult {
    pub transaction_type: String,
    pub month: i64,
    pub total: f64,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaymentAggregationResult {
    pub transaction_id: ObjectId,
    pub total: f64,
    pub count: i64,
}

#[derive(Clone)]
pub struct TransactionRepository {
    collection: Collection<Transaction>,
}

impl TransactionRepository {
    pub fn new(database: &Database) -> Self {
        Self {
            collection: database.collection("transactions"),
        }
    }

    pub async fn create(&self, transaction: &mut Transaction) -> Result<(), RepositoryError> {
        let result = self.collection.insert_one(&*transaction).await?;
        if let Bson::ObjectId(id) = result.inserted_id {
            transaction.id = id;
        }
        Ok(())
    }

    pub async fn find_by_id(
        &self,
        id: ObjectId,
        user_id: i64,
    ) -> Result<Transaction, RepositoryError> {
        self.collection
            .find_one(doc! { "_id": id, "userId": user_id })
            .await?
            .ok_or(RepositoryError::TransactionNotFound)
    }

    pub async fn find_by_filter(
        &self,
        filter: TransactionFilter,
        limit: i64,
    ) -> Result<Vec<Transaction>, RepositoryError> {
        let mut query = Document::new();
        query.insert("userId", filter.user_id);

        if let Some(value) = filter.transaction_type {
            query.insert("type", value);
        }
        if let Some(value) = filter.frequency {
            query.insert("frequency", value);
        }
        if let Some(value) = filter.category {
            query.insert("category", value);
        }
        if let Some(date_filter) = date_range_filter(filter.start_date, filter.end_date) {
            query.insert("date", date_filter);
        }

        let mut find = self.collection.find(query).sort(doc! { "date": -1 });
        if limit > 0 {
            find = find.limit(limit);
        }

        let items: Vec<Transaction> = find.await?.try_collect().await?;
        Ok(items)
    }

    pub async fn find_fixed_transactions(
        &self,
        user_id: i64,
    ) -> Result<Vec<Transaction>, RepositoryError> {
        let items: Vec<Transaction> = self
            .collection
            .find(doc! { "userId": user_id, "frequency": "fixed" })
            .sort(doc! { "createdAt": -1 })
            .await?
            .try_collect()
            .await?;
        Ok(items)
    }

    pub async fn update(&self, id: ObjectId, updates: Document) -> Result<(), RepositoryError> {
        self.collection
            .update_one(doc! { "_id": id }, doc! { "$set": updates })
            .await?;
        Ok(())
    }

    pub async fn delete(&self, id: ObjectId, user_id: i64) -> Result<(), RepositoryError> {
        let result = self
            .collection
            .delete_one(doc! { "_id": id, "userId": user_id })
            .await?;
        if result.deleted_count == 0 {
            return Err(RepositoryError::TransactionNotFound);
        }
        Ok(())
    }

    pub async fn aggregate(
        &self,
        user_id: i64,
        start_date: DateTime<Utc>,
        end_date: DateTime<Utc>,
    ) -> Result<Vec<AggregationResult>, RepositoryError> {
        let pipeline = vec![
            doc! {
                "$match": {
                    "userId": user_id,
                    "date": {
                        "$gte": to_bson_millis(start_date),
                        "$lte": to_bson_millis(end_date),
                    },
                },
            },
            doc! {
                "$group": {
                    "_id": {
                        "type": "$type",
                        "category": "$category",
                    },
                    "total": { "$sum": "$amount" },
                    "count": { "$sum": 1 },
                },
            },
        ];

        let mut cursor = self.collection.aggregate(pipeline).await?;
        let mut results = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            let id = document.get_document("_id").ok();
            results.push(AggregationResult {
                transaction_type: id
                    .and_then(|id| id.get_str("type").ok())
                    .unwrap_or_default()
                    .to_string(),
                category: id
                    .and_then(|id| id.get_str("category").ok())
                    .unwrap_or_default()
                    .to_string(),
                total: numeric_f64(&document, "total"),
                count: numeric_i64(&document, "count"),
            });
        }
        Ok(results)
    }

    pub async fn aggregate_monthly(
        &self,
        user_id: i64,
        year: i32,
        loc: Tz,
    ) -> Result<Vec<MonthlyAggregationResult>, RepositoryError> {
        let start_date = super::util::year_start(loc, year);
        let end_date = super::util::year_end(loc, year);
        let timezone = loc.name().to_string();

        let pipeline = vec![
            doc! {
                "$match": {
                    "userId": user_id,
                    "date": {
                        "$gte": to_bson_millis(start_date),
                        "$lte": to_bson_millis(end_date),
                    },
                },
            },
            doc! {
                "$addFields": {
                    "localDate": {
                        "$dateToParts": {
                            "date": "$date",
                            "timezone": timezone,
                        },
                    },
                },
            },
            doc! {
                "$group": {
                    "_id": {
                        "month": "$localDate.month",
                        "type": "$type",
                    },
                    "total": { "$sum": "$amount" },
                    "count": { "$sum": 1 },
                },
            },
        ];

        let mut cursor = self.collection.aggregate(pipeline).await?;
        let mut results = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            let id = document.get_document("_id").ok();
            results.push(MonthlyAggregationResult {
                transaction_type: id
                    .and_then(|id| id.get_str("type").ok())
                    .unwrap_or_default()
                    .to_string(),
                month: id
                    .and_then(|id| id.get_i64("month").ok())
                    .or_else(|| id.and_then(|id| id.get_i32("month").ok()).map(i64::from))
                    .or_else(|| {
                        id.and_then(|id| id.get_f64("month").ok())
                            .map(|value| value as i64)
                    })
                    .unwrap_or_default(),
                total: numeric_f64(&document, "total"),
                count: numeric_i64(&document, "count"),
            });
        }
        Ok(results)
    }
}

#[derive(Clone)]
pub struct PaymentRepository {
    collection: Collection<Payment>,
}

use super::model::Payment;

impl PaymentRepository {
    pub fn new(database: &Database) -> Self {
        Self {
            collection: database.collection("payments"),
        }
    }

    pub async fn create(&self, payment: &mut Payment) -> Result<(), RepositoryError> {
        let result = self.collection.insert_one(&*payment).await?;
        if let Bson::ObjectId(id) = result.inserted_id {
            payment.id = id;
        }
        Ok(())
    }

    pub async fn find_by_id(&self, id: ObjectId, user_id: i64) -> Result<Payment, RepositoryError> {
        self.collection
            .find_one(doc! { "_id": id, "userId": user_id })
            .await?
            .ok_or(RepositoryError::PaymentNotFound)
    }

    pub async fn find_by_transaction_id(
        &self,
        transaction_id: ObjectId,
        user_id: i64,
    ) -> Result<Vec<Payment>, RepositoryError> {
        let items: Vec<Payment> = self
            .collection
            .find(doc! { "transactionId": transaction_id, "userId": user_id })
            .sort(doc! { "date": -1 })
            .await?
            .try_collect()
            .await?;
        Ok(items)
    }

    pub async fn find_by_filter(
        &self,
        filter: PaymentFilter,
        limit: i64,
    ) -> Result<Vec<Payment>, RepositoryError> {
        let mut query = Document::new();
        query.insert("userId", filter.user_id);
        if let Some(transaction_id) = filter.transaction_id {
            query.insert("transactionId", transaction_id);
        }
        if let Some(date_filter) = date_range_filter(filter.start_date, filter.end_date) {
            query.insert("date", date_filter);
        }

        let mut find = self.collection.find(query).sort(doc! { "date": -1 });
        if limit > 0 {
            find = find.limit(limit);
        }

        let items: Vec<Payment> = find.await?.try_collect().await?;
        Ok(items)
    }

    /// Current payment period lookup. The Go implementation derives the
    /// calendar month from `time.Now()` in the server's local zone and builds
    /// UTC boundaries, which this mirrors via `chrono::Local`.
    pub async fn find_current_period_payment(
        &self,
        transaction_id: ObjectId,
        user_id: i64,
        frequency: &str,
    ) -> Result<Option<Payment>, RepositoryError> {
        let now = chrono::Local::now();
        let (start, end) = current_period_bounds(frequency, now.year(), now.month());

        self.collection
            .find_one(doc! {
                "transactionId": transaction_id,
                "userId": user_id,
                "date": {
                    "$gte": to_bson_millis(start),
                    "$lte": to_bson_millis(end),
                },
            })
            .await
            .map_err(RepositoryError::from)
    }

    pub async fn delete(&self, id: ObjectId, user_id: i64) -> Result<(), RepositoryError> {
        let result = self
            .collection
            .delete_one(doc! { "_id": id, "userId": user_id })
            .await?;
        if result.deleted_count == 0 {
            return Err(RepositoryError::PaymentNotFound);
        }
        Ok(())
    }

    pub async fn delete_by_transaction_id(
        &self,
        transaction_id: ObjectId,
        user_id: i64,
    ) -> Result<(), RepositoryError> {
        self.collection
            .delete_many(doc! { "transactionId": transaction_id, "userId": user_id })
            .await?;
        Ok(())
    }

    pub async fn aggregate_by_transaction(
        &self,
        transaction_ids: &[ObjectId],
        user_id: i64,
    ) -> Result<Vec<PaymentAggregationResult>, RepositoryError> {
        if transaction_ids.is_empty() {
            return Ok(Vec::new());
        }

        let pipeline = vec![
            doc! {
                "$match": {
                    "userId": user_id,
                    "transactionId": {
                        "$in": transaction_ids
                            .iter()
                            .copied()
                            .map(Bson::ObjectId)
                            .collect::<Vec<_>>(),
                    },
                },
            },
            doc! {
                "$group": {
                    "_id": "$transactionId",
                    "total": { "$sum": "$amount" },
                    "count": { "$sum": 1 },
                },
            },
        ];

        self.run_payment_aggregation(pipeline).await
    }

    pub async fn aggregate_by_date_range(
        &self,
        user_id: i64,
        start_date: DateTime<Utc>,
        end_date: DateTime<Utc>,
    ) -> Result<Vec<PaymentAggregationResult>, RepositoryError> {
        let pipeline = vec![
            doc! {
                "$match": {
                    "userId": user_id,
                    "date": {
                        "$gte": to_bson_millis(start_date),
                        "$lte": to_bson_millis(end_date),
                    },
                },
            },
            doc! {
                "$group": {
                    "_id": "$transactionId",
                    "total": { "$sum": "$amount" },
                    "count": { "$sum": 1 },
                },
            },
        ];

        self.run_payment_aggregation(pipeline).await
    }

    async fn run_payment_aggregation(
        &self,
        pipeline: Vec<Document>,
    ) -> Result<Vec<PaymentAggregationResult>, RepositoryError> {
        let mut cursor = self.collection.aggregate(pipeline).await?;
        let mut results = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            results.push(PaymentAggregationResult {
                transaction_id: document
                    .get_object_id("_id")
                    .unwrap_or_else(|_| ObjectId::from_bytes([0u8; 12])),
                total: numeric_f64(&document, "total"),
                count: numeric_i64(&document, "count"),
            });
        }
        Ok(results)
    }
}

fn date_range_filter(
    start_date: Option<DateTime<Utc>>,
    end_date: Option<DateTime<Utc>>,
) -> Option<Document> {
    if start_date.is_none() && end_date.is_none() {
        return None;
    }
    let mut filter = Document::new();
    if let Some(start) = start_date {
        filter.insert("$gte", to_bson_millis(start));
    }
    if let Some(end) = end_date {
        filter.insert("$lte", to_bson_millis(end));
    }
    Some(filter)
}

/// UTC boundaries for the current payment period, mirroring
/// `FindCurrentPeriodPayment` (server-local year/month + UTC construction).
fn current_period_bounds(frequency: &str, year: i32, month: u32) -> (DateTime<Utc>, DateTime<Utc>) {
    use chrono::TimeZone;

    let (start_date, end_date) = match frequency {
        PAYMENT_FREQUENCY_BIMONTHLY => {
            let period = (month - 1) / 2;
            let start_month = period * 2 + 1;
            let start = Utc
                .with_ymd_and_hms(year, start_month, 1, 0, 0, 0)
                .single()
                .expect("valid bimonthly start");
            let end = if start_month + 2 > 12 {
                Utc.with_ymd_and_hms(year + 1, start_month + 2 - 12, 1, 0, 0, 0)
                    .single()
                    .expect("valid bimonthly end")
            } else {
                Utc.with_ymd_and_hms(year, start_month + 2, 1, 0, 0, 0)
                    .single()
                    .expect("valid bimonthly end")
            } - chrono::Duration::nanoseconds(1);
            (start, end)
        }
        PAYMENT_FREQUENCY_YEARLY => {
            let start = Utc
                .with_ymd_and_hms(year, 1, 1, 0, 0, 0)
                .single()
                .expect("valid yearly start");
            let end = Utc
                .with_ymd_and_hms(year, 12, 31, 23, 59, 59)
                .single()
                .expect("valid yearly end")
                + chrono::Duration::nanoseconds(999_999_999);
            (start, end)
        }
        _ => {
            let start = Utc
                .with_ymd_and_hms(year, month, 1, 0, 0, 0)
                .single()
                .expect("valid monthly start");
            let end = if month == 12 {
                Utc.with_ymd_and_hms(year + 1, 1, 1, 0, 0, 0)
                    .single()
                    .expect("valid monthly end")
            } else {
                Utc.with_ymd_and_hms(year, month + 1, 1, 0, 0, 0)
                    .single()
                    .expect("valid monthly end")
            } - chrono::Duration::nanoseconds(1);
            (start, end)
        }
    };

    (start_date, end_date)
}

fn numeric_f64(document: &Document, key: &str) -> f64 {
    match document.get(key) {
        Some(Bson::Double(value)) => *value,
        Some(Bson::Int32(value)) => f64::from(*value),
        Some(Bson::Int64(value)) => *value as f64,
        _ => 0.0,
    }
}

fn numeric_i64(document: &Document, key: &str) -> i64 {
    match document.get(key) {
        Some(Bson::Int64(value)) => *value,
        Some(Bson::Int32(value)) => i64::from(*value),
        Some(Bson::Double(value)) => *value as i64,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, TimeZone, Timelike};

    #[test]
    fn date_range_filter_uses_inclusive_bounds() {
        let start = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        let end = start + chrono::Duration::days(2);
        let filter = date_range_filter(Some(start), Some(end)).unwrap();
        assert!(filter.contains_key("$gte"));
        assert!(filter.contains_key("$lte"));

        assert!(date_range_filter(None, None).is_none());
    }

    #[test]
    fn monthly_period_bounds_are_utc_month_start_to_end() {
        let (start, end) = current_period_bounds("monthly", 2026, 2);
        assert_eq!(start, Utc.with_ymd_and_hms(2026, 2, 1, 0, 0, 0).unwrap());
        let end_local = end;
        assert_eq!((end_local.month(), end_local.day()), (2, 28));
        assert_eq!((end_local.hour(), end_local.minute()), (23, 59));
        assert_eq!(end_local.timestamp_subsec_nanos(), 999_999_999);
    }

    #[test]
    fn bimonthly_period_bounds_cover_two_months() {
        let (start, end) = current_period_bounds("bimonthly", 2026, 3);
        assert_eq!(start, Utc.with_ymd_and_hms(2026, 3, 1, 0, 0, 0).unwrap());
        assert_eq!(end.month(), 4);
        assert_eq!(end.day(), 30);

        let (start, _) = current_period_bounds("bimonthly", 2026, 12);
        assert_eq!(start.month(), 11);
    }

    #[test]
    fn yearly_period_spans_calendar_year() {
        let (start, end) = current_period_bounds("yearly", 2026, 6);
        assert_eq!(start, Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap());
        assert_eq!((end.month(), end.day(), end.hour()), (12, 31, 23));
    }

    #[test]
    fn unknown_frequency_falls_back_to_monthly() {
        let (start, _) = current_period_bounds("", 2026, 5);
        assert_eq!(start, Utc.with_ymd_and_hms(2026, 5, 1, 0, 0, 0).unwrap());
    }

    #[test]
    fn numeric_decoding_accepts_all_bson_number_types() {
        let document = doc! { "a": 1.5, "b": 2i32, "c": 3i64, "d": "x" };
        assert_eq!(numeric_f64(&document, "a"), 1.5);
        assert_eq!(numeric_f64(&document, "b"), 2.0);
        assert_eq!(numeric_f64(&document, "c"), 3.0);
        assert_eq!(numeric_f64(&document, "d"), 0.0);
        assert_eq!(numeric_i64(&document, "b"), 2);
        assert_eq!(numeric_i64(&document, "c"), 3);
        assert_eq!(numeric_i64(&document, "a"), 1);
    }
}
