//! SQLx repository for `calendar_events`.
//!
//! Mirrors `backend/internal/domain/calendar/repository`: GORM's default soft
//! delete scope is written out explicitly (`deleted_at IS NULL`), and the
//! overlap filter is the half-open `end_at > from AND start_at < to`.

use sqlx::{PgPool, Postgres, Transaction};

use super::model::{CalendarEventFilter, CalendarEventRow, CalendarEventUpdates, NewCalendarEvent};

const INSERT: &str = "INSERT INTO calendar_events (user_id, title, description, category, \
     start_at, end_at, series_id, occurrence_index, recurrence_rule, recurrence_until, \
     recurrence_interval, recurrence_weekdays, created_at, updated_at) \
     VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$13) \
     RETURNING id, user_id, title, description, category, start_at, end_at, series_id, \
     occurrence_index, recurrence_rule, recurrence_until, recurrence_interval, \
     recurrence_weekdays, created_at, updated_at";

const FIND_BY_ID: &str = "SELECT id, user_id, title, description, category, start_at, end_at, \
     series_id, occurrence_index, recurrence_rule, recurrence_until, recurrence_interval, \
     recurrence_weekdays, created_at, updated_at FROM calendar_events \
     WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL";

const FIND_BY_USER: &str = "SELECT id, user_id, title, description, category, start_at, end_at, \
     series_id, occurrence_index, recurrence_rule, recurrence_until, recurrence_interval, \
     recurrence_weekdays, created_at, updated_at FROM calendar_events \
     WHERE user_id = $1 AND deleted_at IS NULL \
     AND ($2::timestamptz IS NULL OR end_at > $2) \
     AND ($3::timestamptz IS NULL OR start_at < $3) \
     ORDER BY start_at ASC, id ASC";

const FIND_BY_SERIES: &str = "SELECT id, user_id, title, description, category, start_at, end_at, \
     series_id, occurrence_index, recurrence_rule, recurrence_until, recurrence_interval, \
     recurrence_weekdays, created_at, updated_at FROM calendar_events \
     WHERE user_id = $1 AND series_id = $2 AND deleted_at IS NULL \
     ORDER BY occurrence_index ASC, start_at ASC, id ASC";

const UPDATE: &str = "UPDATE calendar_events SET \
     title = COALESCE($2::text, title), \
     description = COALESCE($3::text, description), \
     category = COALESCE($4::text, category), \
     start_at = COALESCE($5::timestamptz, start_at), \
     end_at = COALESCE($6::timestamptz, end_at), \
     updated_at = now() \
     WHERE id = $1 AND deleted_at IS NULL";

const DELETE: &str = "UPDATE calendar_events SET deleted_at = now() \
     WHERE user_id = $1 AND id = $2 AND deleted_at IS NULL";

const DELETE_SERIES: &str = "UPDATE calendar_events SET deleted_at = now() \
     WHERE user_id = $1 AND series_id = $2 AND deleted_at IS NULL";

#[derive(Debug, thiserror::Error)]
pub enum RepositoryError {
    #[error("calendar event not found")]
    NotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

#[derive(Clone)]
pub struct CalendarEventRepository {
    db: PgPool,
}

impl CalendarEventRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    pub async fn create(
        &self,
        event: &NewCalendarEvent,
    ) -> Result<CalendarEventRow, RepositoryError> {
        let now = chrono::Utc::now();
        let row = sqlx::query_as::<_, CalendarEventRow>(INSERT)
            .bind(event.user_id)
            .bind(&event.title)
            .bind(&event.description)
            .bind(&event.category)
            .bind(event.start_at)
            .bind(event.end_at)
            .bind(&event.series_id)
            .bind(event.occurrence_index)
            .bind(&event.recurrence_rule)
            .bind(event.recurrence_until)
            .bind(event.recurrence_interval)
            .bind(&event.recurrence_weekdays)
            .bind(now)
            .fetch_one(&self.db)
            .await?;
        Ok(row)
    }

    /// Insert every occurrence inside one transaction, like Go's
    /// `WithinTransaction`. A failure leaves no partial series behind.
    pub async fn create_many(
        &self,
        events: &[NewCalendarEvent],
    ) -> Result<Vec<CalendarEventRow>, RepositoryError> {
        let mut tx: Transaction<'_, Postgres> = self.db.begin().await?;
        let now = chrono::Utc::now();
        let mut rows = Vec::with_capacity(events.len());
        for event in events {
            let row = sqlx::query_as::<_, CalendarEventRow>(INSERT)
                .bind(event.user_id)
                .bind(&event.title)
                .bind(&event.description)
                .bind(&event.category)
                .bind(event.start_at)
                .bind(event.end_at)
                .bind(&event.series_id)
                .bind(event.occurrence_index)
                .bind(&event.recurrence_rule)
                .bind(event.recurrence_until)
                .bind(event.recurrence_interval)
                .bind(&event.recurrence_weekdays)
                .bind(now)
                .fetch_one(&mut *tx)
                .await?;
            rows.push(row);
        }
        tx.commit().await?;
        Ok(rows)
    }

    pub async fn find_by_id(
        &self,
        id: i64,
        user_id: i64,
    ) -> Result<CalendarEventRow, RepositoryError> {
        let row = sqlx::query_as::<_, CalendarEventRow>(FIND_BY_ID)
            .bind(id)
            .bind(user_id)
            .fetch_optional(&self.db)
            .await?;
        row.ok_or(RepositoryError::NotFound)
    }

    pub async fn find_by_user_id(
        &self,
        user_id: i64,
        filter: &CalendarEventFilter,
    ) -> Result<Vec<CalendarEventRow>, RepositoryError> {
        let rows = sqlx::query_as::<_, CalendarEventRow>(FIND_BY_USER)
            .bind(user_id)
            .bind(filter.from)
            .bind(filter.to)
            .fetch_all(&self.db)
            .await?;
        Ok(rows)
    }

    /// Occurrences of a series, oldest first.
    pub async fn find_by_series(
        &self,
        user_id: i64,
        series_id: &str,
    ) -> Result<Vec<CalendarEventRow>, RepositoryError> {
        let rows = sqlx::query_as::<_, CalendarEventRow>(FIND_BY_SERIES)
            .bind(user_id)
            .bind(series_id)
            .fetch_all(&self.db)
            .await?;
        Ok(rows)
    }

    /// Apply a partial update. GORM also bumps `updated_at` for map updates.
    pub async fn update(
        &self,
        id: i64,
        updates: &CalendarEventUpdates,
    ) -> Result<(), RepositoryError> {
        sqlx::query(UPDATE)
            .bind(id)
            .bind(updates.title.as_deref())
            .bind(updates.description.as_deref())
            .bind(updates.category.as_deref())
            .bind(updates.start_at)
            .bind(updates.end_at)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Soft-delete one owned event; 0 affected rows means not found.
    pub async fn delete(&self, id: i64, user_id: i64) -> Result<(), RepositoryError> {
        let result = sqlx::query(DELETE)
            .bind(user_id)
            .bind(id)
            .execute(&self.db)
            .await?;
        if result.rows_affected() == 0 {
            return Err(RepositoryError::NotFound);
        }
        Ok(())
    }

    /// Soft-delete every occurrence of a series and return the row count.
    pub async fn delete_series(
        &self,
        user_id: i64,
        series_id: &str,
    ) -> Result<u64, RepositoryError> {
        let result = sqlx::query(DELETE_SERIES)
            .bind(user_id)
            .bind(series_id)
            .execute(&self.db)
            .await?;
        Ok(result.rows_affected())
    }

    /// Update every occurrence of a series in one transaction.
    pub async fn update_series(
        &self,
        rows: &[(i64, CalendarEventUpdates)],
    ) -> Result<(), RepositoryError> {
        let mut tx = self.db.begin().await?;
        for (id, updates) in rows {
            sqlx::query(UPDATE)
                .bind(id)
                .bind(updates.title.as_deref())
                .bind(updates.description.as_deref())
                .bind(updates.category.as_deref())
                .bind(updates.start_at)
                .bind(updates.end_at)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}
