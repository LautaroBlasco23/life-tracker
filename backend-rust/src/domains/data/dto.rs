//! Request/response DTOs for the data domain, ported from
//! `backend/internal/domain/data/dto/data_dto.go`.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// How many rows were restored per entity.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RestoreCounts {
    pub activities: i64,
    #[serde(rename = "timeRecords")]
    pub time_records: i64,
    #[serde(rename = "calendarEvents")]
    pub calendar_events: i64,
    pub notes: i64,
    pub routines: i64,
    #[serde(rename = "routineActivities")]
    pub routine_activities: i64,
    #[serde(rename = "activityRecords")]
    pub activity_records: i64,
    pub transactions: i64,
    pub payments: i64,
}

/// Successful import response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RestoreResponse {
    pub message: String,
    pub data: RestoreCounts,
}

/// Error envelope used by both endpoints (`{"error": "..."}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ErrorResponse {
    pub error: String,
}

/// `multipart/form-data` upload of the XLSX workbook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportBackupForm {
    /// Backup workbook. Maximum 32 MB.
    #[schema(value_type = String, format = Binary)]
    pub file: Vec<u8>,
}

/// Binary XLSX response. The OpenAPI schema documents a binary string, which
/// is what the endpoint streams.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[schema(value_type = String, format = Binary)]
pub struct WorkbookBinary(pub Vec<u8>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_counts_use_go_json_field_names() {
        let counts = RestoreCounts {
            activities: 1,
            time_records: 2,
            calendar_events: 3,
            notes: 4,
            routines: 5,
            routine_activities: 6,
            activity_records: 7,
            transactions: 8,
            payments: 9,
        };
        let json = serde_json::to_value(&counts).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "activities": 1,
                "timeRecords": 2,
                "calendarEvents": 3,
                "notes": 4,
                "routines": 5,
                "routineActivities": 6,
                "activityRecords": 7,
                "transactions": 8,
                "payments": 9,
            })
        );
    }

    #[test]
    fn error_envelope_matches_go() {
        let response = serde_json::to_value(ErrorResponse {
            error: "Failed to generate backup".to_string(),
        })
        .unwrap();
        assert_eq!(
            response,
            serde_json::json!({"error": "Failed to generate backup"})
        );
    }
}
