//! Finance documents, categories and model-to-DTO conversion.
//!
//! BSON field names mirror the Go `model` package exactly, including
//! `paymentFrequency` being omitted when empty and `description` being omitted
//! for empty strings. Timestamps are stored with BSON millisecond precision
//! (the Go driver's behaviour) but handed to the DTOs as UTC instants.

use chrono::{DateTime, Datelike, Utc};
use mongodb::bson::oid::ObjectId;
use serde::{Deserialize, Serialize};

use super::dto::{FixedTransactionResponse, PaymentResponse, PaymentSummary, TransactionResponse};

/// Transaction types accepted by the API.
pub const TRANSACTION_TYPE_INCOME: &str = "income";
pub const TRANSACTION_TYPE_OUTCOME: &str = "outcome";

/// Transaction frequencies.
pub const TRANSACTION_FREQUENCY_FIXED: &str = "fixed";
pub const TRANSACTION_FREQUENCY_VARIABLE: &str = "variable";

/// Payment frequencies for fixed transactions.
pub const PAYMENT_FREQUENCY_MONTHLY: &str = "monthly";
pub const PAYMENT_FREQUENCY_BIMONTHLY: &str = "bimonthly";
pub const PAYMENT_FREQUENCY_YEARLY: &str = "yearly";

/// Category types.
pub const CATEGORY_TYPE_INCOME: &str = "income";
pub const CATEGORY_TYPE_OUTCOME: &str = "outcome";

/// Category frequencies.
pub const CATEGORY_FREQUENCY_FIXED: &str = "fixed";
pub const CATEGORY_FREQUENCY_VARIABLE: &str = "variable";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Category {
    pub name: &'static str,
    pub category_type: &'static str,
    pub icon: &'static str,
    pub applicable_to_freq: &'static str,
}

/// The canonical category catalogue, in the exact order the Go backend
/// returns it.
pub const CATEGORIES: [Category; 12] = [
    Category {
        name: "Primary Income",
        category_type: CATEGORY_TYPE_INCOME,
        icon: "💰",
        applicable_to_freq: CATEGORY_FREQUENCY_FIXED,
    },
    Category {
        name: "Side Income",
        category_type: CATEGORY_TYPE_INCOME,
        icon: "💼",
        applicable_to_freq: CATEGORY_FREQUENCY_VARIABLE,
    },
    Category {
        name: "Investments",
        category_type: CATEGORY_TYPE_INCOME,
        icon: "📈",
        applicable_to_freq: CATEGORY_FREQUENCY_VARIABLE,
    },
    Category {
        name: "Other Income",
        category_type: CATEGORY_TYPE_INCOME,
        icon: "🎁",
        applicable_to_freq: CATEGORY_FREQUENCY_VARIABLE,
    },
    Category {
        name: "Housing & Utilities",
        category_type: CATEGORY_TYPE_OUTCOME,
        icon: "🏠",
        applicable_to_freq: CATEGORY_FREQUENCY_FIXED,
    },
    Category {
        name: "Food & Groceries",
        category_type: CATEGORY_TYPE_OUTCOME,
        icon: "🍽️",
        applicable_to_freq: CATEGORY_FREQUENCY_VARIABLE,
    },
    Category {
        name: "Transportation",
        category_type: CATEGORY_TYPE_OUTCOME,
        icon: "🚗",
        applicable_to_freq: CATEGORY_FREQUENCY_VARIABLE,
    },
    Category {
        name: "Health & Fitness",
        category_type: CATEGORY_TYPE_OUTCOME,
        icon: "🏥",
        applicable_to_freq: CATEGORY_FREQUENCY_VARIABLE,
    },
    Category {
        name: "Education",
        category_type: CATEGORY_TYPE_OUTCOME,
        icon: "📚",
        applicable_to_freq: CATEGORY_FREQUENCY_VARIABLE,
    },
    Category {
        name: "Entertainment & Travel",
        category_type: CATEGORY_TYPE_OUTCOME,
        icon: "🎉",
        applicable_to_freq: CATEGORY_FREQUENCY_VARIABLE,
    },
    Category {
        name: "Taxes & Fees",
        category_type: CATEGORY_TYPE_OUTCOME,
        icon: "📋",
        applicable_to_freq: CATEGORY_FREQUENCY_FIXED,
    },
    Category {
        name: "Pets & Misc",
        category_type: CATEGORY_TYPE_OUTCOME,
        icon: "🐾",
        applicable_to_freq: CATEGORY_FREQUENCY_VARIABLE,
    },
];

/// `model.IsValidCategoryName`.
pub fn is_valid_category_name(name: &str) -> bool {
    CATEGORIES.iter().any(|category| category.name == name)
}

/// `model.GetCategoryByName`.
pub fn get_category_by_name(name: &str) -> Option<Category> {
    CATEGORIES
        .iter()
        .copied()
        .find(|category| category.name == name)
}

/// `model.GetAllCategories`.
pub fn all_categories() -> &'static [Category; 12] {
    &CATEGORIES
}

/// `model.GetCategoriesByType`.
pub fn categories_by_type(category_type: &str) -> Vec<Category> {
    CATEGORIES
        .iter()
        .copied()
        .filter(|category| category.category_type == category_type)
        .collect()
}

/// `model.GetCategoriesByFrequency`.
pub fn categories_by_frequency(frequency: &str) -> Vec<Category> {
    CATEGORIES
        .iter()
        .copied()
        .filter(|category| category.applicable_to_freq == frequency)
        .collect()
}

/// Category filtering used by `GetCategories`: absent filters mean "all";
/// filters compare case-sensitively, exactly like Go.
pub fn filtered_categories(
    transaction_type: Option<&str>,
    frequency: Option<&str>,
) -> Vec<Category> {
    CATEGORIES
        .iter()
        .copied()
        .filter(|category| {
            transaction_type
                .map(|value| category.category_type == value)
                .unwrap_or(true)
                && frequency
                    .map(|value| category.applicable_to_freq == value)
                    .unwrap_or(true)
        })
        .collect()
}

fn nil_object_id() -> ObjectId {
    ObjectId::from_bytes([0u8; 12])
}

fn is_nil_object_id(value: &ObjectId) -> bool {
    value.bytes() == [0u8; 12]
}

/// A finance transaction. Field names/omissions match `model.Transaction`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transaction {
    #[serde(
        rename = "_id",
        default = "nil_object_id",
        skip_serializing_if = "is_nil_object_id"
    )]
    pub id: ObjectId,
    #[serde(rename = "userId")]
    pub user_id: i64,
    #[serde(rename = "type")]
    pub transaction_type: String,
    pub frequency: String,
    #[serde(
        rename = "paymentFrequency",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub payment_frequency: String,
    pub amount: f64,
    pub category: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(with = "super::util::bson_datetime")]
    pub date: DateTime<Utc>,
    #[serde(rename = "createdAt", with = "super::util::bson_datetime")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", with = "super::util::bson_datetime")]
    pub updated_at: DateTime<Utc>,
}

impl Transaction {
    pub fn is_fixed(&self) -> bool {
        self.frequency == TRANSACTION_FREQUENCY_FIXED
    }

    pub fn to_response(&self) -> TransactionResponse {
        TransactionResponse {
            date: self.date,
            created_at: self.created_at,
            updated_at: self.updated_at,
            id: self.id.to_hex(),
            transaction_type: self.transaction_type.clone(),
            frequency: self.frequency.clone(),
            payment_frequency: self.payment_frequency.clone(),
            category_name: self.category.clone(),
            description: self.description.clone(),
            user_id: self.user_id,
            amount: self.amount,
        }
    }

    pub fn to_fixed_response(
        &self,
        total_paid: f64,
        payments: Option<Vec<PaymentSummary>>,
        current_period_payment: Option<PaymentSummary>,
    ) -> FixedTransactionResponse {
        FixedTransactionResponse {
            created_at: self.created_at,
            updated_at: self.updated_at,
            id: self.id.to_hex(),
            transaction_type: self.transaction_type.clone(),
            frequency: self.frequency.clone(),
            payment_frequency: self.payment_frequency.clone(),
            category_name: self.category.clone(),
            description: self.description.clone(),
            total_paid,
            payments: payments.unwrap_or_default(),
            current_period_payment,
        }
    }
}

/// A payment against a fixed transaction.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Payment {
    #[serde(
        rename = "_id",
        default = "nil_object_id",
        skip_serializing_if = "is_nil_object_id"
    )]
    pub id: ObjectId,
    #[serde(rename = "transactionId")]
    pub transaction_id: ObjectId,
    #[serde(rename = "userId")]
    pub user_id: i64,
    pub amount: f64,
    #[serde(with = "super::util::bson_datetime")]
    pub date: DateTime<Utc>,
    #[serde(rename = "createdAt", with = "super::util::bson_datetime")]
    pub created_at: DateTime<Utc>,
}

impl Payment {
    pub fn to_response(&self) -> PaymentResponse {
        PaymentResponse {
            id: self.id.to_hex(),
            transaction_id: self.transaction_id.to_hex(),
            amount: self.amount,
            date: self.date,
            created_at: self.created_at,
        }
    }

    pub fn to_summary(&self) -> PaymentSummary {
        PaymentSummary {
            id: self.id.to_hex(),
            amount: self.amount,
            date: self.date,
        }
    }

    /// `Payment.GetPeriodKey`: the period bucket for this payment's date.
    pub fn period_key(&self, frequency: &str) -> String {
        let date = self.date;
        let (year, month) = (date.year(), date.month());
        match frequency {
            PAYMENT_FREQUENCY_MONTHLY => format!("{year:04}-{month:02}"),
            PAYMENT_FREQUENCY_BIMONTHLY => {
                let period = (month - 1) / 2;
                format!("{year:04}-{:02}", period * 2 + 1)
            }
            PAYMENT_FREQUENCY_YEARLY => format!("{year:04}"),
            _ => format!("{year:04}-{month:02}"),
        }
    }
}

/// `model.GetCurrentPeriodKey`: the period bucket for the current local time.
pub fn current_period_key(frequency: &str) -> String {
    let now = chrono::Local::now();
    let (year, month) = (now.year(), now.month());
    match frequency {
        PAYMENT_FREQUENCY_MONTHLY => format!("{year:04}-{month:02}"),
        PAYMENT_FREQUENCY_BIMONTHLY => {
            let period = (month - 1) / 2;
            format!("{year:04}-{:02}", period * 2 + 1)
        }
        PAYMENT_FREQUENCY_YEARLY => format!("{year:04}"),
        _ => format!("{year:04}-{month:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn category_helpers_match_go() {
        assert_eq!(
            get_category_by_name("Primary Income").map(|category| category.icon),
            Some("💰")
        );
        assert!(get_category_by_name("Nope").is_none());
        assert_eq!(all_categories().len(), 12);
        assert_eq!(categories_by_type("income").len(), 4);
        assert_eq!(categories_by_frequency("fixed").len(), 3);
    }

    #[test]
    fn payment_period_keys_match_go_formatting() {
        let payment = Payment {
            id: ObjectId::from_bytes([1u8; 12]),
            transaction_id: ObjectId::from_bytes([2u8; 12]),
            user_id: 1,
            amount: 10.0,
            date: Utc.with_ymd_and_hms(2026, 3, 15, 12, 0, 0).unwrap(),
            created_at: Utc::now(),
        };
        assert_eq!(payment.period_key(PAYMENT_FREQUENCY_MONTHLY), "2026-03");
        assert_eq!(payment.period_key(PAYMENT_FREQUENCY_BIMONTHLY), "2026-03");
        assert_eq!(payment.period_key(PAYMENT_FREQUENCY_YEARLY), "2026");

        let january = Payment {
            date: Utc.with_ymd_and_hms(2026, 1, 5, 0, 0, 0).unwrap(),
            ..payment
        };
        assert_eq!(january.period_key(PAYMENT_FREQUENCY_BIMONTHLY), "2026-01");
        assert_eq!(current_period_key(PAYMENT_FREQUENCY_YEARLY).len(), 4);
    }

    #[test]
    fn category_catalogue_matches_go_order_and_content() {
        assert_eq!(CATEGORIES.len(), 12);
        assert_eq!(CATEGORIES[0].name, "Primary Income");
        assert_eq!(CATEGORIES[0].icon, "💰");
        assert_eq!(CATEGORIES[11].name, "Pets & Misc");
        assert!(is_valid_category_name("Housing & Utilities"));
        assert!(!is_valid_category_name("Housing"));
    }

    #[test]
    fn category_filters_are_exact_and_composable() {
        let all = filtered_categories(None, None);
        assert_eq!(all.len(), 12);

        let income = filtered_categories(Some("income"), None);
        assert_eq!(income.len(), 4);
        assert!(income.iter().all(|c| c.category_type == "income"));

        let fixed = filtered_categories(None, Some("fixed"));
        assert!(fixed.iter().all(|c| c.applicable_to_freq == "fixed"));

        let income_fixed = filtered_categories(Some("income"), Some("fixed"));
        assert_eq!(income_fixed.len(), 1);
        assert_eq!(income_fixed[0].name, "Primary Income");

        assert!(filtered_categories(Some("Income"), None).is_empty());
    }

    #[test]
    fn transaction_bson_omits_empty_optional_fields() {
        let transaction = Transaction {
            id: ObjectId::from_bytes([1u8; 12]),
            user_id: 7,
            transaction_type: "outcome".into(),
            frequency: "variable".into(),
            payment_frequency: String::new(),
            amount: 12.5,
            category: "Food & Groceries".into(),
            description: String::new(),
            date: Utc::now(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        let document = mongodb::bson::to_document(&transaction).unwrap();
        assert!(!document.contains_key("paymentFrequency"));
        assert!(!document.contains_key("description"));
        assert!(document.contains_key("userId"));
        assert!(document.contains_key("createdAt"));
    }

    #[test]
    fn fixed_transaction_bson_keeps_payment_frequency() {
        let transaction = Transaction {
            id: ObjectId::from_bytes([1u8; 12]),
            user_id: 7,
            transaction_type: "outcome".into(),
            frequency: "fixed".into(),
            payment_frequency: "monthly".into(),
            amount: 0.0,
            category: "Housing & Utilities".into(),
            description: "Rent".into(),
            date: Utc::now(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        let document = mongodb::bson::to_document(&transaction).unwrap();
        assert_eq!(document.get_str("paymentFrequency").unwrap(), "monthly");
        assert_eq!(document.get_str("description").unwrap(), "Rent");
    }
}
