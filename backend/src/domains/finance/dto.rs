//! Wire DTOs for the finance domain.
//!
//! JSON names, `omitempty` behaviour and array-vs-null behaviour match the Go
//! DTOs. Every list endpoint returns a non-nil slice in Go (`make(..., 0)`), so
//! Rust always serializes `[]` for empty collections.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::ToSchema;

use super::util::{go_time, go_time_opt};

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq, Eq)]
pub struct CategoryResponse {
    pub name: String,
    #[serde(rename = "type")]
    pub category_type: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(rename = "applicableToFreq")]
    pub applicable_to_freq: String,
}

/// Go's `encoding/json` treats `null` as the zero value for non-pointer
/// fields; these adapters preserve that when a client sends explicit nulls.
fn nullable_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

fn nullable_f64<'de, D>(deserializer: D) -> Result<f64, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<f64>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct CreateTransactionRequest {
    #[serde(default, with = "go_time_opt")]
    pub date: Option<DateTime<Utc>>,
    #[serde(rename = "type", default, deserialize_with = "nullable_string")]
    pub transaction_type: String,
    #[serde(default, deserialize_with = "nullable_string")]
    pub frequency: String,
    #[serde(
        rename = "paymentFrequency",
        default,
        deserialize_with = "nullable_string"
    )]
    pub payment_frequency: String,
    #[serde(default, deserialize_with = "nullable_string")]
    pub description: String,
    #[serde(default, deserialize_with = "nullable_f64")]
    pub amount: f64,
    #[serde(default, deserialize_with = "nullable_string")]
    pub category: String,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct UpdateTransactionRequest {
    #[serde(rename = "type", default)]
    pub transaction_type: Option<String>,
    #[serde(default)]
    pub frequency: Option<String>,
    #[serde(rename = "paymentFrequency", default)]
    pub payment_frequency: Option<String>,
    #[serde(default)]
    pub amount: Option<f64>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default, with = "go_time_opt")]
    pub date: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq)]
pub struct TransactionResponse {
    #[serde(with = "go_time")]
    pub date: DateTime<Utc>,
    #[serde(rename = "createdAt", with = "go_time")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", with = "go_time")]
    pub updated_at: DateTime<Utc>,
    pub id: String,
    #[serde(rename = "type")]
    pub transaction_type: String,
    pub frequency: String,
    #[serde(rename = "paymentFrequency", skip_serializing_if = "String::is_empty")]
    pub payment_frequency: String,
    #[serde(rename = "categoryName")]
    pub category_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(rename = "userId")]
    pub user_id: i64,
    #[serde(serialize_with = "super::util::go_f64")]
    pub amount: f64,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq)]
pub struct FixedTransactionResponse {
    #[serde(rename = "createdAt", with = "go_time")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", with = "go_time")]
    pub updated_at: DateTime<Utc>,
    pub id: String,
    #[serde(rename = "type")]
    pub transaction_type: String,
    pub frequency: String,
    #[serde(rename = "paymentFrequency")]
    pub payment_frequency: String,
    #[serde(rename = "categoryName")]
    pub category_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(rename = "totalPaid", serialize_with = "super::util::go_f64")]
    pub total_paid: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub payments: Vec<PaymentSummary>,
    #[serde(
        rename = "currentPeriodPayment",
        skip_serializing_if = "Option::is_none"
    )]
    pub current_period_payment: Option<PaymentSummary>,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq)]
pub struct PaymentSummary {
    pub id: String,
    #[serde(serialize_with = "super::util::go_f64")]
    pub amount: f64,
    #[serde(with = "go_time")]
    pub date: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreatePaymentRequest {
    #[serde(
        rename = "transactionId",
        default,
        deserialize_with = "nullable_string"
    )]
    pub transaction_id: String,
    #[serde(default, deserialize_with = "nullable_f64")]
    pub amount: f64,
    #[serde(default, with = "go_time_opt")]
    pub date: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq)]
pub struct PaymentResponse {
    pub id: String,
    #[serde(rename = "transactionId")]
    pub transaction_id: String,
    #[serde(serialize_with = "super::util::go_f64")]
    pub amount: f64,
    #[serde(with = "go_time")]
    pub date: DateTime<Utc>,
    #[serde(rename = "createdAt", with = "go_time")]
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq)]
pub struct FinanceSummaryResponse {
    pub period: String,
    #[serde(rename = "incomeByCategory")]
    pub income_by_category: Vec<CategorySummary>,
    #[serde(rename = "outcomeByCategory")]
    pub outcome_by_category: Vec<CategorySummary>,
    #[serde(rename = "totalIncome", serialize_with = "super::util::go_f64")]
    pub total_income: f64,
    #[serde(rename = "totalOutcome", serialize_with = "super::util::go_f64")]
    pub total_outcome: f64,
    #[serde(serialize_with = "super::util::go_f64")]
    pub balance: f64,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq)]
pub struct CategorySummary {
    #[serde(rename = "categoryName")]
    pub category_name: String,
    #[serde(serialize_with = "super::util::go_f64")]
    pub total: f64,
    #[serde(serialize_with = "super::util::go_f64")]
    pub percentage: f64,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq)]
pub struct MovementResponse {
    pub id: String,
    #[serde(rename = "sourceType")]
    pub source_type: String,
    #[serde(rename = "type")]
    pub transaction_type: String,
    #[serde(serialize_with = "super::util::go_f64")]
    pub amount: f64,
    pub category: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(with = "go_time")]
    pub date: DateTime<Utc>,
    pub paid: bool,
    #[serde(rename = "transactionId", skip_serializing_if = "String::is_empty")]
    pub transaction_id: String,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq)]
pub struct MonthlyStatsResponse {
    pub month: String,
    pub year: i32,
    #[serde(rename = "totalIncome", serialize_with = "super::util::go_f64")]
    pub total_income: f64,
    #[serde(rename = "totalOutcome", serialize_with = "super::util::go_f64")]
    pub total_outcome: f64,
    #[serde(serialize_with = "super::util::go_f64")]
    pub balance: f64,
    #[serde(rename = "transactionCount")]
    pub transaction_count: i64,
}

// --- Response envelopes (Gin `gin.H` shapes) -------------------------------

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CategoriesEnvelope {
    pub message: String,
    pub data: Vec<CategoryResponse>,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TransactionEnvelope {
    pub message: String,
    pub data: TransactionResponse,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TransactionsEnvelope {
    pub message: String,
    pub data: Vec<TransactionResponse>,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct FixedTransactionEnvelope {
    pub message: String,
    pub data: FixedTransactionResponse,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct FixedTransactionsEnvelope {
    pub message: String,
    pub data: Vec<FixedTransactionResponse>,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MovementsEnvelope {
    pub message: String,
    pub data: Vec<MovementResponse>,
    pub count: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PaymentEnvelope {
    pub message: String,
    pub data: PaymentResponse,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PaymentsEnvelope {
    pub message: String,
    pub data: Vec<PaymentResponse>,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SummaryEnvelope {
    pub message: String,
    pub data: FinanceSummaryResponse,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MonthlyStatsEnvelope {
    pub message: String,
    pub data: Vec<MonthlyStatsResponse>,
    pub year: i32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DeleteEnvelope {
    pub message: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ErrorEnvelope {
    pub error: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn sample_time() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap()
    }

    #[test]
    fn transaction_response_omits_empty_optionals() {
        let response = TransactionResponse {
            date: sample_time(),
            created_at: sample_time(),
            updated_at: sample_time(),
            id: "abc".into(),
            transaction_type: "income".into(),
            frequency: "variable".into(),
            payment_frequency: String::new(),
            category_name: "Side Income".into(),
            description: String::new(),
            user_id: 1,
            amount: 10.0,
        };
        let json = serde_json::to_value(&response).unwrap();
        assert!(json.get("paymentFrequency").is_none());
        assert!(json.get("description").is_none());
        assert_eq!(json["categoryName"], "Side Income");
        assert_eq!(json["createdAt"], "2026-01-02T03:04:05Z");
    }

    #[test]
    fn monetary_values_use_go_number_formatting() {
        let response = TransactionResponse {
            date: sample_time(),
            created_at: sample_time(),
            updated_at: sample_time(),
            id: "abc".into(),
            transaction_type: "income".into(),
            frequency: "variable".into(),
            payment_frequency: String::new(),
            category_name: "Side Income".into(),
            description: String::new(),
            user_id: 1,
            amount: 500.0,
        };
        let json = serde_json::to_string(&response).unwrap();
        assert!(json.contains(r#""amount":500}"#), "{json}");
        assert!(json.contains(r#""userId":1,"#), "{json}");

        let summary = CategorySummary {
            category_name: "Food & Groceries".into(),
            total: 0.0,
            percentage: 12.5,
            count: 2,
        };
        let json = serde_json::to_string(&summary).unwrap();
        assert!(json.contains(r#""total":0,"#), "{json}");
        assert!(json.contains(r#""percentage":12.5,"#), "{json}");
    }

    #[test]
    fn fixed_response_omits_empty_payments_and_null_current_period() {
        let response = FixedTransactionResponse {
            created_at: sample_time(),
            updated_at: sample_time(),
            id: "abc".into(),
            transaction_type: "outcome".into(),
            frequency: "fixed".into(),
            payment_frequency: String::new(),
            category_name: "Housing & Utilities".into(),
            description: String::new(),
            total_paid: 0.0,
            payments: Vec::new(),
            current_period_payment: None,
        };
        let json = serde_json::to_value(&response).unwrap();
        assert!(json.get("payments").is_none());
        assert!(json.get("currentPeriodPayment").is_none());
        // paymentFrequency has no omitempty in Go's fixed response.
        assert_eq!(json["paymentFrequency"], "");
    }

    #[test]
    fn movement_response_omits_empty_description_and_transaction_id() {
        let movement = MovementResponse {
            id: "id".into(),
            source_type: "transaction".into(),
            transaction_type: "income".into(),
            amount: 5.0,
            category: "Side Income".into(),
            description: String::new(),
            date: sample_time(),
            paid: true,
            transaction_id: String::new(),
        };
        let json = serde_json::to_value(&movement).unwrap();
        assert!(json.get("description").is_none());
        assert!(json.get("transactionId").is_none());
        assert_eq!(json["paid"], true);
    }

    #[test]
    fn request_dates_accept_omitted_null_and_rfc3339() {
        let omitted: CreateTransactionRequest = serde_json::from_str(
            r#"{"type":"income","frequency":"variable","category":"Side Income","amount":1}"#,
        )
        .unwrap();
        assert!(omitted.date.is_none());

        let null: CreateTransactionRequest = serde_json::from_str(
            r#"{"date":null,"type":"income","frequency":"variable","category":"Side Income","amount":1}"#,
        )
        .unwrap();
        assert!(null.date.is_none());

        let value: CreateTransactionRequest = serde_json::from_str(
            r#"{"date":"2026-01-02T03:04:05.123Z","type":"income","frequency":"variable","category":"Side Income","amount":1}"#,
        )
        .unwrap();
        assert_eq!(value.date.unwrap().timestamp_subsec_millis(), 123);
    }

    #[test]
    fn create_request_treats_null_as_zero_value_like_go() {
        let request: CreateTransactionRequest = serde_json::from_str(
            r#"{"date":null,"type":null,"frequency":null,"paymentFrequency":null,"description":null,"amount":null,"category":null}"#,
        )
        .unwrap();
        assert!(request.date.is_none());
        assert_eq!(request.transaction_type, "");
        assert_eq!(request.frequency, "");
        assert_eq!(request.payment_frequency, "");
        assert_eq!(request.description, "");
        assert_eq!(request.amount, 0.0);
        assert_eq!(request.category, "");

        let payment: CreatePaymentRequest =
            serde_json::from_str(r#"{"transactionId":null,"amount":null,"date":null}"#).unwrap();
        assert_eq!(payment.transaction_id, "");
        assert_eq!(payment.amount, 0.0);
        assert!(payment.date.is_none());
    }

    #[test]
    fn empty_lists_serialize_as_arrays() {
        let envelope = TransactionsEnvelope {
            message: "Transactions retrieved successfully".into(),
            data: Vec::new(),
            count: 0,
        };
        let json = serde_json::to_value(&envelope).unwrap();
        assert_eq!(json["data"], serde_json::json!([]));
    }
}
