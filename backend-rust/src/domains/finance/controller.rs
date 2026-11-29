//! Axum handlers for the finance domain.
//!
//! Status codes, envelopes, validation messages and query parsing mirror
//! `backend/internal/domain/finance/controller`. All finance routes are
//! protected by the central JWT middleware; `AuthenticatedUser` is extracted
//! per handler and no local auth layer is added.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{FromRequestParts, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::{Datelike, NaiveDate, Utc};
use mongodb::bson::oid::ObjectId;
use serde::Serialize;

use crate::auth::AuthenticatedUser;
use crate::middleware::Timezone;
use crate::server::AppState;

use super::dto::{
    CategoriesEnvelope, CreatePaymentRequest, CreateTransactionRequest, DeleteEnvelope,
    ErrorEnvelope, FixedTransactionEnvelope, FixedTransactionsEnvelope, MonthlyStatsEnvelope,
    MovementsEnvelope, PaymentEnvelope, PaymentsEnvelope, SummaryEnvelope, TransactionEnvelope,
    TransactionsEnvelope, UpdateTransactionRequest,
};
use super::service::FinanceService;
use super::util;

/// Query string parsed with Go's first-value semantics: `ctx.Query(key)`
/// returns the first occurrence, unlike a `HashMap` extractor (last wins).
#[derive(Debug, Clone, Default)]
pub struct FinanceQuery {
    params: Vec<(String, String)>,
}

impl FinanceQuery {
    fn get(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    #[cfg(test)]
    fn from_pairs(pairs: &[(&str, &str)]) -> Self {
        Self {
            params: pairs
                .iter()
                .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
                .collect(),
        }
    }
}

impl<S> FromRequestParts<S> for FinanceQuery
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        let raw = parts.uri.query().unwrap_or_default();
        Ok(Self {
            params: url::form_urlencoded::parse(raw.as_bytes())
                .into_owned()
                .collect(),
        })
    }
}

fn service(state: &AppState) -> FinanceService {
    FinanceService::new(&state.mongo, state.metrics.clone())
}

fn error_response(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(ErrorEnvelope {
            error: message.into(),
        }),
    )
        .into_response()
}

fn json_response<T: Serialize>(status: StatusCode, body: T) -> Response {
    (status, Json(body)).into_response()
}

fn query_value<'a>(query: &'a FinanceQuery, key: &str) -> Option<&'a str> {
    query.get(key).filter(|value| !value.is_empty())
}

fn parse_i64_in_range(raw: Option<&str>, min: i64, max: i64) -> Option<i64> {
    let raw = raw?;
    let value = raw.parse::<i64>().ok()?;
    if value < min || value > max {
        return None;
    }
    Some(value)
}

fn parse_positive_i64(raw: Option<&str>) -> Option<i64> {
    let value = raw?.parse::<i64>().ok()?;
    (value > 0).then_some(value)
}

fn parse_non_negative_i64(raw: Option<&str>) -> Option<i64> {
    let value = raw?.parse::<i64>().ok()?;
    (value >= 0).then_some(value)
}

fn parse_date(raw: Option<&str>) -> Option<NaiveDate> {
    util::parse_date_query(raw?)
}

struct TransactionFilters {
    transaction_type: Option<String>,
    frequency: Option<String>,
    start_date: Option<NaiveDate>,
    end_date: Option<NaiveDate>,
    month: Option<u32>,
    year: Option<i32>,
    category: Option<String>,
    limit: i64,
}

fn parse_transaction_filters(query: &FinanceQuery) -> TransactionFilters {
    TransactionFilters {
        transaction_type: query_value(query, "type").map(str::to_string),
        frequency: query_value(query, "frequency").map(str::to_string),
        start_date: parse_date(query.get("start_date")),
        end_date: parse_date(query.get("end_date")),
        month: parse_i64_in_range(query.get("month"), 1, 12).map(|value| value as u32),
        year: parse_i64_in_range(query.get("year"), 2000, 2100).map(|value| value as i32),
        category: query_value(query, "category").map(str::to_string),
        limit: parse_positive_i64(query.get("limit")).unwrap_or(100),
    }
}

fn valid_create_transaction(request: &CreateTransactionRequest) -> bool {
    matches!(request.transaction_type.as_str(), "income" | "outcome")
        && matches!(request.frequency.as_str(), "fixed" | "variable")
        && (request.payment_frequency.is_empty()
            || matches!(
                request.payment_frequency.as_str(),
                "monthly" | "bimonthly" | "yearly"
            ))
        && request.description.chars().count() <= 500
        && request.amount >= 0.0
        && !request.category.is_empty()
}

fn valid_update_transaction(request: &UpdateTransactionRequest) -> bool {
    if let Some(value) = &request.transaction_type
        && !matches!(value.as_str(), "income" | "outcome")
    {
        return false;
    }
    if let Some(value) = &request.frequency
        && !matches!(value.as_str(), "fixed" | "variable")
    {
        return false;
    }
    if let Some(value) = &request.payment_frequency
        && !matches!(value.as_str(), "monthly" | "bimonthly" | "yearly")
    {
        return false;
    }
    if let Some(value) = request.amount
        && value < 0.0
    {
        return false;
    }
    if let Some(value) = &request.description
        && value.chars().count() > 500
    {
        return false;
    }
    true
}

fn valid_create_payment(request: &CreatePaymentRequest) -> bool {
    !request.transaction_id.is_empty() && request.amount > 0.0
}

fn invalid_request() -> Response {
    error_response(StatusCode::BAD_REQUEST, "Invalid request")
}

fn parse_body<T: serde::de::DeserializeOwned>(body: &Bytes) -> Option<T> {
    serde_json::from_slice(body).ok()
}

// --- Categories -----------------------------------------------------------

#[utoipa::path(
    get,
    path = "/api/finances/categories",
    tag = "finances",
    params(
        ("type" = Option<String>, Query, description = "income or outcome"),
        ("frequency" = Option<String>, Query, description = "fixed or variable")
    ),
    responses(
        (status = 200, description = "Categories retrieved", body = CategoriesEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_categories(State(state): State<AppState>, query: FinanceQuery) -> Response {
    let service = service(&state);
    let categories = service.get_categories(
        query_value(&query, "type"),
        query_value(&query, "frequency"),
    );
    json_response(
        StatusCode::OK,
        CategoriesEnvelope {
            message: "Categories retrieved successfully".to_string(),
            count: categories.len(),
            data: categories,
        },
    )
}

// --- Transactions ---------------------------------------------------------

#[utoipa::path(
    post,
    path = "/api/finances/transactions",
    tag = "finances",
    request_body = CreateTransactionRequest,
    responses(
        (status = 201, description = "Transaction created", body = TransactionEnvelope),
        (status = 400, description = "Invalid request", body = ErrorEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_transaction(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Bytes,
) -> Response {
    let Some(request) = parse_body::<CreateTransactionRequest>(&body) else {
        return invalid_request();
    };
    if !valid_create_transaction(&request) {
        return invalid_request();
    }

    match service(&state)
        .create_transaction(user.user_id, &request)
        .await
    {
        Ok(transaction) => json_response(
            StatusCode::CREATED,
            TransactionEnvelope {
                message: "Transaction created successfully".to_string(),
                data: transaction,
            },
        ),
        Err(error) => error_response(StatusCode::BAD_REQUEST, error.message()),
    }
}

#[utoipa::path(
    get,
    path = "/api/finances/transactions",
    tag = "finances",
    params(
        ("type" = Option<String>, Query, description = "income or outcome"),
        ("frequency" = Option<String>, Query, description = "fixed or variable"),
        ("start_date" = Option<String>, Query, description = "Start date (YYYY-MM-DD)"),
        ("end_date" = Option<String>, Query, description = "End date (YYYY-MM-DD)"),
        ("month" = Option<i64>, Query, description = "Month (1-12)"),
        ("year" = Option<i64>, Query, description = "Year (2000-2100)"),
        ("category" = Option<String>, Query, description = "Category name"),
        ("limit" = Option<i64>, Query, description = "Maximum results (default 100)")
    ),
    responses(
        (status = 200, description = "Transactions retrieved", body = TransactionsEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope),
        (status = 500, description = "Internal error", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_transactions(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    tz: Timezone,
    query: FinanceQuery,
) -> Response {
    let filters = parse_transaction_filters(&query);

    match service(&state)
        .get_transactions(
            user.user_id,
            filters.transaction_type,
            filters.frequency,
            filters.start_date,
            filters.end_date,
            filters.month,
            filters.year,
            filters.category,
            filters.limit,
            tz.tz(),
        )
        .await
    {
        Ok(transactions) => json_response(
            StatusCode::OK,
            TransactionsEnvelope {
                message: "Transactions retrieved successfully".to_string(),
                count: transactions.len(),
                data: transactions,
            },
        ),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error.message()),
    }
}

#[utoipa::path(
    get,
    path = "/api/finances/transactions/{id}",
    tag = "finances",
    params(("id" = String, Path, description = "Transaction id")),
    responses(
        (status = 200, description = "Transaction retrieved", body = TransactionEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope),
        (status = 404, description = "Transaction not found", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_transaction(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Response {
    match service(&state).get_transaction(user.user_id, &id).await {
        Ok(transaction) => json_response(
            StatusCode::OK,
            TransactionEnvelope {
                message: "Transaction retrieved successfully".to_string(),
                data: transaction,
            },
        ),
        Err(error) => error_response(StatusCode::NOT_FOUND, error.message()),
    }
}

#[utoipa::path(
    put,
    path = "/api/finances/transactions/{id}",
    tag = "finances",
    params(("id" = String, Path, description = "Transaction id")),
    request_body = UpdateTransactionRequest,
    responses(
        (status = 200, description = "Transaction updated", body = TransactionEnvelope),
        (status = 400, description = "Invalid request", body = ErrorEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_transaction(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let Some(request) = parse_body::<UpdateTransactionRequest>(&body) else {
        return invalid_request();
    };
    if !valid_update_transaction(&request) {
        return invalid_request();
    }

    match service(&state)
        .update_transaction(user.user_id, &id, &request)
        .await
    {
        Ok(transaction) => json_response(
            StatusCode::OK,
            TransactionEnvelope {
                message: "Transaction updated successfully".to_string(),
                data: transaction,
            },
        ),
        Err(error) => error_response(StatusCode::BAD_REQUEST, error.message()),
    }
}

#[utoipa::path(
    delete,
    path = "/api/finances/transactions/{id}",
    tag = "finances",
    params(("id" = String, Path, description = "Transaction id")),
    responses(
        (status = 200, description = "Transaction deleted", body = DeleteEnvelope),
        (status = 400, description = "Delete failed", body = ErrorEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn delete_transaction(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Response {
    match service(&state).delete_transaction(user.user_id, &id).await {
        Ok(()) => json_response(
            StatusCode::OK,
            DeleteEnvelope {
                message: "Transaction deleted successfully".to_string(),
            },
        ),
        Err(error) => error_response(StatusCode::BAD_REQUEST, error.message()),
    }
}

// --- Fixed transactions ---------------------------------------------------

#[utoipa::path(
    get,
    path = "/api/finances/fixed-transactions",
    tag = "finances",
    params(
        ("month" = Option<i64>, Query, description = "Month (1-12)"),
        ("year" = Option<i64>, Query, description = "Year (2000-2100)")
    ),
    responses(
        (status = 200, description = "Fixed transactions retrieved", body = FixedTransactionsEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope),
        (status = 500, description = "Internal error", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_fixed_transactions(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    tz: Timezone,
    query: FinanceQuery,
) -> Response {
    let month = parse_i64_in_range(query.get("month"), 1, 12).map(|value| value as u32);
    let year = parse_i64_in_range(query.get("year"), 2000, 2100).map(|value| value as i32);

    match service(&state)
        .get_fixed_transactions(user.user_id, month, year, tz.tz())
        .await
    {
        Ok(transactions) => json_response(
            StatusCode::OK,
            FixedTransactionsEnvelope {
                message: "Fixed transactions retrieved successfully".to_string(),
                count: transactions.len(),
                data: transactions,
            },
        ),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error.message()),
    }
}

#[utoipa::path(
    get,
    path = "/api/finances/fixed-transactions/{id}",
    tag = "finances",
    params(("id" = String, Path, description = "Fixed transaction id")),
    responses(
        (status = 200, description = "Fixed transaction retrieved", body = FixedTransactionEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope),
        (status = 404, description = "Fixed transaction not found", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_fixed_transaction_with_payments(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Response {
    match service(&state)
        .get_fixed_transaction_with_payments(user.user_id, &id)
        .await
    {
        Ok(transaction) => json_response(
            StatusCode::OK,
            FixedTransactionEnvelope {
                message: "Fixed transaction retrieved successfully".to_string(),
                data: transaction,
            },
        ),
        Err(error) => error_response(StatusCode::NOT_FOUND, error.message()),
    }
}

// --- Movements ------------------------------------------------------------

#[utoipa::path(
    get,
    path = "/api/finances/movements",
    tag = "finances",
    params(
        ("type" = Option<String>, Query, description = "income or outcome"),
        ("category" = Option<String>, Query, description = "Category name"),
        ("start_date" = Option<String>, Query, description = "Start date (YYYY-MM-DD)"),
        ("end_date" = Option<String>, Query, description = "End date (YYYY-MM-DD)"),
        ("month" = Option<i64>, Query, description = "Month (1-12)"),
        ("year" = Option<i64>, Query, description = "Year (2000-2100)"),
        ("limit" = Option<i64>, Query, description = "Maximum results (default 100, max 200)"),
        ("offset" = Option<i64>, Query, description = "Offset (default 0)")
    ),
    responses(
        (status = 200, description = "Movements retrieved", body = MovementsEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope),
        (status = 500, description = "Internal error", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_movements(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    tz: Timezone,
    query: FinanceQuery,
) -> Response {
    let mut filters = parse_transaction_filters(&query);
    if filters.limit > 200 {
        filters.limit = 200;
    }
    let offset = parse_non_negative_i64(query.get("offset")).unwrap_or(0);

    match service(&state)
        .get_movements(
            user.user_id,
            filters.transaction_type,
            filters.category,
            filters.start_date,
            filters.end_date,
            filters.month,
            filters.year,
            filters.limit,
            offset,
            tz.tz(),
        )
        .await
    {
        Ok((movements, total)) => json_response(
            StatusCode::OK,
            MovementsEnvelope {
                message: "Movements retrieved successfully".to_string(),
                count: movements.len(),
                data: movements,
                total,
            },
        ),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error.message()),
    }
}

// --- Payments -------------------------------------------------------------

#[utoipa::path(
    post,
    path = "/api/finances/payments",
    tag = "finances",
    request_body = CreatePaymentRequest,
    responses(
        (status = 201, description = "Payment created", body = PaymentEnvelope),
        (status = 400, description = "Invalid request", body = ErrorEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_payment(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    body: Bytes,
) -> Response {
    let Some(request) = parse_body::<CreatePaymentRequest>(&body) else {
        return invalid_request();
    };
    if !valid_create_payment(&request) {
        return invalid_request();
    }

    match service(&state).create_payment(user.user_id, &request).await {
        Ok(payment) => json_response(
            StatusCode::CREATED,
            PaymentEnvelope {
                message: "Payment created successfully".to_string(),
                data: payment,
            },
        ),
        Err(error) => error_response(StatusCode::BAD_REQUEST, error.message()),
    }
}

#[utoipa::path(
    get,
    path = "/api/finances/payments",
    tag = "finances",
    params(
        ("transaction_id" = Option<String>, Query, description = "Filter by transaction id"),
        ("start_date" = Option<String>, Query, description = "Start date (YYYY-MM-DD)"),
        ("end_date" = Option<String>, Query, description = "End date (YYYY-MM-DD)"),
        ("limit" = Option<i64>, Query, description = "Maximum results (default 100)")
    ),
    responses(
        (status = 200, description = "Payments retrieved", body = PaymentsEnvelope),
        (status = 400, description = "Invalid transaction_id", body = ErrorEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope),
        (status = 500, description = "Internal error", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_payments(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    query: FinanceQuery,
) -> Response {
    let transaction_id = match query
        .get("transaction_id")
        .filter(|value| !value.is_empty())
    {
        Some(value) => {
            if ObjectId::parse_str(value).is_err() {
                return error_response(StatusCode::BAD_REQUEST, "Invalid transaction_id format");
            }
            Some(value)
        }
        None => None,
    };

    let start_date = parse_date(query.get("start_date"));
    let end_date = parse_date(query.get("end_date"));
    let limit = parse_positive_i64(query.get("limit")).unwrap_or(100);

    match service(&state)
        .get_payments(user.user_id, transaction_id, start_date, end_date, limit)
        .await
    {
        Ok(payments) => json_response(
            StatusCode::OK,
            PaymentsEnvelope {
                message: "Payments retrieved successfully".to_string(),
                count: payments.len(),
                data: payments,
            },
        ),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error.message()),
    }
}

#[utoipa::path(
    delete,
    path = "/api/finances/payments/{id}",
    tag = "finances",
    params(("id" = String, Path, description = "Payment id")),
    responses(
        (status = 200, description = "Payment deleted", body = DeleteEnvelope),
        (status = 400, description = "Delete failed", body = ErrorEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn delete_payment(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Response {
    match service(&state).delete_payment(user.user_id, &id).await {
        Ok(()) => json_response(
            StatusCode::OK,
            DeleteEnvelope {
                message: "Payment deleted successfully".to_string(),
            },
        ),
        Err(error) => error_response(StatusCode::BAD_REQUEST, error.message()),
    }
}

// --- Summary and stats ----------------------------------------------------

#[utoipa::path(
    get,
    path = "/api/finances/summary",
    tag = "finances",
    params(
        ("start_date" = String, Query, description = "Start date (YYYY-MM-DD)"),
        ("end_date" = String, Query, description = "End date (YYYY-MM-DD)")
    ),
    responses(
        (status = 200, description = "Finance summary retrieved", body = SummaryEnvelope),
        (status = 400, description = "Invalid date range", body = ErrorEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope),
        (status = 500, description = "Internal error", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_finance_summary(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    tz: Timezone,
    query: FinanceQuery,
) -> Response {
    let start_raw = query.get("start_date").unwrap_or_default();
    let end_raw = query.get("end_date").unwrap_or_default();

    if start_raw.is_empty() || end_raw.is_empty() {
        return error_response(
            StatusCode::BAD_REQUEST,
            "start_date and end_date are required (format: 2006-01-02)",
        );
    }

    let Some(start_date) = util::parse_date_query(start_raw) else {
        return error_response(StatusCode::BAD_REQUEST, "Invalid start_date format");
    };
    let Some(end_date) = util::parse_date_query(end_raw) else {
        return error_response(StatusCode::BAD_REQUEST, "Invalid end_date format");
    };

    match service(&state)
        .get_finance_summary(user.user_id, start_date, end_date, tz.tz())
        .await
    {
        Ok(summary) => json_response(
            StatusCode::OK,
            SummaryEnvelope {
                message: "Finance summary retrieved successfully".to_string(),
                data: summary,
            },
        ),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error.message()),
    }
}

#[utoipa::path(
    get,
    path = "/api/finances/monthly-stats",
    tag = "finances",
    params(("year" = Option<i64>, Query, description = "Year (2000-2100, default current)")),
    responses(
        (status = 200, description = "Monthly stats retrieved", body = MonthlyStatsEnvelope),
        (status = 400, description = "Invalid year", body = ErrorEnvelope),
        (status = 401, description = "Unauthorized", body = ErrorEnvelope),
        (status = 500, description = "Internal error", body = ErrorEnvelope)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_monthly_stats(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    tz: Timezone,
    query: FinanceQuery,
) -> Response {
    let loc = tz.tz();
    let year = match query.get("year").filter(|value| !value.is_empty()) {
        Some(raw) => match raw.parse::<i32>() {
            Ok(year) if (2000..=2100).contains(&year) => year,
            _ => return error_response(StatusCode::BAD_REQUEST, "Invalid year"),
        },
        None => Utc::now().with_timezone(&loc).year(),
    };

    match service(&state)
        .get_monthly_stats(user.user_id, year, loc)
        .await
    {
        Ok(stats) => json_response(
            StatusCode::OK,
            MonthlyStatsEnvelope {
                message: "Monthly stats retrieved successfully".to_string(),
                data: stats,
                year,
            },
        ),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error.message()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_uses_first_value_like_gin() {
        let query =
            FinanceQuery::from_pairs(&[("type", "income"), ("type", "outcome"), ("category", "")]);
        assert_eq!(query.get("type"), Some("income"));
        assert_eq!(query_value(&query, "type"), Some("income"));
        assert_eq!(query_value(&query, "category"), None);
        assert_eq!(query.get("missing"), None);
    }

    #[test]
    fn range_parsing_ignores_invalid_values() {
        assert_eq!(parse_i64_in_range(Some("12"), 1, 12), Some(12));
        assert_eq!(parse_i64_in_range(Some("13"), 1, 12), None);
        assert_eq!(parse_i64_in_range(Some("abc"), 1, 12), None);
        assert_eq!(parse_i64_in_range(Some("2000"), 2000, 2100), Some(2000));
        assert_eq!(parse_i64_in_range(Some("1999"), 2000, 2100), None);
    }

    #[test]
    fn positive_and_non_negative_parsing_matches_go_helpers() {
        assert_eq!(parse_positive_i64(Some("1")), Some(1));
        assert_eq!(parse_positive_i64(Some("0")), None);
        assert_eq!(parse_positive_i64(Some("-1")), None);
        assert_eq!(parse_non_negative_i64(Some("0")), Some(0));
        assert_eq!(parse_non_negative_i64(Some("-1")), None);
        assert_eq!(parse_non_negative_i64(Some("x")), None);
    }

    #[test]
    fn transaction_filter_defaults_and_caps_match_go() {
        let filters = parse_transaction_filters(&FinanceQuery::default());
        assert_eq!(filters.limit, 100);
        assert!(filters.month.is_none());
        assert!(filters.year.is_none());

        let query = FinanceQuery::from_pairs(&[
            ("limit", "abc"),
            ("month", "13"),
            ("year", "1999"),
            ("type", "income"),
            ("category", "Food & Groceries"),
        ]);
        let filters = parse_transaction_filters(&query);
        assert_eq!(filters.limit, 100);
        assert_eq!(filters.month, None);
        assert_eq!(filters.year, None);
        assert_eq!(filters.transaction_type.as_deref(), Some("income"));
        assert_eq!(filters.category.as_deref(), Some("Food & Groceries"));
    }

    #[test]
    fn create_transaction_validation_matches_gin_binding() {
        let mut request = CreateTransactionRequest {
            date: None,
            transaction_type: "income".into(),
            frequency: "variable".into(),
            payment_frequency: String::new(),
            description: String::new(),
            amount: 0.0,
            category: "Side Income".into(),
        };
        assert!(valid_create_transaction(&request));

        request.transaction_type = "invalid".into();
        assert!(!valid_create_transaction(&request));
        request.transaction_type = "income".into();

        request.frequency = "invalid".into();
        assert!(!valid_create_transaction(&request));
        request.frequency = "variable".into();

        request.payment_frequency = "weekly".into();
        assert!(!valid_create_transaction(&request));
        request.payment_frequency = String::new();

        request.description = "x".repeat(501);
        assert!(!valid_create_transaction(&request));
        request.description = "x".repeat(500);
        assert!(valid_create_transaction(&request));
        request.description = String::new();

        request.amount = -1.0;
        assert!(!valid_create_transaction(&request));
        request.amount = 0.0;

        request.category = String::new();
        assert!(!valid_create_transaction(&request));
    }

    #[test]
    fn update_validation_treats_present_empty_optionals_as_invalid() {
        let mut request = UpdateTransactionRequest::default();
        assert!(valid_update_transaction(&request));

        request.transaction_type = Some(String::new());
        assert!(!valid_update_transaction(&request));
        request.transaction_type = Some("income".into());
        assert!(valid_update_transaction(&request));
        request.transaction_type = Some("bad".into());
        assert!(!valid_update_transaction(&request));

        request.transaction_type = None;
        request.frequency = Some("bad".into());
        assert!(!valid_update_transaction(&request));
        request.frequency = None;

        request.payment_frequency = Some("daily".into());
        assert!(!valid_update_transaction(&request));
        request.payment_frequency = None;

        request.amount = Some(-0.5);
        assert!(!valid_update_transaction(&request));
        request.amount = Some(0.0);
        assert!(valid_update_transaction(&request));
        request.amount = None;

        request.description = Some("x".repeat(501));
        assert!(!valid_update_transaction(&request));
        request.description = None;
        assert!(valid_update_transaction(&request));
    }

    #[test]
    fn payment_validation_requires_id_and_positive_amount() {
        let mut request = CreatePaymentRequest {
            transaction_id: "abc".into(),
            amount: 1.0,
            date: None,
        };
        assert!(valid_create_payment(&request));
        request.amount = 0.0;
        assert!(!valid_create_payment(&request));
        request.amount = -1.0;
        assert!(!valid_create_payment(&request));
        request.amount = 1.0;
        request.transaction_id = String::new();
        assert!(!valid_create_payment(&request));
    }
}
