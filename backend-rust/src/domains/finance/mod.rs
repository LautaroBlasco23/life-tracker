//! Finance domain: categories, transactions, fixed transactions, movements,
//! payments, summaries and monthly stats.
//!
//! Port of `backend/internal/domain/finance`. Every route lives under
//! `/finances` and is protected by the central JWT middleware. Paths passed to
//! axum are relative to `/api`; the OpenAPI document uses absolute paths.

pub mod controller;
pub mod dto;
pub mod model;
pub mod repository;
pub mod service;
pub mod util;

use axum::Router;
use axum::routing::{delete, get, post};
use utoipa::OpenApi;

use crate::server::{AppState, DomainRoutes};

pub use dto::*;
pub use model::{CATEGORIES, Category, Payment, Transaction};
pub use repository::{
    AggregationResult, MonthlyAggregationResult, PaymentAggregationResult, PaymentFilter,
    PaymentRepository, RepositoryError, TransactionFilter, TransactionRepository,
};
pub use service::{FinanceService, ServiceError};

#[derive(OpenApi)]
#[openapi(
    paths(
        controller::get_categories,
        controller::create_transaction,
        controller::get_transactions,
        controller::get_transaction,
        controller::update_transaction,
        controller::delete_transaction,
        controller::get_fixed_transactions,
        controller::get_fixed_transaction_with_payments,
        controller::get_movements,
        controller::create_payment,
        controller::get_payments,
        controller::delete_payment,
        controller::get_finance_summary,
        controller::get_monthly_stats
    ),
    components(schemas(
        dto::CategoryResponse,
        dto::CreateTransactionRequest,
        dto::UpdateTransactionRequest,
        dto::TransactionResponse,
        dto::FixedTransactionResponse,
        dto::PaymentSummary,
        dto::CreatePaymentRequest,
        dto::PaymentResponse,
        dto::FinanceSummaryResponse,
        dto::CategorySummary,
        dto::MovementResponse,
        dto::MonthlyStatsResponse,
        dto::CategoriesEnvelope,
        dto::TransactionEnvelope,
        dto::TransactionsEnvelope,
        dto::FixedTransactionEnvelope,
        dto::FixedTransactionsEnvelope,
        dto::MovementsEnvelope,
        dto::PaymentEnvelope,
        dto::PaymentsEnvelope,
        dto::SummaryEnvelope,
        dto::MonthlyStatsEnvelope,
        dto::DeleteEnvelope,
        dto::ErrorEnvelope
    ))
)]
pub struct FinanceApi;

/// Finance routes. All of them require authentication in the Go router.
pub fn routes() -> DomainRoutes {
    let protected = Router::<AppState>::new()
        .route("/finances/categories", get(controller::get_categories))
        .route(
            "/finances/transactions",
            post(controller::create_transaction).get(controller::get_transactions),
        )
        .route(
            "/finances/transactions/{id}",
            get(controller::get_transaction)
                .put(controller::update_transaction)
                .delete(controller::delete_transaction),
        )
        .route(
            "/finances/fixed-transactions",
            get(controller::get_fixed_transactions),
        )
        .route(
            "/finances/fixed-transactions/{id}",
            get(controller::get_fixed_transaction_with_payments),
        )
        .route("/finances/movements", get(controller::get_movements))
        .route(
            "/finances/payments",
            post(controller::create_payment).get(controller::get_payments),
        )
        .route(
            "/finances/payments/{id}",
            delete(controller::delete_payment),
        )
        .route("/finances/summary", get(controller::get_finance_summary))
        .route(
            "/finances/monthly-stats",
            get(controller::get_monthly_stats),
        );

    DomainRoutes::new(Router::<AppState>::new(), protected).with_openapi(FinanceApi::openapi())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openapi_lists_all_fourteen_operations() {
        let document = FinanceApi::openapi();
        let json = serde_json::to_value(&document).unwrap();
        let paths = json["paths"].as_object().unwrap();
        assert_eq!(paths.len(), 10);
        assert!(paths.contains_key("/api/finances/categories"));
        assert!(paths.contains_key("/api/finances/transactions"));
        assert!(paths.contains_key("/api/finances/transactions/{id}"));
        assert!(paths.contains_key("/api/finances/fixed-transactions"));
        assert!(paths.contains_key("/api/finances/fixed-transactions/{id}"));
        assert!(paths.contains_key("/api/finances/movements"));
        assert!(paths.contains_key("/api/finances/payments"));
        assert!(paths.contains_key("/api/finances/payments/{id}"));
        assert!(paths.contains_key("/api/finances/summary"));
        assert!(paths.contains_key("/api/finances/monthly-stats"));

        let operations: usize = paths
            .values()
            .map(|item| item.as_object().unwrap().len())
            .sum();
        assert_eq!(operations, 14);
    }

    #[test]
    fn routes_are_registered_and_mergeable() {
        let domain = routes();
        let merged = Router::<AppState>::new()
            .merge(domain.public)
            .merge(domain.protected);
        assert!(merged.has_routes());
    }
}
