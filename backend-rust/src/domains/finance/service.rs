//! Finance business logic.
//!
//! This is a direct port of `backend/internal/domain/finance/service`:
//! validation, fixed-transaction payment rules, the unified movements feed,
//! summary aggregation and monthly stats. Prometheus domain counters from the
//! Go implementation are not wired here because the Rust foundation exposes
//! only HTTP metrics; see the port report for that difference.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use chrono_tz::Tz;
use mongodb::Database;
use mongodb::bson::oid::ObjectId;

use crate::infrastructure::AppMetrics;

use super::dto::{
    CategoryResponse, CategorySummary, CreatePaymentRequest, CreateTransactionRequest,
    FinanceSummaryResponse, FixedTransactionResponse, MonthlyStatsResponse, MovementResponse,
    PaymentResponse, PaymentSummary, TransactionResponse, UpdateTransactionRequest,
};
use super::model::{
    self, Payment, TRANSACTION_FREQUENCY_FIXED, TRANSACTION_FREQUENCY_VARIABLE, Transaction,
};
use super::repository::{
    AggregationResult, PaymentAggregationResult, PaymentFilter, PaymentRepository,
    TransactionFilter, TransactionRepository,
};
use super::util;

/// Service error carrying the exact user-facing message Go returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceError(pub String);

impl ServiceError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub fn message(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ServiceError {}

pub type ServiceResult<T> = Result<T, ServiceError>;

#[derive(Clone)]
pub struct FinanceService {
    pub transactions: TransactionRepository,
    pub payments: PaymentRepository,
    metrics: Arc<AppMetrics>,
}

impl FinanceService {
    pub fn new(database: &Database, metrics: Arc<AppMetrics>) -> Self {
        Self {
            transactions: TransactionRepository::new(database),
            payments: PaymentRepository::new(database),
            metrics,
        }
    }

    // --- Categories -------------------------------------------------------

    pub fn get_categories(
        &self,
        transaction_type: Option<&str>,
        frequency: Option<&str>,
    ) -> Vec<CategoryResponse> {
        model::filtered_categories(transaction_type, frequency)
            .into_iter()
            .map(|category| CategoryResponse {
                name: category.name.to_string(),
                category_type: category.category_type.to_string(),
                icon: category.icon.to_string(),
                applicable_to_freq: category.applicable_to_freq.to_string(),
            })
            .collect()
    }

    // --- Transactions -----------------------------------------------------

    pub async fn create_transaction(
        &self,
        user_id: i64,
        request: &CreateTransactionRequest,
    ) -> ServiceResult<TransactionResponse> {
        if !model::is_valid_category_name(&request.category) {
            return Err(ServiceError::new("invalid category"));
        }

        let transaction_date = request.date.unwrap_or_else(Utc::now);
        let created_at = Utc::now();
        let updated_at = Utc::now();

        let mut transaction = Transaction {
            id: ObjectId::new(),
            user_id,
            transaction_type: request.transaction_type.clone(),
            frequency: request.frequency.clone(),
            payment_frequency: String::new(),
            amount: request.amount,
            category: request.category.clone(),
            description: request.description.clone(),
            date: transaction_date,
            created_at,
            updated_at,
        };

        if request.frequency == TRANSACTION_FREQUENCY_FIXED {
            transaction.amount = 0.0;
            transaction.payment_frequency = if request.payment_frequency.is_empty() {
                model::PAYMENT_FREQUENCY_MONTHLY.to_string()
            } else {
                request.payment_frequency.clone()
            };
        }

        self.transactions
            .create(&mut transaction)
            .await
            .map_err(|_| ServiceError::new("failed to create transaction"))?;

        self.metrics.record_transaction_created(
            &transaction.transaction_type,
            &transaction.category,
            transaction.amount,
            transaction.is_fixed(),
        );

        Ok(transaction.to_response())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn get_transactions(
        &self,
        user_id: i64,
        transaction_type: Option<String>,
        frequency: Option<String>,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
        month: Option<u32>,
        year: Option<i32>,
        category: Option<String>,
        limit: i64,
        loc: Tz,
    ) -> ServiceResult<Vec<TransactionResponse>> {
        let (effective_start, effective_end) =
            calculate_date_range(start_date, end_date, month, year, loc);

        let transactions = self
            .transactions
            .find_by_filter(
                TransactionFilter {
                    user_id,
                    transaction_type,
                    frequency,
                    category,
                    start_date: effective_start,
                    end_date: effective_end,
                },
                limit,
            )
            .await
            .map_err(|_| ServiceError::new("failed to fetch transactions"))?;

        Ok(transactions.iter().map(Transaction::to_response).collect())
    }

    pub async fn get_fixed_transactions(
        &self,
        user_id: i64,
        month: Option<u32>,
        year: Option<i32>,
        loc: Tz,
    ) -> ServiceResult<Vec<FixedTransactionResponse>> {
        let transactions = self
            .transactions
            .find_fixed_transactions(user_id)
            .await
            .map_err(|_| ServiceError::new("failed to fetch fixed transactions"))?;

        if transactions.is_empty() {
            return Ok(Vec::new());
        }

        let transaction_ids: Vec<ObjectId> = transactions
            .iter()
            .map(|transaction| transaction.id)
            .collect();

        let aggregations = match (month, year) {
            (Some(month), Some(year)) => {
                let start_date = util::month_start(loc, year, month);
                let end_date = util::month_end(loc, year, month);
                self.payments
                    .aggregate_by_date_range(user_id, start_date, end_date)
                    .await
            }
            _ => {
                self.payments
                    .aggregate_by_transaction(&transaction_ids, user_id)
                    .await
            }
        }
        .map_err(|_| ServiceError::new("failed to fetch payment aggregations"))?;

        let payment_totals: HashMap<ObjectId, f64> = aggregations
            .into_iter()
            .map(|aggregation| (aggregation.transaction_id, aggregation.total))
            .collect();

        let mut responses = Vec::with_capacity(transactions.len());
        for transaction in &transactions {
            let total_paid = payment_totals.get(&transaction.id).copied().unwrap_or(0.0);

            let current_period_payment = self
                .payments
                .find_current_period_payment(
                    transaction.id,
                    user_id,
                    &transaction.payment_frequency,
                )
                .await
                .ok()
                .flatten()
                .map(|payment| payment.to_summary());

            responses.push(transaction.to_fixed_response(total_paid, None, current_period_payment));
        }

        Ok(responses)
    }

    pub async fn get_transaction(
        &self,
        user_id: i64,
        transaction_id: &str,
    ) -> ServiceResult<TransactionResponse> {
        let object_id = ObjectId::parse_str(transaction_id)
            .map_err(|_| ServiceError::new("invalid transaction ID"))?;

        let transaction = self
            .transactions
            .find_by_id(object_id, user_id)
            .await
            .map_err(|error| {
                if error.is_transaction_not_found() {
                    ServiceError::new("transaction not found")
                } else {
                    ServiceError::new("failed to fetch transaction")
                }
            })?;

        Ok(transaction.to_response())
    }

    pub async fn update_transaction(
        &self,
        user_id: i64,
        transaction_id: &str,
        request: &UpdateTransactionRequest,
    ) -> ServiceResult<TransactionResponse> {
        let object_id = ObjectId::parse_str(transaction_id)
            .map_err(|_| ServiceError::new("invalid transaction ID"))?;

        self.transactions
            .find_by_id(object_id, user_id)
            .await
            .map_err(|_| ServiceError::new("transaction not found"))?;

        let mut updates = mongodb::bson::Document::new();
        updates.insert("updatedAt", util::to_bson_millis(Utc::now()));

        if let Some(value) = &request.transaction_type {
            updates.insert("type", value.clone());
        }
        if let Some(value) = &request.frequency {
            updates.insert("frequency", value.clone());
        }
        if let Some(value) = &request.payment_frequency {
            updates.insert("paymentFrequency", value.clone());
        }
        if let Some(value) = request.amount {
            updates.insert("amount", value);
        }
        if let Some(value) = &request.category {
            if !model::is_valid_category_name(value) {
                return Err(ServiceError::new("invalid category"));
            }
            updates.insert("category", value.clone());
        }
        if let Some(value) = &request.description {
            updates.insert("description", value.clone());
        }
        if let Some(value) = request.date {
            updates.insert("date", util::to_bson_millis(value));
        }

        self.transactions
            .update(object_id, updates)
            .await
            .map_err(|_| ServiceError::new("failed to update transaction"))?;

        self.metrics.record_transaction_updated();

        self.get_transaction(user_id, transaction_id).await
    }

    pub async fn delete_transaction(
        &self,
        user_id: i64,
        transaction_id: &str,
    ) -> ServiceResult<()> {
        let object_id = ObjectId::parse_str(transaction_id)
            .map_err(|_| ServiceError::new("invalid transaction ID"))?;

        let transaction = self
            .transactions
            .find_by_id(object_id, user_id)
            .await
            .map_err(|error| {
                if error.is_transaction_not_found() {
                    ServiceError::new("transaction not found")
                } else {
                    ServiceError::new("failed to fetch transaction")
                }
            })?;

        self.payments
            .delete_by_transaction_id(object_id, user_id)
            .await
            .map_err(|_| ServiceError::new("failed to delete associated payments"))?;

        self.transactions
            .delete(object_id, user_id)
            .await
            .map_err(|error| {
                if error.is_transaction_not_found() {
                    ServiceError::new("transaction not found")
                } else {
                    ServiceError::new("failed to delete transaction")
                }
            })?;

        self.metrics
            .record_transaction_deleted(&transaction.transaction_type, transaction.is_fixed());

        Ok(())
    }

    // --- Fixed transaction detail ----------------------------------------

    pub async fn get_fixed_transaction_with_payments(
        &self,
        user_id: i64,
        transaction_id: &str,
    ) -> ServiceResult<FixedTransactionResponse> {
        let object_id = ObjectId::parse_str(transaction_id)
            .map_err(|_| ServiceError::new("invalid transaction ID"))?;

        let transaction = self
            .transactions
            .find_by_id(object_id, user_id)
            .await
            .map_err(|error| {
                if error.is_transaction_not_found() {
                    ServiceError::new("transaction not found")
                } else {
                    ServiceError::new("failed to fetch transaction")
                }
            })?;

        if !transaction.is_fixed() {
            return Err(ServiceError::new("transaction is not a fixed transaction"));
        }

        let payments = self
            .payments
            .find_by_transaction_id(object_id, user_id)
            .await
            .map_err(|_| ServiceError::new("failed to fetch payments"))?;

        let mut total_paid = 0.0;
        let payment_summaries: Vec<PaymentSummary> = payments
            .iter()
            .map(|payment| {
                total_paid += payment.amount;
                payment.to_summary()
            })
            .collect();

        let current_period_payment = self
            .payments
            .find_current_period_payment(object_id, user_id, &transaction.payment_frequency)
            .await
            .ok()
            .flatten()
            .map(|payment| payment.to_summary());

        Ok(transaction.to_fixed_response(
            total_paid,
            Some(payment_summaries),
            current_period_payment,
        ))
    }

    // --- Payments ---------------------------------------------------------

    pub async fn create_payment(
        &self,
        user_id: i64,
        request: &CreatePaymentRequest,
    ) -> ServiceResult<PaymentResponse> {
        let transaction_id = ObjectId::parse_str(&request.transaction_id)
            .map_err(|_| ServiceError::new("invalid transaction ID"))?;

        let transaction = self
            .transactions
            .find_by_id(transaction_id, user_id)
            .await
            .map_err(|error| {
                if error.is_transaction_not_found() {
                    ServiceError::new("transaction not found")
                } else {
                    ServiceError::new("failed to verify transaction")
                }
            })?;

        if !transaction.is_fixed() {
            return Err(ServiceError::new(
                "payments can only be created for fixed transactions",
            ));
        }

        let existing_payment = self
            .payments
            .find_current_period_payment(transaction_id, user_id, &transaction.payment_frequency)
            .await
            .map_err(|_| ServiceError::new("failed to check existing payment"))?;
        if existing_payment.is_some() {
            return Err(ServiceError::new("payment already exists for this period"));
        }

        let payment_date = request.date.unwrap_or_else(Utc::now);

        let mut payment = Payment {
            id: ObjectId::new(),
            transaction_id,
            user_id,
            amount: request.amount,
            date: payment_date,
            created_at: Utc::now(),
        };

        self.payments
            .create(&mut payment)
            .await
            .map_err(|_| ServiceError::new("failed to create payment"))?;

        self.metrics
            .record_payment_created(&transaction.transaction_type, payment.amount);

        Ok(payment.to_response())
    }

    /// Payment listing. Unlike transactional date filters, the Go controller
    /// parses `start_date`/`end_date` with `time.Parse` (UTC midnight) and the
    /// service compares them directly, so the bounds are UTC midnights — the
    /// end date is inclusive only at 00:00:00 UTC.
    pub async fn get_payments(
        &self,
        user_id: i64,
        transaction_id: Option<&str>,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
        limit: i64,
    ) -> ServiceResult<Vec<PaymentResponse>> {
        let mut filter = PaymentFilter {
            user_id,
            transaction_id: None,
            start_date: None,
            end_date: None,
        };

        if let Some(transaction_id) = transaction_id {
            let object_id = ObjectId::parse_str(transaction_id)
                .map_err(|_| ServiceError::new("invalid transaction ID"))?;
            filter.transaction_id = Some(object_id);
        }

        if let Some(start) = start_date {
            filter.start_date = Some(util::utc_date_midnight(start));
        }
        if let Some(end) = end_date {
            filter.end_date = Some(util::utc_date_midnight(end));
        }

        let payments = self
            .payments
            .find_by_filter(filter, limit)
            .await
            .map_err(|_| ServiceError::new("failed to fetch payments"))?;

        Ok(payments.iter().map(Payment::to_response).collect())
    }

    pub async fn delete_payment(&self, user_id: i64, payment_id: &str) -> ServiceResult<()> {
        let object_id =
            ObjectId::parse_str(payment_id).map_err(|_| ServiceError::new("invalid payment ID"))?;

        self.payments
            .delete(object_id, user_id)
            .await
            .map_err(|error| {
                if error.is_payment_not_found() {
                    ServiceError::new("payment not found")
                } else {
                    ServiceError::new("failed to delete payment")
                }
            })?;

        self.metrics.record_payment_deleted();

        Ok(())
    }

    // --- Movements --------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub async fn get_movements(
        &self,
        user_id: i64,
        transaction_type: Option<String>,
        category: Option<String>,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
        month: Option<u32>,
        year: Option<i32>,
        limit: i64,
        offset: i64,
        loc: Tz,
    ) -> ServiceResult<(Vec<MovementResponse>, usize)> {
        let has_explicit_date_filter =
            month.is_some() || year.is_some() || start_date.is_some() || end_date.is_some();

        let (effective_start, effective_end) = if has_explicit_date_filter {
            calculate_date_range(start_date, end_date, month, year, loc)
        } else {
            (None, None)
        };

        let mut movements = self
            .collect_movements(
                user_id,
                transaction_type.as_deref(),
                category.as_deref(),
                effective_start,
                effective_end,
                !has_explicit_date_filter,
                loc,
            )
            .await?;

        movements.sort_by_key(|movement| std::cmp::Reverse(movement.date));

        let total = movements.len();
        let offset = usize::try_from(offset).unwrap_or(0).min(total);
        let mut end = total;
        if limit > 0 {
            let window = usize::try_from(limit).unwrap_or(0);
            if offset.saturating_add(window) < end {
                end = offset + window;
            }
        }

        Ok((movements[offset..end].to_vec(), total))
    }

    #[allow(clippy::too_many_arguments)]
    async fn collect_movements(
        &self,
        user_id: i64,
        transaction_type: Option<&str>,
        category: Option<&str>,
        effective_start: Option<DateTime<Utc>>,
        effective_end: Option<DateTime<Utc>>,
        unfiltered: bool,
        loc: Tz,
    ) -> ServiceResult<Vec<MovementResponse>> {
        let transactions = self
            .transactions
            .find_by_filter(
                TransactionFilter {
                    user_id,
                    transaction_type: transaction_type.map(str::to_string),
                    frequency: Some(TRANSACTION_FREQUENCY_VARIABLE.to_string()),
                    category: category.map(str::to_string),
                    start_date: effective_start,
                    end_date: effective_end,
                },
                0,
            )
            .await
            .map_err(|_| ServiceError::new("failed to fetch transactions"))?;

        let payments = self
            .payments
            .find_by_filter(
                PaymentFilter {
                    user_id,
                    transaction_id: None,
                    start_date: effective_start,
                    end_date: effective_end,
                },
                0,
            )
            .await
            .map_err(|_| ServiceError::new("failed to fetch payments"))?;

        let fixed_transactions = self
            .transactions
            .find_fixed_transactions(user_id)
            .await
            .map_err(|_| ServiceError::new("failed to fetch fixed transactions"))?;

        let fixed_by_id: HashMap<ObjectId, &Transaction> = fixed_transactions
            .iter()
            .map(|transaction| (transaction.id, transaction))
            .collect();

        let mut movements =
            Vec::with_capacity(transactions.len() + payments.len() + fixed_transactions.len());

        for transaction in &transactions {
            movements.push(variable_movement(transaction));
        }

        // Payments are sorted date-descending, so the first payment seen for a
        // transaction is its most recent.
        let mut last_payment_amount: HashMap<ObjectId, f64> = HashMap::new();
        for payment in &payments {
            let Some(fixed) = fixed_by_id.get(&payment.transaction_id).copied() else {
                continue;
            };
            if !matches_filter(fixed, transaction_type, category) {
                continue;
            }
            movements.push(payment_movement(payment, fixed));
            last_payment_amount
                .entry(payment.transaction_id)
                .or_insert(payment.amount);
        }

        if unfiltered {
            for fixed in &fixed_transactions {
                if !matches_filter(fixed, transaction_type, category) {
                    continue;
                }
                if let Some(movement) = self
                    .pending_fixed_movement(fixed, user_id, loc, &last_payment_amount)
                    .await
                {
                    movements.push(movement);
                }
            }
        }

        Ok(movements)
    }

    async fn pending_fixed_movement(
        &self,
        fixed: &Transaction,
        user_id: i64,
        loc: Tz,
        last_payment_amount: &HashMap<ObjectId, f64>,
    ) -> Option<MovementResponse> {
        let payment = self
            .payments
            .find_current_period_payment(fixed.id, user_id, &fixed.payment_frequency)
            .await;
        if payment
            .as_ref()
            .map(|payment| payment.is_some())
            .unwrap_or(true)
        {
            // `Err(_)` or `Ok(Some(_))` both mean "not pending".
            return None;
        }

        Some(MovementResponse {
            id: fixed.id.to_hex(),
            source_type: "fixed".to_string(),
            transaction_type: fixed.transaction_type.clone(),
            amount: last_payment_amount.get(&fixed.id).copied().unwrap_or(0.0),
            category: fixed.category.clone(),
            description: fixed.description.clone(),
            date: util::current_period_start(&fixed.payment_frequency, loc),
            paid: false,
            transaction_id: fixed.id.to_hex(),
        })
    }

    // --- Summary and stats -----------------------------------------------

    pub async fn get_finance_summary(
        &self,
        user_id: i64,
        start_date: NaiveDate,
        end_date: NaiveDate,
        loc: Tz,
    ) -> ServiceResult<FinanceSummaryResponse> {
        let start_in_loc = util::start_of_local_day(loc, start_date);
        let end_in_loc = util::end_of_local_day(loc, end_date);

        let variable_results = self
            .transactions
            .aggregate(user_id, start_in_loc, end_in_loc)
            .await
            .map_err(|_| ServiceError::new("failed to generate summary"))?;

        let payment_results = self
            .payments
            .aggregate_by_date_range(user_id, start_in_loc, end_in_loc)
            .await
            .map_err(|_| ServiceError::new("failed to aggregate payments"))?;

        let fixed_transactions = self
            .transactions
            .find_fixed_transactions(user_id)
            .await
            .map_err(|_| ServiceError::new("failed to fetch fixed transactions"))?;

        let fixed_by_id: HashMap<ObjectId, &Transaction> = fixed_transactions
            .iter()
            .map(|transaction| (transaction.id, transaction))
            .collect();

        let (income_by_category, outcome_by_category, total_income, total_outcome) =
            process_summary_data(&variable_results, &payment_results, &fixed_by_id);

        let income_list = build_category_list(income_by_category, total_income);
        let outcome_list = build_category_list(outcome_by_category, total_outcome);

        Ok(FinanceSummaryResponse {
            period: format!(
                "{} to {}",
                start_date.format("%Y-%m-%d"),
                end_date.format("%Y-%m-%d")
            ),
            income_by_category: income_list,
            outcome_by_category: outcome_list,
            total_income,
            total_outcome,
            balance: total_income - total_outcome,
        })
    }

    pub async fn get_monthly_stats(
        &self,
        user_id: i64,
        year: i32,
        loc: Tz,
    ) -> ServiceResult<Vec<MonthlyStatsResponse>> {
        let results = self
            .transactions
            .aggregate_monthly(user_id, year, loc)
            .await
            .map_err(|_| ServiceError::new("failed to generate monthly stats"))?;

        let mut monthly: BTreeMap<i64, (f64, f64, i64)> = BTreeMap::new();
        for result in results {
            let entry = monthly.entry(result.month).or_insert((0.0, 0.0, 0));
            if result.transaction_type == model::TRANSACTION_TYPE_INCOME {
                entry.0 = result.total;
            } else {
                entry.1 = result.total;
            }
            entry.2 += result.count;
        }

        let mut stats = Vec::with_capacity(12);
        for month in 1..=12 {
            let (income, outcome, count) =
                monthly.get(&(month as i64)).copied().unwrap_or_default();
            stats.push(MonthlyStatsResponse {
                month: util::month_name(month).to_string(),
                year,
                total_income: income,
                total_outcome: outcome,
                balance: income - outcome,
                transaction_count: count,
            });
        }
        Ok(stats)
    }
}

fn variable_movement(transaction: &Transaction) -> MovementResponse {
    MovementResponse {
        id: transaction.id.to_hex(),
        source_type: "transaction".to_string(),
        transaction_type: transaction.transaction_type.clone(),
        amount: transaction.amount,
        category: transaction.category.clone(),
        description: transaction.description.clone(),
        date: transaction.date,
        paid: true,
        transaction_id: String::new(),
    }
}

fn payment_movement(payment: &Payment, fixed: &Transaction) -> MovementResponse {
    MovementResponse {
        id: payment.id.to_hex(),
        source_type: "payment".to_string(),
        transaction_type: fixed.transaction_type.clone(),
        amount: payment.amount,
        category: fixed.category.clone(),
        description: fixed.description.clone(),
        date: payment.date,
        paid: true,
        transaction_id: fixed.id.to_hex(),
    }
}

fn matches_filter(
    transaction: &Transaction,
    transaction_type: Option<&str>,
    category: Option<&str>,
) -> bool {
    if let Some(value) = transaction_type
        && transaction.transaction_type != value
    {
        return false;
    }
    if let Some(value) = category
        && transaction.category != value
    {
        return false;
    }
    true
}

/// Port of `processSummaryData`. Unknown types count as outcome, like the Go
/// `else` branch.
fn process_summary_data(
    variable_results: &[AggregationResult],
    payment_results: &[PaymentAggregationResult],
    fixed_by_id: &HashMap<ObjectId, &Transaction>,
) -> (
    BTreeMap<String, CategorySummary>,
    BTreeMap<String, CategorySummary>,
    f64,
    f64,
) {
    let mut income_by_category = BTreeMap::new();
    let mut outcome_by_category = BTreeMap::new();
    let mut total_income = 0.0;
    let mut total_outcome = 0.0;

    for result in variable_results {
        let summary = CategorySummary {
            category_name: result.category.clone(),
            total: result.total,
            percentage: 0.0,
            count: result.count,
        };
        if result.transaction_type == model::TRANSACTION_TYPE_INCOME {
            total_income += result.total;
            income_by_category.insert(result.category.clone(), summary);
        } else {
            total_outcome += result.total;
            outcome_by_category.insert(result.category.clone(), summary);
        }
    }

    for payment in payment_results {
        let Some(transaction) = fixed_by_id.get(&payment.transaction_id).copied() else {
            continue;
        };

        let target = if transaction.transaction_type == model::TRANSACTION_TYPE_INCOME {
            total_income += payment.total;
            &mut income_by_category
        } else {
            total_outcome += payment.total;
            &mut outcome_by_category
        };
        add_or_update_category_summary(target, &transaction.category, payment.total, payment.count);
    }

    (
        income_by_category,
        outcome_by_category,
        total_income,
        total_outcome,
    )
}

fn add_or_update_category_summary(
    summary_map: &mut BTreeMap<String, CategorySummary>,
    category: &str,
    total: f64,
    count: i64,
) {
    if let Some(existing) = summary_map.get_mut(category) {
        existing.total += total;
        existing.count += count;
    } else {
        summary_map.insert(
            category.to_string(),
            CategorySummary {
                category_name: category.to_string(),
                total,
                percentage: 0.0,
                count,
            },
        );
    }
}

fn build_category_list(
    category_map: BTreeMap<String, CategorySummary>,
    total: f64,
) -> Vec<CategorySummary> {
    category_map
        .into_values()
        .map(|mut summary| {
            if total > 0.0 {
                summary.percentage = (summary.total / total) * 100.0;
            }
            summary
        })
        .collect()
}

/// Port of `calculateDateRange`. Both bounds remain optional only when an
/// explicit partial date filter was supplied; month/year and the no-filter
/// default always produce a full range.
pub fn calculate_date_range(
    start_date: Option<NaiveDate>,
    end_date: Option<NaiveDate>,
    month: Option<u32>,
    year: Option<i32>,
    loc: Tz,
) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
    match (month, year) {
        (Some(month), Some(year)) => (
            Some(util::month_start(loc, year, month)),
            Some(util::month_end(loc, year, month)),
        ),
        (Some(month), None) => {
            let current_year = Utc::now().with_timezone(&loc).year();
            (
                Some(util::month_start(loc, current_year, month)),
                Some(util::month_end(loc, current_year, month)),
            )
        }
        (None, Some(year)) => (
            Some(util::year_start(loc, year)),
            Some(util::year_end(loc, year)),
        ),
        (None, None) => {
            if start_date.is_some() || end_date.is_some() {
                (
                    start_date.map(|date| util::start_of_local_day(loc, date)),
                    end_date.map(|date| util::end_of_local_day(loc, date)),
                )
            } else {
                let now = Utc::now().with_timezone(&loc);
                (
                    Some(util::month_start(loc, now.year(), now.month())),
                    Some(util::month_end(loc, now.year(), now.month())),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Timelike};

    fn fixed_transaction(id_byte: u8, transaction_type: &str, category: &str) -> Transaction {
        Transaction {
            id: ObjectId::from_bytes([id_byte; 12]),
            user_id: 1,
            transaction_type: transaction_type.to_string(),
            frequency: TRANSACTION_FREQUENCY_FIXED.to_string(),
            payment_frequency: model::PAYMENT_FREQUENCY_MONTHLY.to_string(),
            amount: 0.0,
            category: category.to_string(),
            description: String::new(),
            date: Utc::now(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn date_range_defaults_to_current_month() {
        let (start, end) = calculate_date_range(None, None, None, None, chrono_tz::Tz::UTC);
        let now = Utc::now();
        let start = start.unwrap();
        let end = end.unwrap();
        assert_eq!(start.with_timezone(&chrono_tz::Tz::UTC).day(), 1);
        assert_eq!(
            start.with_timezone(&chrono_tz::Tz::UTC).month(),
            now.month()
        );
        assert_eq!(
            (end.with_timezone(&chrono_tz::Tz::UTC).day()),
            days_in_month(now.year(), now.month())
        );
    }

    fn days_in_month(year: i32, month: u32) -> u32 {
        match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 => {
                if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                    29
                } else {
                    28
                }
            }
            _ => 0,
        }
    }

    #[test]
    fn month_and_year_take_precedence_over_dates() {
        let (start, end) = calculate_date_range(
            Some(NaiveDate::from_ymd_opt(2020, 1, 1).unwrap()),
            Some(NaiveDate::from_ymd_opt(2020, 1, 2).unwrap()),
            Some(3),
            Some(2026),
            chrono_tz::Tz::UTC,
        );
        assert_eq!(
            start.unwrap(),
            Utc.with_ymd_and_hms(2026, 3, 1, 0, 0, 0).unwrap()
        );
        assert_eq!(end.unwrap().day(), 31);
    }

    #[test]
    fn partial_dates_leave_missing_bounds_empty() {
        let (start, end) = calculate_date_range(
            Some(NaiveDate::from_ymd_opt(2026, 1, 15).unwrap()),
            None,
            None,
            None,
            chrono_tz::Tz::UTC,
        );
        assert_eq!(
            start.unwrap(),
            Utc.with_ymd_and_hms(2026, 1, 15, 0, 0, 0).unwrap()
        );
        assert!(end.is_none());

        let (start, end) = calculate_date_range(
            None,
            Some(NaiveDate::from_ymd_opt(2026, 1, 15).unwrap()),
            None,
            None,
            chrono_tz::Tz::UTC,
        );
        assert!(start.is_none());
        assert_eq!(end.unwrap().timestamp_subsec_nanos(), 999_999_999);
    }

    #[test]
    fn year_range_is_full_calendar_year() {
        let (start, end) = calculate_date_range(None, None, None, Some(2024), chrono_tz::Tz::UTC);
        assert_eq!(
            start.unwrap(),
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap()
        );
        let end = end.unwrap();
        assert_eq!((end.month(), end.day(), end.hour()), (12, 31, 23));
    }

    #[test]
    fn summary_combines_variable_and_payment_totals() {
        let fixed = fixed_transaction(1, "outcome", "Housing & Utilities");
        let mut fixed_by_id = HashMap::new();
        fixed_by_id.insert(fixed.id, &fixed);

        let variable = vec![
            AggregationResult {
                transaction_type: "income".into(),
                category: "Side Income".into(),
                total: 1000.0,
                count: 2,
            },
            AggregationResult {
                transaction_type: "outcome".into(),
                category: "Food & Groceries".into(),
                total: 200.0,
                count: 1,
            },
        ];
        let payments = vec![PaymentAggregationResult {
            transaction_id: fixed.id,
            total: 500.0,
            count: 1,
        }];

        let (income, outcome, total_income, total_outcome) =
            process_summary_data(&variable, &payments, &fixed_by_id);
        assert_eq!(total_income, 1000.0);
        assert_eq!(total_outcome, 700.0);

        let income_list = build_category_list(income, total_income);
        assert_eq!(income_list.len(), 1);
        assert_eq!(income_list[0].percentage, 100.0);

        let outcome_list = build_category_list(outcome, total_outcome);
        assert_eq!(outcome_list.len(), 2);
        let housing = outcome_list
            .iter()
            .find(|entry| entry.category_name == "Housing & Utilities")
            .unwrap();
        assert_eq!(housing.total, 500.0);
        assert!((housing.percentage - (500.0 / 700.0 * 100.0)).abs() < 1e-9);
    }

    #[test]
    fn payment_for_unknown_fixed_transaction_is_ignored() {
        let fixed = fixed_transaction(1, "income", "Primary Income");
        let mut fixed_by_id = HashMap::new();
        fixed_by_id.insert(fixed.id, &fixed);

        let payments = vec![PaymentAggregationResult {
            transaction_id: ObjectId::from_bytes([9u8; 12]),
            total: 999.0,
            count: 3,
        }];
        let (_, _, total_income, total_outcome) =
            process_summary_data(&[], &payments, &fixed_by_id);
        assert_eq!(total_income, 0.0);
        assert_eq!(total_outcome, 0.0);
    }

    #[test]
    fn summary_aggregates_payments_into_existing_category() {
        let fixed = fixed_transaction(1, "outcome", "Food & Groceries");
        let mut fixed_by_id = HashMap::new();
        fixed_by_id.insert(fixed.id, &fixed);

        let variable = vec![AggregationResult {
            transaction_type: "outcome".into(),
            category: "Food & Groceries".into(),
            total: 100.0,
            count: 2,
        }];
        let payments = vec![PaymentAggregationResult {
            transaction_id: fixed.id,
            total: 50.0,
            count: 1,
        }];

        let (_, outcome, _, total_outcome) =
            process_summary_data(&variable, &payments, &fixed_by_id);
        let list = build_category_list(outcome, total_outcome);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].total, 150.0);
        assert_eq!(list[0].count, 3);
        assert_eq!(list[0].percentage, 100.0);
    }

    #[test]
    fn percentage_is_zero_when_total_is_zero() {
        let mut map = BTreeMap::new();
        map.insert(
            "Taxes & Fees".to_string(),
            CategorySummary {
                category_name: "Taxes & Fees".to_string(),
                total: 0.0,
                percentage: 0.0,
                count: 0,
            },
        );
        let list = build_category_list(map, 0.0);
        assert_eq!(list[0].percentage, 0.0);
    }

    #[test]
    fn movement_filter_compares_exact_values() {
        let transaction = fixed_transaction(1, "income", "Primary Income");
        assert!(matches_filter(&transaction, Some("income"), None));
        assert!(!matches_filter(&transaction, Some("outcome"), None));
        assert!(matches_filter(&transaction, None, Some("Primary Income")));
        assert!(!matches_filter(&transaction, None, Some("Side Income")));
        assert!(matches_filter(&transaction, None, None));
    }
}
