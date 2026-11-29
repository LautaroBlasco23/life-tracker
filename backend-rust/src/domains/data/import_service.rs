//! Workbook parsing and restore engine, ported from
//! `backend/internal/domain/data/service/import_service.go`.
//!
//! Everything is validated up front, so the destructive phase only starts for
//! a fully valid file. Postgres restores inside one transaction; Mongo runs
//! collection by collection because standalone MongoDB (dev/test) has no
//! cross-collection transactions.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::time::Duration;

use calamine::{Data, ExcelDateTime, Reader, Xlsx};
use chrono::{DateTime, Utc};
use mongodb::Database;
use mongodb::bson::{Document, doc, oid::ObjectId};
use sqlx::PgPool;
use tracing::warn;

use super::calendar::{decode_calendar_event, validate_calendar_event};
use super::model::{
    Activity, ActivityRecord, BackupData, CalendarEvent, Note, Payment, Routine, RoutineActivity,
    TimeRecord, Transaction,
};
use super::schema::*;
use super::values::*;

/// Maximum import size checked by both the Go controller and this service's
/// HTTP handler (32 MB).
pub const MAX_IMPORT_BYTES: usize = 32 << 20;

type Workbook = Xlsx<Cursor<Vec<u8>>>;

/// Open an XLSX workbook from raw bytes.
pub fn read_workbook(bytes: &[u8]) -> Result<Workbook, String> {
    calamine::open_workbook_from_rs(Cursor::new(bytes.to_vec()))
        .map_err(|error| format!("could not read file: {error}"))
}

/// Read a sheet as rows of strings, trimming trailing empty cells the way
/// excelize's `GetRows` does.
pub fn read_rows(workbook: &mut Workbook, name: &str) -> Result<Vec<Vec<String>>, String> {
    let range = workbook
        .worksheet_range(name)
        .map_err(|_| format!("missing sheet {name:?}"))?;
    let mut rows = Vec::with_capacity(range.height());
    for row in range.rows() {
        let mut cells: Vec<String> = row.iter().map(cell_to_string).collect();
        while cells.last().is_some_and(String::is_empty) {
            cells.pop();
        }
        rows.push(cells);
    }
    Ok(rows)
}

fn cell_to_string(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(value) => value.clone(),
        Data::DateTimeIso(value) => value.clone(),
        Data::DurationIso(value) => value.clone(),
        Data::Int(value) => value.to_string(),
        Data::Float(value) => encode_float(*value),
        Data::Bool(value) => encode_bool(*value),
        Data::DateTime(value) => format_excel_datetime(value),
        Data::Error(value) => format!("{value:?}"),
    }
}

fn format_excel_datetime(value: &ExcelDateTime) -> String {
    value
        .as_datetime()
        .map(|datetime| format_naive_datetime(&datetime))
        .unwrap_or_default()
}

/// Validate the `_meta` sheet and the workbook schema version.
fn validate_meta(workbook: &mut Workbook) -> Result<(), String> {
    let rows =
        read_rows(workbook, SHEET_META).map_err(|_| format!("missing {SHEET_META:?} sheet"))?;
    if rows.len() < 2 {
        return Err(format!("missing {SHEET_META:?} sheet"));
    }

    let mut meta: HashMap<String, String> = HashMap::new();
    for row in &rows[1..] {
        if row.len() >= 2 {
            meta.insert(row[0].clone(), row[1].clone());
        }
    }

    let raw = meta
        .get(META_KEY_SCHEMA_VERSION)
        .map(String::as_str)
        .unwrap_or_default();
    match raw.parse::<i64>() {
        Ok(version) if version == SCHEMA_VERSION => Ok(()),
        _ => Err(format!(
            "unsupported backup schema version {raw:?} (expected {SCHEMA_VERSION}) — this file is not compatible with this app version"
        )),
    }
}

/// Parse and validate the whole workbook. Row-level problems accumulate so
/// the user gets a full error report; a structurally broken sheet aborts
/// immediately.
pub fn parse_workbook(bytes: &[u8]) -> Result<BackupData, String> {
    let mut workbook = read_workbook(bytes)?;
    validate_meta(&mut workbook)?;
    parse_open_workbook(&mut workbook)
}

fn parse_open_workbook(workbook: &mut Workbook) -> Result<BackupData, String> {
    let mut data = BackupData::default();
    let mut state = ParseState::default();

    parse_activities(workbook, &mut data, &mut state)?;
    parse_time_records(workbook, &mut data, &mut state)?;
    parse_calendar_events(workbook, &mut data, &mut state)?;
    parse_notes(workbook, &mut data, &mut state)?;
    parse_routines(workbook, &mut data, &mut state)?;
    parse_routine_activities(workbook, &mut data, &mut state)?;
    parse_activity_records(workbook, &mut data, &mut state)?;
    parse_transactions(workbook, &mut data, &mut state)?;
    parse_payments(workbook, &mut data, &mut state)?;

    state.finish()?;
    validate_references(&data, &mut state);
    state.finish()?;
    Ok(data)
}

/// Header-indexed access to a sheet's rows. `GetRows` trims trailing empty
/// cells, so accessors return `""` past the row's end.
struct Sheet {
    index: HashMap<String, usize>,
    rows: Vec<Vec<String>>,
}

impl Sheet {
    fn get(&self, row: &[String], column: &str) -> String {
        self.index
            .get(column)
            .and_then(|index| row.get(*index))
            .cloned()
            .unwrap_or_default()
    }
}

fn header_index(headers: &[&str]) -> HashMap<String, usize> {
    headers
        .iter()
        .enumerate()
        .map(|(index, header)| ((*header).to_string(), index))
        .collect()
}

fn read_sheet(workbook: &mut Workbook, name: &str, want: &[&str]) -> Result<Sheet, String> {
    let mut rows = read_rows(workbook, name).map_err(|_| format!("missing sheet {name:?}"))?;
    if rows.is_empty() {
        return Ok(Sheet {
            index: header_index(want),
            rows: Vec::new(),
        });
    }

    let got = &rows[0];
    if got.len() != want.len() {
        return Err(format!(
            "sheet {name:?}: unexpected column layout (got {} columns, expected {})",
            got.len(),
            want.len()
        ));
    }
    for (index, expected) in want.iter().enumerate() {
        if got[index] != *expected {
            return Err(format!(
                "sheet {name:?}: unexpected column {:?} (expected {:?})",
                got[index], expected
            ));
        }
    }

    let data_rows = rows.split_off(1);
    Ok(Sheet {
        index: header_index(want),
        rows: data_rows,
    })
}

#[derive(Default)]
struct ParseState {
    errors: Vec<String>,
}

impl ParseState {
    fn addf(&mut self, sheet: &str, row: usize, message: impl Into<String>) {
        self.errors
            .push(format!("{sheet} row {row}: {}", message.into()));
    }

    fn finish(&mut self) -> Result<(), String> {
        if self.errors.is_empty() {
            return Ok(());
        }
        if self.errors.len() > 10 {
            let remaining = self.errors.len() - 10;
            self.errors.truncate(10);
            self.errors.push(format!("... and {remaining} more errors"));
        }
        Err(format!(
            "backup file is invalid:\n  - {}",
            self.errors.join("\n  - ")
        ))
    }
}

fn parse_activities(
    workbook: &mut Workbook,
    data: &mut BackupData,
    state: &mut ParseState,
) -> Result<(), String> {
    let sheet = read_sheet(workbook, SHEET_ACTIVITIES, ACTIVITIES_HEADER)?;
    for (index, row) in sheet.rows.iter().enumerate() {
        let row_number = index + 2;
        let id = match decode_uint(&sheet.get(row, "id")) {
            Ok(id) => id,
            Err(error) => {
                state.addf(SHEET_ACTIVITIES, row_number, error);
                continue;
            }
        };
        let completion_amount = match decode_int(&sheet.get(row, "completion_amount")) {
            Ok(value) => value,
            Err(error) => {
                state.addf(
                    SHEET_ACTIVITIES,
                    row_number,
                    format!("completion_amount: {error}"),
                );
                continue;
            }
        };
        let is_active = match decode_bool(&sheet.get(row, "is_active")) {
            Ok(value) => value,
            Err(error) => {
                state.addf(SHEET_ACTIVITIES, row_number, format!("is_active: {error}"));
                continue;
            }
        };
        let (created_at, updated_at, deleted_at) =
            decode_timestamps(state, SHEET_ACTIVITIES, row_number, row, &sheet);

        data.activities.push(Activity {
            id,
            user_id: 0,
            title: sheet.get(row, "title"),
            description: sheet.get(row, "description"),
            frequency: sheet.get(row, "frequency"),
            day_frequency: sheet.get(row, "day_frequency"),
            day_time: sheet.get(row, "day_time"),
            privacy_status: sheet.get(row, "privacy_status"),
            completion_amount,
            is_active,
            created_at,
            updated_at,
            deleted_at,
        });
    }
    Ok(())
}

fn parse_time_records(
    workbook: &mut Workbook,
    data: &mut BackupData,
    state: &mut ParseState,
) -> Result<(), String> {
    let sheet = read_sheet(workbook, SHEET_TIME_RECORDS, TIME_RECORDS_HEADER)?;
    for (index, row) in sheet.rows.iter().enumerate() {
        let row_number = index + 2;
        let id = match decode_uint(&sheet.get(row, "id")) {
            Ok(id) => id,
            Err(error) => {
                state.addf(SHEET_TIME_RECORDS, row_number, error);
                continue;
            }
        };
        let duration_minutes = match decode_int(&sheet.get(row, "duration_minutes")) {
            Ok(value) => value,
            Err(error) => {
                state.addf(
                    SHEET_TIME_RECORDS,
                    row_number,
                    format!("duration_minutes: {error}"),
                );
                continue;
            }
        };
        let (created_at, updated_at, deleted_at) =
            decode_timestamps(state, SHEET_TIME_RECORDS, row_number, row, &sheet);

        data.time_records.push(TimeRecord {
            id,
            user_id: 0,
            category: sheet.get(row, "category"),
            description: sheet.get(row, "description"),
            duration_minutes,
            created_at,
            updated_at,
            deleted_at,
        });
    }
    Ok(())
}

fn parse_calendar_events(
    workbook: &mut Workbook,
    data: &mut BackupData,
    state: &mut ParseState,
) -> Result<(), String> {
    let sheet = read_sheet(workbook, SHEET_CALENDAR_EVENTS, CALENDAR_EVENTS_HEADER)?;
    for (index, row) in sheet.rows.iter().enumerate() {
        let row_number = index + 2;
        let event = match decode_calendar_event(|column| sheet.get(row, column)) {
            Ok(event) => event,
            Err(error) => {
                state.addf(SHEET_CALENDAR_EVENTS, row_number, error);
                continue;
            }
        };
        if let Err(error) = validate_calendar_event(&event) {
            state.addf(SHEET_CALENDAR_EVENTS, row_number, error);
            continue;
        }
        data.calendar_events.push(event);
    }
    Ok(())
}

fn parse_notes(
    workbook: &mut Workbook,
    data: &mut BackupData,
    state: &mut ParseState,
) -> Result<(), String> {
    let sheet = read_sheet(workbook, SHEET_NOTES, NOTES_HEADER)?;
    for (index, row) in sheet.rows.iter().enumerate() {
        let row_number = index + 2;
        let id = match decode_uint(&sheet.get(row, "id")) {
            Ok(id) => id,
            Err(error) => {
                state.addf(SHEET_NOTES, row_number, error);
                continue;
            }
        };
        let (created_at, updated_at, deleted_at) =
            decode_timestamps(state, SHEET_NOTES, row_number, row, &sheet);
        data.notes.push(Note {
            id,
            user_id: 0,
            title: sheet.get(row, "title"),
            content: sheet.get(row, "content"),
            created_at,
            updated_at,
            deleted_at,
        });
    }
    Ok(())
}

fn parse_routines(
    workbook: &mut Workbook,
    data: &mut BackupData,
    state: &mut ParseState,
) -> Result<(), String> {
    let sheet = read_sheet(workbook, SHEET_ROUTINES, ROUTINES_HEADER)?;
    for (index, row) in sheet.rows.iter().enumerate() {
        let row_number = index + 2;
        let id = match decode_uint(&sheet.get(row, "id")) {
            Ok(id) => id,
            Err(error) => {
                state.addf(SHEET_ROUTINES, row_number, error);
                continue;
            }
        };
        let (created_at, updated_at, deleted_at) =
            decode_timestamps(state, SHEET_ROUTINES, row_number, row, &sheet);
        data.routines.push(Routine {
            id,
            user_id: 0,
            title: sheet.get(row, "title"),
            description: sheet.get(row, "description"),
            privacy_status: sheet.get(row, "privacy_status"),
            created_at,
            updated_at,
            deleted_at,
        });
    }
    Ok(())
}

fn parse_routine_activities(
    workbook: &mut Workbook,
    data: &mut BackupData,
    state: &mut ParseState,
) -> Result<(), String> {
    let sheet = read_sheet(
        workbook,
        SHEET_ROUTINE_ACTIVITIES,
        ROUTINE_ACTIVITIES_HEADER,
    )?;
    for (index, row) in sheet.rows.iter().enumerate() {
        let row_number = index + 2;
        let routine_id = match decode_uint(&sheet.get(row, "routine_id")) {
            Ok(id) => id,
            Err(error) => {
                state.addf(
                    SHEET_ROUTINE_ACTIVITIES,
                    row_number,
                    format!("routine_id: {error}"),
                );
                continue;
            }
        };
        let activity_id = match decode_uint(&sheet.get(row, "activity_id")) {
            Ok(id) => id,
            Err(error) => {
                state.addf(
                    SHEET_ROUTINE_ACTIVITIES,
                    row_number,
                    format!("activity_id: {error}"),
                );
                continue;
            }
        };
        let position = match decode_int(&sheet.get(row, "position")) {
            Ok(value) => i32::try_from(value)
                .map_err(|_| format!("invalid number {:?}", sheet.get(row, "position"))),
            Err(error) => Err(error),
        };
        let position = match position {
            Ok(value) => value,
            Err(error) => {
                state.addf(
                    SHEET_ROUTINE_ACTIVITIES,
                    row_number,
                    format!("position: {error}"),
                );
                continue;
            }
        };
        data.routine_activities.push(RoutineActivity {
            routine_id,
            activity_id,
            position,
        });
    }
    Ok(())
}

fn parse_activity_records(
    workbook: &mut Workbook,
    data: &mut BackupData,
    state: &mut ParseState,
) -> Result<(), String> {
    let sheet = read_sheet(workbook, SHEET_ACTIVITY_RECORDS, ACTIVITY_RECORDS_HEADER)?;
    for (index, row) in sheet.rows.iter().enumerate() {
        let row_number = index + 2;
        let id = match decode_object_id(&sheet.get(row, "id")) {
            Ok(id) => id,
            Err(error) => {
                state.addf(SHEET_ACTIVITY_RECORDS, row_number, format!("id: {error}"));
                continue;
            }
        };
        let activity_id = match decode_uint(&sheet.get(row, "activity_id")) {
            Ok(id) => id,
            Err(error) => {
                state.addf(
                    SHEET_ACTIVITY_RECORDS,
                    row_number,
                    format!("activity_id: {error}"),
                );
                continue;
            }
        };
        let completion_date = match decode_time(&sheet.get(row, "completion_date")) {
            Ok(value) => value,
            Err(error) => {
                state.addf(
                    SHEET_ACTIVITY_RECORDS,
                    row_number,
                    format!("completion_date: {error}"),
                );
                continue;
            }
        };
        let created_at = match decode_time(&sheet.get(row, "created_at")) {
            Ok(value) => value,
            Err(error) => {
                state.addf(
                    SHEET_ACTIVITY_RECORDS,
                    row_number,
                    format!("created_at: {error}"),
                );
                continue;
            }
        };
        data.activity_records.push(ActivityRecord {
            id,
            user_id: 0,
            activity_id,
            completion_date,
            notes: sheet.get(row, "notes"),
            created_at,
        });
    }
    Ok(())
}

fn parse_transactions(
    workbook: &mut Workbook,
    data: &mut BackupData,
    state: &mut ParseState,
) -> Result<(), String> {
    let sheet = read_sheet(workbook, SHEET_TRANSACTIONS, TRANSACTIONS_HEADER)?;
    for (index, row) in sheet.rows.iter().enumerate() {
        let row_number = index + 2;
        let id = match decode_object_id(&sheet.get(row, "id")) {
            Ok(id) => id,
            Err(error) => {
                state.addf(SHEET_TRANSACTIONS, row_number, format!("id: {error}"));
                continue;
            }
        };
        let amount = match decode_float(&sheet.get(row, "amount")) {
            Ok(value) => value,
            Err(error) => {
                state.addf(SHEET_TRANSACTIONS, row_number, format!("amount: {error}"));
                continue;
            }
        };
        let date = match decode_time(&sheet.get(row, "date")) {
            Ok(value) => value,
            Err(error) => {
                state.addf(SHEET_TRANSACTIONS, row_number, format!("date: {error}"));
                continue;
            }
        };
        let created_at = match decode_time(&sheet.get(row, "created_at")) {
            Ok(value) => value,
            Err(error) => {
                state.addf(
                    SHEET_TRANSACTIONS,
                    row_number,
                    format!("created_at: {error}"),
                );
                continue;
            }
        };
        let updated_at = match decode_time(&sheet.get(row, "updated_at")) {
            Ok(value) => value,
            Err(error) => {
                state.addf(
                    SHEET_TRANSACTIONS,
                    row_number,
                    format!("updated_at: {error}"),
                );
                continue;
            }
        };
        data.transactions.push(Transaction {
            id,
            user_id: 0,
            transaction_type: sheet.get(row, "type"),
            frequency: sheet.get(row, "frequency"),
            payment_frequency: sheet.get(row, "payment_frequency"),
            amount,
            category: sheet.get(row, "category"),
            description: sheet.get(row, "description"),
            date,
            created_at,
            updated_at,
        });
    }
    Ok(())
}

fn parse_payments(
    workbook: &mut Workbook,
    data: &mut BackupData,
    state: &mut ParseState,
) -> Result<(), String> {
    let sheet = read_sheet(workbook, SHEET_PAYMENTS, PAYMENTS_HEADER)?;
    for (index, row) in sheet.rows.iter().enumerate() {
        let row_number = index + 2;
        let id = match decode_object_id(&sheet.get(row, "id")) {
            Ok(id) => id,
            Err(error) => {
                state.addf(SHEET_PAYMENTS, row_number, format!("id: {error}"));
                continue;
            }
        };
        let transaction_id = match decode_object_id(&sheet.get(row, "transaction_id")) {
            Ok(id) => id,
            Err(error) => {
                state.addf(
                    SHEET_PAYMENTS,
                    row_number,
                    format!("transaction_id: {error}"),
                );
                continue;
            }
        };
        let amount = match decode_float(&sheet.get(row, "amount")) {
            Ok(value) => value,
            Err(error) => {
                state.addf(SHEET_PAYMENTS, row_number, format!("amount: {error}"));
                continue;
            }
        };
        let date = match decode_time(&sheet.get(row, "date")) {
            Ok(value) => value,
            Err(error) => {
                state.addf(SHEET_PAYMENTS, row_number, format!("date: {error}"));
                continue;
            }
        };
        let created_at = match decode_time(&sheet.get(row, "created_at")) {
            Ok(value) => value,
            Err(error) => {
                state.addf(SHEET_PAYMENTS, row_number, format!("created_at: {error}"));
                continue;
            }
        };
        data.payments.push(Payment {
            id,
            transaction_id,
            user_id: 0,
            amount,
            date,
            created_at,
        });
    }
    Ok(())
}

type DecodedTimestamps = (
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
);

fn decode_timestamps(
    state: &mut ParseState,
    sheet_name: &str,
    row_number: usize,
    row: &[String],
    sheet: &Sheet,
) -> DecodedTimestamps {
    let created_at = match decode_time(&sheet.get(row, "created_at")) {
        Ok(value) => Some(value),
        Err(error) => {
            state.addf(sheet_name, row_number, format!("created_at: {error}"));
            None
        }
    };
    let updated_at = match decode_time(&sheet.get(row, "updated_at")) {
        Ok(value) => Some(value),
        Err(error) => {
            state.addf(sheet_name, row_number, format!("updated_at: {error}"));
            None
        }
    };
    let deleted_at = if sheet.get(row, "deleted_at").is_empty() {
        None
    } else {
        match decode_time(&sheet.get(row, "deleted_at")) {
            Ok(value) => Some(value),
            Err(error) => {
                state.addf(sheet_name, row_number, format!("deleted_at: {error}"));
                None
            }
        }
    };
    (created_at, updated_at, deleted_at)
}

/// Check that every cross-entity reference in the file points at a row that
/// is also in the file — the restore would otherwise produce orphans.
fn validate_references(data: &BackupData, state: &mut ParseState) {
    let activity_ids: HashSet<i64> = data.activities.iter().map(|activity| activity.id).collect();
    let routine_ids: HashSet<i64> = data.routines.iter().map(|routine| routine.id).collect();
    let transaction_ids: HashSet<ObjectId> = data
        .transactions
        .iter()
        .map(|transaction| transaction.id)
        .collect();

    for (index, link) in data.routine_activities.iter().enumerate() {
        let row_number = index + 2;
        if !routine_ids.contains(&link.routine_id) {
            state.addf(
                SHEET_ROUTINE_ACTIVITIES,
                row_number,
                format!(
                    "routine_id {} not found in {:?} sheet",
                    link.routine_id, SHEET_ROUTINES
                ),
            );
        }
        if !activity_ids.contains(&link.activity_id) {
            state.addf(
                SHEET_ROUTINE_ACTIVITIES,
                row_number,
                format!(
                    "activity_id {} not found in {:?} sheet",
                    link.activity_id, SHEET_ACTIVITIES
                ),
            );
        }
    }
    for (index, record) in data.activity_records.iter().enumerate() {
        if !activity_ids.contains(&record.activity_id) {
            state.addf(
                SHEET_ACTIVITY_RECORDS,
                index + 2,
                format!(
                    "activity_id {} not found in {:?} sheet",
                    record.activity_id, SHEET_ACTIVITIES
                ),
            );
        }
    }
    for (index, payment) in data.payments.iter().enumerate() {
        if !transaction_ids.contains(&payment.transaction_id) {
            state.addf(
                SHEET_PAYMENTS,
                index + 2,
                format!(
                    "transaction_id {} not found in {:?} sheet",
                    payment.transaction_id.to_hex(),
                    SHEET_TRANSACTIONS
                ),
            );
        }
    }
}

/// Re-own every row in the file with the authenticated user's id. The file's
/// `user_id` columns are ignored so a backup can be restored into a different
/// account.
pub fn apply_user_id(user_id: i64, data: &mut BackupData) {
    for activity in &mut data.activities {
        activity.user_id = user_id;
    }
    for record in &mut data.time_records {
        record.user_id = user_id;
    }
    for event in &mut data.calendar_events {
        event.user_id = user_id;
    }
    for note in &mut data.notes {
        note.user_id = user_id;
    }
    for routine in &mut data.routines {
        routine.user_id = user_id;
    }
    // routine_activities is a pure join table — no user_id column.
    for record in &mut data.activity_records {
        record.user_id = user_id;
    }
    for transaction in &mut data.transactions {
        transaction.user_id = user_id;
    }
    for payment in &mut data.payments {
        payment.user_id = user_id;
    }
}

/// Wipe the user's data and replace it with the workbook contents.
pub async fn restore(
    db: &PgPool,
    mongo: &Database,
    user_id: i64,
    bytes: &[u8],
) -> Result<super::dto::RestoreCounts, String> {
    let mut data = parse_workbook(bytes)?;
    if data.activities.len() > i32::MAX as usize {
        return Err("backup file is invalid: too many rows".to_string());
    }

    apply_user_id(user_id, &mut data);

    restore_postgres(db, user_id, &data).await?;
    repair_sequences(db).await;

    restore_mongo(mongo, user_id, &data).await?;

    Ok(super::dto::RestoreCounts {
        activities: data.activities.len() as i64,
        time_records: data.time_records.len() as i64,
        calendar_events: data.calendar_events.len() as i64,
        notes: data.notes.len() as i64,
        routines: data.routines.len() as i64,
        routine_activities: data.routine_activities.len() as i64,
        activity_records: data.activity_records.len() as i64,
        transactions: data.transactions.len() as i64,
        payments: data.payments.len() as i64,
    })
}

/// Delete the user's rows and insert the file's rows inside a single
/// transaction.
async fn restore_postgres(db: &PgPool, user_id: i64, data: &BackupData) -> Result<(), String> {
    let mut tx = db.begin().await.map_err(|error| error.to_string())?;

    sqlx::query(
        "DELETE FROM routine_activities WHERE routine_id IN (SELECT id FROM routines WHERE user_id = $1)",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await
    .map_err(|error| error.to_string())?;

    // Hard-delete everything the user owns, children first. The table names
    // are a fixed, audited list.
    for table in [
        "routines",
        "activities",
        "time_records",
        "calendar_events",
        "notes",
    ] {
        let statement = format!("DELETE FROM {table} WHERE user_id = $1");
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .map_err(|error| error.to_string())?;
    }

    insert_activities(&mut tx, &data.activities).await?;
    insert_time_records(&mut tx, &data.time_records).await?;
    insert_calendar_events(&mut tx, &data.calendar_events).await?;
    insert_notes(&mut tx, &data.notes).await?;
    insert_routines(&mut tx, &data.routines).await?;
    insert_routine_activities(&mut tx, &data.routine_activities).await?;

    tx.commit().await.map_err(|error| error.to_string())
}

async fn insert_activities(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    rows: &[Activity],
) -> Result<(), String> {
    for row in rows {
        // Go's Activity model declares `gorm:"not null;default:1"` on
        // CompletionAmount. GORM omits zero-value defaulted fields from the
        // INSERT, so an archived 0 is stored as the database default, 1.
        let completion_amount = effective_completion_amount(row.completion_amount);
        sqlx::query(
            "INSERT INTO activities (id, user_id, title, description, frequency, day_frequency, \
             day_time, privacy_status, completion_amount, is_active, created_at, updated_at, deleted_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
        )
        .bind(row.id)
        .bind(row.user_id)
        .bind(&row.title)
        .bind(&row.description)
        .bind(&row.frequency)
        .bind(&row.day_frequency)
        .bind(&row.day_time)
        .bind(&row.privacy_status)
        .bind(completion_amount)
        .bind(row.is_active)
        .bind(row.created_at)
        .bind(row.updated_at)
        .bind(row.deleted_at)
        .execute(&mut **tx)
        .await
        .map_err(|error| format!("activities: {error}"))?;
    }
    Ok(())
}

/// GORM's `default:1` insert behavior for `completion_amount`: a zero value
/// is omitted from the INSERT, so the database default (1) is stored. Any
/// nonzero value — including negatives — is written unchanged.
fn effective_completion_amount(value: i64) -> i64 {
    if value == 0 { 1 } else { value }
}

async fn insert_time_records(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    rows: &[TimeRecord],
) -> Result<(), String> {
    for row in rows {
        sqlx::query(
            "INSERT INTO time_records (id, user_id, category, description, duration_minutes, \
             created_at, updated_at, deleted_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(row.id)
        .bind(row.user_id)
        .bind(&row.category)
        .bind(&row.description)
        .bind(row.duration_minutes)
        .bind(row.created_at)
        .bind(row.updated_at)
        .bind(row.deleted_at)
        .execute(&mut **tx)
        .await
        .map_err(|error| format!("time_records: {error}"))?;
    }
    Ok(())
}

async fn insert_calendar_events(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    rows: &[CalendarEvent],
) -> Result<(), String> {
    for row in rows {
        // No archived id: the id sequence is global, so an archived id could
        // already belong to another user's row.
        sqlx::query(
            "INSERT INTO calendar_events (user_id, title, description, category, start_at, end_at, \
             created_at, updated_at, deleted_at, series_id, occurrence_index, recurrence_rule, \
             recurrence_until, recurrence_interval, recurrence_weekdays) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
        )
        .bind(row.user_id)
        .bind(&row.title)
        .bind(&row.description)
        .bind(&row.category)
        .bind(row.start_at)
        .bind(row.end_at)
        .bind(row.created_at)
        .bind(row.updated_at)
        .bind(row.deleted_at)
        .bind(&row.series_id)
        .bind(row.occurrence_index)
        .bind(&row.recurrence_rule)
        .bind(row.recurrence_until)
        .bind(row.recurrence_interval)
        .bind(&row.recurrence_weekdays)
        .execute(&mut **tx)
        .await
        .map_err(|error| format!("calendar_events: {error}"))?;
    }
    Ok(())
}

async fn insert_notes(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    rows: &[Note],
) -> Result<(), String> {
    for row in rows {
        sqlx::query(
            "INSERT INTO notes (id, user_id, title, content, created_at, updated_at, deleted_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(row.id)
        .bind(row.user_id)
        .bind(&row.title)
        .bind(&row.content)
        .bind(row.created_at)
        .bind(row.updated_at)
        .bind(row.deleted_at)
        .execute(&mut **tx)
        .await
        .map_err(|error| format!("notes: {error}"))?;
    }
    Ok(())
}

async fn insert_routines(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    rows: &[Routine],
) -> Result<(), String> {
    for row in rows {
        // day_time is not part of the workbook; the column default
        // ('notSpecified') applies, while day_frequency is written empty like
        // GORM's zero-value insert.
        sqlx::query(
            "INSERT INTO routines (id, user_id, title, description, privacy_status, day_frequency, \
             created_at, updated_at, deleted_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(row.id)
        .bind(row.user_id)
        .bind(&row.title)
        .bind(&row.description)
        .bind(&row.privacy_status)
        .bind("")
        .bind(row.created_at)
        .bind(row.updated_at)
        .bind(row.deleted_at)
        .execute(&mut **tx)
        .await
        .map_err(|error| format!("routines: {error}"))?;
    }
    Ok(())
}

async fn insert_routine_activities(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    rows: &[RoutineActivity],
) -> Result<(), String> {
    for row in rows {
        sqlx::query(
            "INSERT INTO routine_activities (routine_id, activity_id, position) VALUES ($1, $2, $3)",
        )
        .bind(row.routine_id)
        .bind(row.activity_id)
        .bind(row.position)
        .execute(&mut **tx)
        .await
        .map_err(|error| format!("routine_activities: {error}"))?;
    }
    Ok(())
}

/// Re-align the bigserial sequences after an import that restored explicit
/// ids, so the next insert does not hit duplicate keys.
async fn repair_sequences(db: &PgPool) {
    for table in SERIAL_TABLES {
        // Table names come from the fixed list above, never from input.
        let statement = format!("SELECT COALESCE(MAX(id), 0) FROM {table}");
        let max_id = match sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(statement))
            .fetch_one(db)
            .await
        {
            Ok(value) => value,
            Err(_) => continue,
        };
        if max_id == 0 {
            continue;
        }
        let statement = format!("SELECT setval(pg_get_serial_sequence('{table}', 'id'), $1, true)");
        if let Err(error) = sqlx::query(sqlx::AssertSqlSafe(statement))
            .bind(max_id)
            .execute(db)
            .await
        {
            warn!(table, error = %error, "failed to repair sequence");
        }
    }
}

/// Delete and re-insert the user's Mongo documents, collection by collection.
async fn restore_mongo(mongo: &Database, user_id: i64, data: &BackupData) -> Result<(), String> {
    let operation = async {
        for name in MONGO_COLLECTIONS {
            mongo
                .collection::<Document>(name)
                .delete_many(doc! { "userId": user_id })
                .await
                .map_err(|error| format!("failed to clear {name}: {error}"))?;
        }

        let activity_records: Vec<Document> = data
            .activity_records
            .iter()
            .map(ActivityRecord::to_document)
            .collect();
        let transactions: Vec<Document> = data
            .transactions
            .iter()
            .map(Transaction::to_document)
            .collect();
        let payments: Vec<Document> = data.payments.iter().map(Payment::to_document).collect();

        for (name, documents) in [
            (SHEET_ACTIVITY_RECORDS, activity_records),
            (SHEET_TRANSACTIONS, transactions),
            (SHEET_PAYMENTS, payments),
        ] {
            if documents.is_empty() {
                continue;
            }
            mongo
                .collection::<Document>(name)
                .insert_many(documents)
                .await
                .map_err(|error| format!("failed to restore {name}: {error}"))?;
        }

        Ok(())
    };

    tokio::time::timeout(Duration::from_secs(60), operation)
        .await
        .map_err(|_| "failed to restore data: MongoDB timed out after 60s".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike;
    use rust_xlsxwriter::Workbook as XlsxWriter;

    fn workbook_with_meta(version: &str, extra: &[(&str, &str)]) -> Vec<u8> {
        let mut workbook = XlsxWriter::new();
        let sheet = workbook.add_worksheet();
        sheet.set_name(SHEET_META).unwrap();
        sheet.write_string(0, 0, "key").unwrap();
        sheet.write_string(0, 1, "value").unwrap();
        sheet.write_string(1, 0, META_KEY_SCHEMA_VERSION).unwrap();
        sheet.write_string(1, 1, version).unwrap();
        for (index, (key, value)) in extra.iter().enumerate() {
            sheet.write_string(index as u32 + 2, 0, *key).unwrap();
            sheet.write_string(index as u32 + 2, 1, *value).unwrap();
        }
        workbook.save_to_buffer().unwrap()
    }

    fn workbook_with_meta_and_empty_sheets(version: &str) -> Vec<u8> {
        let mut workbook = XlsxWriter::new();
        let meta = workbook.add_worksheet();
        meta.set_name(SHEET_META).unwrap();
        meta.write_string(0, 0, "key").unwrap();
        meta.write_string(0, 1, "value").unwrap();
        meta.write_string(1, 0, META_KEY_SCHEMA_VERSION).unwrap();
        meta.write_string(1, 1, version).unwrap();
        for entity in ENTITY_SHEETS {
            let sheet = workbook.add_worksheet();
            sheet.set_name(entity.name).unwrap();
            for (index, header) in entity.headers.iter().enumerate() {
                sheet.write_string(0, index as u16, *header).unwrap();
            }
        }
        workbook.save_to_buffer().unwrap()
    }

    #[test]
    fn rejects_garbage_and_missing_meta() {
        let error = parse_workbook(b"this is not xlsx").unwrap_err();
        assert!(error.contains("could not read file"), "{error}");

        let mut workbook = XlsxWriter::new();
        let sheet = workbook.add_worksheet();
        sheet.set_name("Sheet1").unwrap();
        sheet.write_string(0, 0, "id").unwrap();
        let bytes = workbook.save_to_buffer().unwrap();
        let error = parse_workbook(&bytes).unwrap_err();
        assert!(error.contains("_meta"), "{error}");
    }

    #[test]
    fn rejects_unsupported_schema_versions() {
        for version in ["1", "999", "", "two", "2.0", " 2"] {
            let bytes = workbook_with_meta(version, &[]);
            let error = parse_workbook(&bytes).unwrap_err();
            assert!(error.contains("schema version"), "{version}: {error}");
            assert!(error.contains("expected 2"), "{version}: {error}");
        }
    }

    #[test]
    fn accepts_schema_version_with_plus_sign() {
        let bytes = workbook_with_meta_and_empty_sheets("+2");
        let data = parse_workbook(&bytes).unwrap();
        assert!(data.activities.is_empty());
    }

    #[test]
    fn rejects_missing_required_sheets() {
        for missing in [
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
            let mut workbook = XlsxWriter::new();
            let meta = workbook.add_worksheet();
            meta.set_name(SHEET_META).unwrap();
            meta.write_string(0, 0, "key").unwrap();
            meta.write_string(0, 1, "value").unwrap();
            meta.write_string(1, 0, META_KEY_SCHEMA_VERSION).unwrap();
            meta.write_string(1, 1, "2").unwrap();
            for entity in ENTITY_SHEETS {
                if entity.name == missing {
                    continue;
                }
                let sheet = workbook.add_worksheet();
                sheet.set_name(entity.name).unwrap();
                for (index, header) in entity.headers.iter().enumerate() {
                    sheet.write_string(0, index as u16, *header).unwrap();
                }
            }
            let bytes = workbook.save_to_buffer().unwrap();
            let error = parse_workbook(&bytes).unwrap_err();
            assert!(error.contains(missing), "{missing}: {error}");
        }
    }

    #[test]
    fn rejects_wrong_column_layout_and_names() {
        let bytes = workbook_with_meta_and_empty_sheets("2");
        let data = parse_workbook(&bytes).unwrap();
        assert!(data.activities.is_empty());

        // Wrong number of columns in the activities sheet.
        let mut bytes = workbook_with_meta_and_empty_sheets("2");
        {
            let mut workbook = read_workbook(&bytes).unwrap();
            let rows = read_rows(&mut workbook, SHEET_ACTIVITIES).unwrap();
            assert_eq!(rows[0].len(), ACTIVITIES_HEADER.len());
        }
        // Rebuild with a truncated header.
        let mut workbook = XlsxWriter::new();
        let meta = workbook.add_worksheet();
        meta.set_name(SHEET_META).unwrap();
        meta.write_string(0, 0, "key").unwrap();
        meta.write_string(0, 1, "value").unwrap();
        meta.write_string(1, 0, META_KEY_SCHEMA_VERSION).unwrap();
        meta.write_string(1, 1, "2").unwrap();
        for entity in ENTITY_SHEETS {
            let sheet = workbook.add_worksheet();
            sheet.set_name(entity.name).unwrap();
            let headers = if entity.name == SHEET_ACTIVITIES {
                &entity.headers[..entity.headers.len() - 1]
            } else {
                entity.headers
            };
            for (index, header) in headers.iter().enumerate() {
                sheet.write_string(0, index as u16, *header).unwrap();
            }
        }
        bytes = workbook.save_to_buffer().unwrap();
        let error = parse_workbook(&bytes).unwrap_err();
        assert!(error.contains("unexpected column layout"), "{error}");
    }

    #[test]
    fn rejects_malformed_rows_and_broken_references() {
        let mut workbook = XlsxWriter::new();
        let meta = workbook.add_worksheet();
        meta.set_name(SHEET_META).unwrap();
        meta.write_string(0, 0, "key").unwrap();
        meta.write_string(0, 1, "value").unwrap();
        meta.write_string(1, 0, META_KEY_SCHEMA_VERSION).unwrap();
        meta.write_string(1, 1, "2").unwrap();
        for entity in ENTITY_SHEETS {
            let sheet = workbook.add_worksheet();
            sheet.set_name(entity.name).unwrap();
            for (index, header) in entity.headers.iter().enumerate() {
                sheet.write_string(0, index as u16, *header).unwrap();
            }
        }
        // An activity row with a broken id.
        let activities = workbook.worksheet_from_name(SHEET_ACTIVITIES).unwrap();
        activities.write_string(1, 0, "not-a-number").unwrap();
        let bytes = workbook.save_to_buffer().unwrap();
        let error = parse_workbook(&bytes).unwrap_err();
        assert!(error.contains("activities row 2"), "{error}");
        assert!(error.contains("invalid id"), "{error}");
    }

    #[test]
    fn accumulates_row_errors_and_caps_the_report() {
        let mut state = ParseState::default();
        for row in 0..12 {
            state.addf(SHEET_ACTIVITIES, row + 2, "broken");
        }
        let error = state.finish().unwrap_err();
        assert!(error.contains("... and 2 more errors"), "{error}");
        assert!(error.matches("activities row").count() == 10);
    }

    #[test]
    fn reference_validation_reports_missing_parents() {
        let mut data = BackupData {
            routine_activities: vec![RoutineActivity {
                routine_id: 4242,
                activity_id: 12,
                position: 0,
            }],
            activity_records: vec![ActivityRecord {
                id: ObjectId::from_bytes([1u8; 12]),
                user_id: 1,
                activity_id: 12,
                completion_date: zero_time(),
                notes: String::new(),
                created_at: zero_time(),
            }],
            payments: vec![Payment {
                id: ObjectId::from_bytes([2u8; 12]),
                transaction_id: ObjectId::from_bytes([3u8; 12]),
                user_id: 1,
                amount: 1.0,
                date: zero_time(),
                created_at: zero_time(),
            }],
            ..BackupData::default()
        };
        let mut state = ParseState::default();
        validate_references(&data, &mut state);
        let error = state.finish().unwrap_err();
        assert!(error.contains("routine_id 4242"), "{error}");
        assert!(error.contains("activity_id 12"), "{error}");
        assert!(error.contains("transaction_id 0303"), "{error}");

        // Adding the parents clears the errors.
        data.activities.push(Activity {
            id: 12,
            user_id: 1,
            title: "Activity".to_string(),
            description: String::new(),
            frequency: "daily".to_string(),
            day_frequency: String::new(),
            day_time: "notSpecified".to_string(),
            privacy_status: "private".to_string(),
            completion_amount: 1,
            is_active: true,
            created_at: Some(zero_time()),
            updated_at: Some(zero_time()),
            deleted_at: None,
        });
        data.routines.push(Routine {
            id: 4242,
            user_id: 1,
            title: "Routine".to_string(),
            description: String::new(),
            privacy_status: "private".to_string(),
            created_at: Some(zero_time()),
            updated_at: Some(zero_time()),
            deleted_at: None,
        });
        data.transactions.push(Transaction {
            id: ObjectId::from_bytes([3u8; 12]),
            user_id: 1,
            transaction_type: "income".to_string(),
            frequency: "fixed".to_string(),
            payment_frequency: String::new(),
            amount: 1.0,
            category: "salary".to_string(),
            description: String::new(),
            date: zero_time(),
            created_at: zero_time(),
            updated_at: zero_time(),
        });
        let mut state = ParseState::default();
        validate_references(&data, &mut state);
        state.finish().unwrap();
    }

    #[test]
    fn row_errors_accumulate_across_sheets() {
        let mut workbook = XlsxWriter::new();
        let meta = workbook.add_worksheet();
        meta.set_name(SHEET_META).unwrap();
        meta.write_string(0, 0, "key").unwrap();
        meta.write_string(0, 1, "value").unwrap();
        meta.write_string(1, 0, META_KEY_SCHEMA_VERSION).unwrap();
        meta.write_string(1, 1, "2").unwrap();
        for entity in ENTITY_SHEETS {
            let sheet = workbook.add_worksheet();
            sheet.set_name(entity.name).unwrap();
            for (index, header) in entity.headers.iter().enumerate() {
                sheet.write_string(0, index as u16, *header).unwrap();
            }
        }
        workbook
            .worksheet_from_name(SHEET_ACTIVITIES)
            .unwrap()
            .write_string(1, 0, "broken")
            .unwrap();
        workbook
            .worksheet_from_name(SHEET_NOTES)
            .unwrap()
            .write_string(1, 0, "also-broken")
            .unwrap();
        let bytes = workbook.save_to_buffer().unwrap();
        let error = parse_workbook(&bytes).unwrap_err();
        assert!(error.contains("activities row 2"), "{error}");
        assert!(error.contains("notes row 2"), "{error}");
    }

    #[test]
    fn zero_completion_amount_uses_go_default_but_nonzero_is_unchanged() {
        assert_eq!(effective_completion_amount(0), 1);
        assert_eq!(effective_completion_amount(1), 1);
        assert_eq!(effective_completion_amount(2), 2);
        assert_eq!(effective_completion_amount(-3), -3);
        assert_eq!(effective_completion_amount(i64::MAX), i64::MAX);
    }

    #[test]
    fn excel_datetime_cells_are_accepted() {
        // A numeric Excel serial date (2026-09-01 10:00 UTC) is formatted as
        // RFC3339 and then parsed by the normal timestamp decoder.
        let serial = 46266.4166666667_f64;
        let datetime = ExcelDateTime::new(serial, calamine::ExcelDateTimeType::DateTime, false);
        let text = format_excel_datetime(&datetime);
        assert!(text.starts_with("2026-09-01T10:00:00"), "{text}");
        assert!(decode_time(&text).is_ok());
        assert_eq!(datetime.as_datetime().unwrap().hour(), 10);
    }
}
