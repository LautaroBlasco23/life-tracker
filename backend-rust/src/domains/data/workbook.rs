//! XLSX workbook generation, ported from
//! `backend/internal/domain/data/service/backup_service.go`.

use chrono::Utc;
use rust_xlsxwriter::{Workbook, Worksheet, XlsxError};

use super::calendar::encode_calendar_event;
use super::model::BackupData;
use super::schema::{
    ENTITY_SHEETS, META_HEADER, META_KEY_EXPORTED_AT, META_KEY_SCHEMA_VERSION, META_KEY_USER_ID,
    SCHEMA_VERSION, SHEET_ACTIVITIES, SHEET_ACTIVITY_RECORDS, SHEET_CALENDAR_EVENTS, SHEET_META,
    SHEET_NOTES, SHEET_PAYMENTS, SHEET_ROUTINE_ACTIVITIES, SHEET_ROUTINES, SHEET_TIME_RECORDS,
    SHEET_TRANSACTIONS,
};
use super::values::{encode_uint, format_time};

/// Build the XLSX backup workbook for one user.
///
/// Soft-deleted rows are included (they are fetched with `Unscoped`-style
/// queries), so nothing is lost.
pub fn build_workbook(user_id: i64, data: &BackupData) -> Result<Vec<u8>, String> {
    let mut workbook = Workbook::new();

    {
        let worksheet = workbook.add_worksheet();
        worksheet.set_name(SHEET_META).map_err(workbook_error)?;
        write_sheet(worksheet, META_HEADER, &meta_rows(user_id, data)).map_err(workbook_error)?;
    }

    for sheet in ENTITY_SHEETS {
        let worksheet = workbook.add_worksheet();
        worksheet.set_name(sheet.name).map_err(workbook_error)?;
        write_sheet(worksheet, sheet.headers, &entity_rows(sheet.name, data))
            .map_err(workbook_error)?;
    }

    workbook.save_to_buffer().map_err(workbook_error)
}

fn workbook_error(error: XlsxError) -> String {
    format!("failed to generate backup: {error}")
}

fn meta_rows(user_id: i64, data: &BackupData) -> Vec<Vec<String>> {
    let mut rows = vec![
        vec![
            META_KEY_SCHEMA_VERSION.to_string(),
            SCHEMA_VERSION.to_string(),
        ],
        vec![META_KEY_EXPORTED_AT.to_string(), format_time(&Utc::now())],
        vec![META_KEY_USER_ID.to_string(), encode_uint(user_id)],
    ];
    for sheet in ENTITY_SHEETS {
        rows.push(vec![
            format!("count_{}", sheet.name),
            count_of(sheet.name, data).to_string(),
        ]);
    }
    rows
}

fn write_sheet(
    worksheet: &mut Worksheet,
    headers: &[&str],
    rows: &[Vec<String>],
) -> Result<(), XlsxError> {
    for (column, header) in headers.iter().enumerate() {
        worksheet.write_string(0, column as u16, *header)?;
    }
    for (index, row) in rows.iter().enumerate() {
        let row_number = index as u32 + 1;
        for (column, value) in row.iter().enumerate() {
            worksheet.write_string(row_number, column as u16, value)?;
        }
    }
    Ok(())
}

fn entity_rows(sheet: &str, data: &BackupData) -> Vec<Vec<String>> {
    match sheet {
        SHEET_ACTIVITIES => data.activities.iter().map(|row| row.row()).collect(),
        SHEET_TIME_RECORDS => data.time_records.iter().map(|row| row.row()).collect(),
        SHEET_CALENDAR_EVENTS => data
            .calendar_events
            .iter()
            .map(encode_calendar_event)
            .collect(),
        SHEET_NOTES => data.notes.iter().map(|row| row.row()).collect(),
        SHEET_ROUTINES => data.routines.iter().map(|row| row.row()).collect(),
        SHEET_ROUTINE_ACTIVITIES => data
            .routine_activities
            .iter()
            .map(|row| row.row())
            .collect(),
        SHEET_ACTIVITY_RECORDS => data.activity_records.iter().map(|row| row.row()).collect(),
        SHEET_TRANSACTIONS => data.transactions.iter().map(|row| row.row()).collect(),
        SHEET_PAYMENTS => data.payments.iter().map(|row| row.row()).collect(),
        _ => Vec::new(),
    }
}

fn count_of(sheet: &str, data: &BackupData) -> usize {
    match sheet {
        SHEET_ACTIVITIES => data.activities.len(),
        SHEET_TIME_RECORDS => data.time_records.len(),
        SHEET_CALENDAR_EVENTS => data.calendar_events.len(),
        SHEET_NOTES => data.notes.len(),
        SHEET_ROUTINES => data.routines.len(),
        SHEET_ROUTINE_ACTIVITIES => data.routine_activities.len(),
        SHEET_ACTIVITY_RECORDS => data.activity_records.len(),
        SHEET_TRANSACTIONS => data.transactions.len(),
        SHEET_PAYMENTS => data.payments.len(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domains::data::import_service::{read_rows, read_workbook};
    use crate::domains::data::model::{
        Activity, ActivityRecord, CalendarEvent, Note, Payment, Routine, RoutineActivity,
        TimeRecord, Transaction,
    };
    use crate::domains::data::schema::{
        ACTIVITIES_HEADER, ACTIVITY_RECORDS_HEADER, CALENDAR_EVENTS_HEADER, NOTES_HEADER,
        PAYMENTS_HEADER, ROUTINE_ACTIVITIES_HEADER, ROUTINES_HEADER, SHEET_META,
        TIME_RECORDS_HEADER, TRANSACTIONS_HEADER,
    };
    use crate::domains::data::values::decode_time;
    use mongodb::bson::oid::ObjectId;
    use std::io::Cursor;

    fn sample_data() -> BackupData {
        let transaction_id = ObjectId::parse_str("507f1f77bcf86cd799439012").unwrap();
        BackupData {
            activities: vec![Activity {
                id: 12,
                user_id: 1,
                title: "Gym".to_string(),
                description: "weights".to_string(),
                frequency: "daily".to_string(),
                day_frequency: String::new(),
                day_time: "morning".to_string(),
                privacy_status: "private".to_string(),
                completion_amount: 2,
                is_active: true,
                created_at: Some(decode_time("2026-09-01T10:00:00Z").unwrap()),
                updated_at: Some(decode_time("2026-09-01T10:00:00Z").unwrap()),
                deleted_at: None,
            }],
            time_records: vec![TimeRecord {
                id: 5,
                user_id: 1,
                category: "study".to_string(),
                description: "go".to_string(),
                duration_minutes: 90,
                created_at: Some(decode_time("2026-09-01T10:00:00Z").unwrap()),
                updated_at: Some(decode_time("2026-09-01T10:00:00Z").unwrap()),
                deleted_at: None,
            }],
            calendar_events: vec![CalendarEvent {
                id: 21,
                user_id: 1,
                title: "English class".to_string(),
                description: "B2 conversation".to_string(),
                category: "Study".to_string(),
                start_at: decode_time("2026-10-19T10:00:00Z").unwrap(),
                end_at: decode_time("2026-10-19T12:00:00Z").unwrap(),
                created_at: Some(decode_time("2026-10-01T08:00:00Z").unwrap()),
                updated_at: Some(decode_time("2026-10-01T08:00:00Z").unwrap()),
                deleted_at: None,
                series_id: None,
                occurrence_index: None,
                recurrence_rule: None,
                recurrence_until: None,
                recurrence_interval: None,
                recurrence_weekdays: None,
            }],
            notes: vec![Note {
                id: 9,
                user_id: 1,
                title: "Ideas".to_string(),
                content: "## heading".to_string(),
                created_at: Some(decode_time("2026-09-01T10:00:00Z").unwrap()),
                updated_at: Some(decode_time("2026-09-01T10:00:00Z").unwrap()),
                deleted_at: None,
            }],
            routines: vec![Routine {
                id: 11,
                user_id: 1,
                title: "Morning".to_string(),
                description: "sunrise".to_string(),
                privacy_status: "private".to_string(),
                created_at: Some(decode_time("2026-09-01T10:00:00Z").unwrap()),
                updated_at: Some(decode_time("2026-09-01T10:00:00Z").unwrap()),
                deleted_at: None,
            }],
            routine_activities: vec![RoutineActivity {
                routine_id: 11,
                activity_id: 12,
                position: 0,
            }],
            activity_records: vec![ActivityRecord {
                id: ObjectId::parse_str("507f1f77bcf86cd799439011").unwrap(),
                user_id: 1,
                activity_id: 12,
                completion_date: decode_time("2026-09-01T10:00:00Z").unwrap(),
                notes: "leg day".to_string(),
                created_at: decode_time("2026-09-01T10:00:00Z").unwrap(),
            }],
            transactions: vec![Transaction {
                id: transaction_id,
                user_id: 1,
                transaction_type: "outcome".to_string(),
                frequency: "fixed".to_string(),
                payment_frequency: "monthly".to_string(),
                amount: 19.99,
                category: "subs".to_string(),
                description: "netflix".to_string(),
                date: decode_time("2026-01-15T00:00:00Z").unwrap(),
                created_at: decode_time("2026-01-15T00:00:00Z").unwrap(),
                updated_at: decode_time("2026-01-15T00:00:00Z").unwrap(),
            }],
            payments: vec![Payment {
                id: ObjectId::parse_str("507f1f77bcf86cd799439013").unwrap(),
                transaction_id,
                user_id: 1,
                amount: 19.99,
                date: decode_time("2026-01-20T00:00:00Z").unwrap(),
                created_at: decode_time("2026-01-20T00:00:00Z").unwrap(),
            }],
        }
    }

    #[test]
    fn workbook_has_meta_plus_every_entity_sheet_in_order() {
        let bytes = build_workbook(1, &sample_data()).unwrap();
        let workbook = read_workbook(&bytes).unwrap();
        let names = {
            use calamine::Reader;
            workbook.sheet_names()
        };
        assert_eq!(
            names,
            vec![
                SHEET_META,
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
    fn workbook_writes_headers_and_meta_counts() {
        let bytes = build_workbook(7, &sample_data()).unwrap();
        let mut workbook = read_workbook(&bytes).unwrap();

        let meta = read_rows(&mut workbook, SHEET_META).unwrap();
        assert_eq!(meta[0], vec!["key", "value"]);
        assert_eq!(meta[1], vec!["schema_version", "2"]);
        assert_eq!(meta[2][0], "exported_at");
        assert!(!meta[2][1].is_empty());
        assert_eq!(meta[3], vec!["user_id", "7"]);
        assert_eq!(meta[4], vec!["count_activities", "1"]);
        assert_eq!(meta[5], vec!["count_time_records", "1"]);
        assert_eq!(meta[6], vec!["count_calendar_events", "1"]);
        assert_eq!(meta[7], vec!["count_notes", "1"]);
        assert_eq!(meta[8], vec!["count_routines", "1"]);
        assert_eq!(meta[9], vec!["count_routine_activities", "1"]);
        assert_eq!(meta[10], vec!["count_activity_records", "1"]);
        assert_eq!(meta[11], vec!["count_transactions", "1"]);
        assert_eq!(meta[12], vec!["count_payments", "1"]);

        for (sheet, header) in [
            (SHEET_ACTIVITIES, ACTIVITIES_HEADER),
            (SHEET_TIME_RECORDS, TIME_RECORDS_HEADER),
            (SHEET_CALENDAR_EVENTS, CALENDAR_EVENTS_HEADER),
            (SHEET_NOTES, NOTES_HEADER),
            (SHEET_ROUTINES, ROUTINES_HEADER),
            (SHEET_ROUTINE_ACTIVITIES, ROUTINE_ACTIVITIES_HEADER),
            (SHEET_ACTIVITY_RECORDS, ACTIVITY_RECORDS_HEADER),
            (SHEET_TRANSACTIONS, TRANSACTIONS_HEADER),
            (SHEET_PAYMENTS, PAYMENTS_HEADER),
        ] {
            let rows = read_rows(&mut workbook, sheet).unwrap();
            assert_eq!(rows[0], header.to_vec(), "sheet {sheet}");
        }
    }

    #[test]
    fn empty_account_writes_empty_sheets_with_counts_zero() {
        let bytes = build_workbook(42, &BackupData::default()).unwrap();
        let mut workbook = read_workbook(&bytes).unwrap();
        let meta = read_rows(&mut workbook, SHEET_META).unwrap();
        assert_eq!(meta[3], vec!["user_id", "42"]);
        assert_eq!(meta[4], vec!["count_activities", "0"]);
        for sheet in [
            SHEET_ACTIVITIES,
            SHEET_TIME_RECORDS,
            SHEET_CALENDAR_EVENTS,
            SHEET_NOTES,
            SHEET_ROUTINES,
            SHEET_ROUTINE_ACTIVITIES,
            SHEET_ACTIVITY_RECORDS,
            SHEET_TRANSACTIONS,
            SHEET_PAYMENTS,
        ] {
            let rows = read_rows(&mut workbook, sheet).unwrap();
            assert_eq!(rows.len(), 1, "sheet {sheet} has only its header");
        }
    }

    #[test]
    fn export_workbook_parses_back_into_equivalent_data() {
        use crate::domains::data::import_service::{apply_user_id, parse_workbook};

        let data = sample_data();
        let bytes = build_workbook(1, &data).unwrap();
        let mut parsed = parse_workbook(&bytes).unwrap();
        apply_user_id(1, &mut parsed);

        assert_eq!(parsed.activities, data.activities);
        assert_eq!(parsed.time_records, data.time_records);
        assert_eq!(parsed.notes, data.notes);
        assert_eq!(parsed.routines, data.routines);
        assert_eq!(parsed.routine_activities, data.routine_activities);
        assert_eq!(parsed.activity_records, data.activity_records);
        assert_eq!(parsed.transactions, data.transactions);
        assert_eq!(parsed.payments, data.payments);

        // Calendar events are imported with a fresh id (and thus also a
        // fresh owner), but every data column round-trips.
        let mut expected = data.calendar_events[0].clone();
        expected.id = 0;
        assert_eq!(parsed.calendar_events, vec![expected]);
    }

    #[test]
    fn bytes_are_a_zip_archive() {
        use calamine::Reader;

        let bytes = build_workbook(1, &BackupData::default()).unwrap();
        assert_eq!(&bytes[..2], b"PK");
        // And calamine can open them.
        let _ = calamine::Xlsx::new(Cursor::new(bytes)).unwrap();
    }
}
