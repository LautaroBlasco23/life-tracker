//! Workbook sheet and column layout, ported from
//! `backend/internal/domain/data/service/schema.go`.
//!
//! This is the single source of truth shared by the export and the import
//! paths. Every data cell is written as a string (dates ISO 8601, ObjectIDs
//! hex, numbers decimal) so the file stays human-readable and survives
//! Excel's type coercion when a file is re-saved.

pub const SHEET_META: &str = "_meta";
pub const SHEET_ACTIVITIES: &str = "activities";
pub const SHEET_TIME_RECORDS: &str = "time_records";
pub const SHEET_CALENDAR_EVENTS: &str = "calendar_events";
pub const SHEET_NOTES: &str = "notes";
pub const SHEET_ROUTINES: &str = "routines";
pub const SHEET_ROUTINE_ACTIVITIES: &str = "routine_activities";
pub const SHEET_ACTIVITY_RECORDS: &str = "activity_records";
pub const SHEET_TRANSACTIONS: &str = "transactions";
pub const SHEET_PAYMENTS: &str = "payments";

/// Workbook layout version. Version 2 adds the `calendar_events` sheet.
/// Backups of version 1 are refused instead of being restored without their
/// events.
pub const SCHEMA_VERSION: i64 = 2;

pub const META_KEY_SCHEMA_VERSION: &str = "schema_version";
pub const META_KEY_EXPORTED_AT: &str = "exported_at";
pub const META_KEY_USER_ID: &str = "user_id";

pub const META_HEADER: &[&str] = &["key", "value"];

pub const ACTIVITIES_HEADER: &[&str] = &[
    "id",
    "user_id",
    "title",
    "description",
    "frequency",
    "day_frequency",
    "day_time",
    "privacy_status",
    "completion_amount",
    "is_active",
    "created_at",
    "updated_at",
    "deleted_at",
];

pub const TIME_RECORDS_HEADER: &[&str] = &[
    "id",
    "user_id",
    "category",
    "description",
    "duration_minutes",
    "created_at",
    "updated_at",
    "deleted_at",
];

/// Derived from the calendar model in Go (GORM field order and snake-case
/// column names). Every column of `calendar_events` is backed up.
pub const CALENDAR_EVENTS_HEADER: &[&str] = &[
    "created_at",
    "updated_at",
    "deleted_at",
    "title",
    "description",
    "category",
    "id",
    "user_id",
    "start_at",
    "end_at",
    "series_id",
    "occurrence_index",
    "recurrence_rule",
    "recurrence_until",
    "recurrence_interval",
    "recurrence_weekdays",
];

pub const NOTES_HEADER: &[&str] = &[
    "id",
    "user_id",
    "title",
    "content",
    "created_at",
    "updated_at",
    "deleted_at",
];

pub const ROUTINES_HEADER: &[&str] = &[
    "id",
    "user_id",
    "title",
    "description",
    "privacy_status",
    "created_at",
    "updated_at",
    "deleted_at",
];

pub const ROUTINE_ACTIVITIES_HEADER: &[&str] = &["routine_id", "activity_id", "position"];

pub const ACTIVITY_RECORDS_HEADER: &[&str] = &[
    "id",
    "user_id",
    "activity_id",
    "completion_date",
    "notes",
    "created_at",
];

pub const TRANSACTIONS_HEADER: &[&str] = &[
    "id",
    "user_id",
    "type",
    "frequency",
    "payment_frequency",
    "amount",
    "category",
    "description",
    "date",
    "created_at",
    "updated_at",
];

pub const PAYMENTS_HEADER: &[&str] = &[
    "id",
    "user_id",
    "transaction_id",
    "amount",
    "date",
    "created_at",
];

pub struct EntitySheet {
    pub name: &'static str,
    pub headers: &'static [&'static str],
}

/// Entity sheets in restore order (Postgres foreign keys: routines and
/// routine activities need their parents).
pub const ENTITY_SHEETS: &[EntitySheet] = &[
    EntitySheet {
        name: SHEET_ACTIVITIES,
        headers: ACTIVITIES_HEADER,
    },
    EntitySheet {
        name: SHEET_TIME_RECORDS,
        headers: TIME_RECORDS_HEADER,
    },
    EntitySheet {
        name: SHEET_CALENDAR_EVENTS,
        headers: CALENDAR_EVENTS_HEADER,
    },
    EntitySheet {
        name: SHEET_NOTES,
        headers: NOTES_HEADER,
    },
    EntitySheet {
        name: SHEET_ROUTINES,
        headers: ROUTINES_HEADER,
    },
    EntitySheet {
        name: SHEET_ROUTINE_ACTIVITIES,
        headers: ROUTINE_ACTIVITIES_HEADER,
    },
    EntitySheet {
        name: SHEET_ACTIVITY_RECORDS,
        headers: ACTIVITY_RECORDS_HEADER,
    },
    EntitySheet {
        name: SHEET_TRANSACTIONS,
        headers: TRANSACTIONS_HEADER,
    },
    EntitySheet {
        name: SHEET_PAYMENTS,
        headers: PAYMENTS_HEADER,
    },
];

/// Tables with a `bigserial` id whose sequences must be repaired after an
/// import that restores explicit ids. `routine_activities` has a composite
/// primary key and no sequence.
pub const SERIAL_TABLES: &[&str] = &["activities", "time_records", "notes", "routines"];

/// Mongo collections touched by a restore.
pub const MONGO_COLLECTIONS: &[&str] = &["activity_records", "transactions", "payments"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_match_go_layout() {
        assert_eq!(ACTIVITIES_HEADER.len(), 13);
        assert_eq!(TIME_RECORDS_HEADER.len(), 8);
        assert_eq!(CALENDAR_EVENTS_HEADER.len(), 16);
        assert_eq!(NOTES_HEADER.len(), 7);
        assert_eq!(ROUTINES_HEADER.len(), 8);
        assert_eq!(ROUTINE_ACTIVITIES_HEADER.len(), 3);
        assert_eq!(ACTIVITY_RECORDS_HEADER.len(), 6);
        assert_eq!(TRANSACTIONS_HEADER.len(), 11);
        assert_eq!(PAYMENTS_HEADER.len(), 6);
    }

    #[test]
    fn calendar_header_follows_model_field_order() {
        // GORM emits fields in struct declaration order with snake_case column
        // names: timestamps first, then the data columns.
        assert_eq!(
            CALENDAR_EVENTS_HEADER,
            &[
                "created_at",
                "updated_at",
                "deleted_at",
                "title",
                "description",
                "category",
                "id",
                "user_id",
                "start_at",
                "end_at",
                "series_id",
                "occurrence_index",
                "recurrence_rule",
                "recurrence_until",
                "recurrence_interval",
                "recurrence_weekdays",
            ]
        );
    }

    #[test]
    fn entity_sheets_are_in_restore_order() {
        let names: Vec<&str> = ENTITY_SHEETS.iter().map(|sheet| sheet.name).collect();
        assert_eq!(
            names,
            vec![
                SHEET_ACTIVITIES,
                SHEET_TIME_RECORDS,
                SHEET_CALENDAR_EVENTS,
                SHEET_NOTES,
                SHEET_ROUTINES,
                SHEET_ROUTINE_ACTIVITIES,
                SHEET_ACTIVITY_RECORDS,
                SHEET_TRANSACTIONS,
                SHEET_PAYMENTS,
            ]
        );
    }

    #[test]
    fn schema_version_is_two() {
        assert_eq!(SCHEMA_VERSION, 2);
    }
}
