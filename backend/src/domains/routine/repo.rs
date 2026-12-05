//! PostgreSQL routine repository, mirroring the GORM queries including the
//! soft-delete default scope.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres, QueryBuilder};

use crate::domains::activity::dto::RoutineRef;
use crate::domains::activity::error::RepoError;

use super::model::{Routine, RoutineActivity};

type RoutineTuple = (
    i64,
    i64,
    String,
    String,
    String,
    String,
    String,
    DateTime<Utc>,
    DateTime<Utc>,
);

fn routine_from_tuple(row: RoutineTuple) -> Routine {
    Routine {
        id: row.0,
        user_id: row.1,
        title: row.2,
        description: row.3,
        privacy_status: row.4,
        day_time: row.5,
        day_frequency: row.6,
        created_at: row.7,
        updated_at: row.8,
    }
}

#[derive(Debug, Clone, Default)]
pub struct RoutineUpdates {
    pub title: Option<String>,
    pub description: Option<String>,
    pub privacy_status: Option<String>,
    pub day_time: Option<String>,
    pub day_frequency: Option<String>,
}

impl RoutineUpdates {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.description.is_none()
            && self.privacy_status.is_none()
            && self.day_time.is_none()
            && self.day_frequency.is_none()
    }
}

#[derive(Clone)]
pub struct RoutineRepository {
    db: PgPool,
}

impl RoutineRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    pub async fn create(&self, routine: &mut Routine) -> Result<(), RepoError> {
        let (id, created_at, updated_at): (i64, DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
            "INSERT INTO routines (user_id, title, description, privacy_status, day_time, \
             day_frequency, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
             RETURNING id, created_at, updated_at",
        )
        .bind(routine.user_id)
        .bind(&routine.title)
        .bind(&routine.description)
        .bind(&routine.privacy_status)
        .bind(&routine.day_time)
        .bind(&routine.day_frequency)
        .bind(routine.created_at)
        .bind(routine.updated_at)
        .fetch_one(&self.db)
        .await?;

        routine.id = id;
        routine.created_at = created_at;
        routine.updated_at = updated_at;
        Ok(())
    }

    pub async fn find_by_id(&self, id: i64, user_id: i64) -> Result<Routine, RepoError> {
        let row: RoutineTuple = sqlx::query_as(
            "SELECT id, user_id, title, COALESCE(description, ''), privacy_status, day_time, \
             COALESCE(day_frequency, ''), created_at, updated_at FROM routines \
             WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL",
        )
        .bind(id)
        .bind(user_id)
        .fetch_one(&self.db)
        .await?;
        Ok(routine_from_tuple(row))
    }

    pub async fn find_by_id_public(&self, id: i64) -> Result<Routine, RepoError> {
        let row: RoutineTuple = sqlx::query_as(
            "SELECT id, user_id, title, COALESCE(description, ''), privacy_status, day_time, \
             COALESCE(day_frequency, ''), created_at, updated_at FROM routines \
             WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(id)
        .fetch_one(&self.db)
        .await?;
        Ok(routine_from_tuple(row))
    }

    pub async fn find_by_user_id(&self, user_id: i64) -> Result<Vec<Routine>, RepoError> {
        let rows: Vec<RoutineTuple> = sqlx::query_as(
            "SELECT id, user_id, title, COALESCE(description, ''), privacy_status, day_time, \
             COALESCE(day_frequency, ''), created_at, updated_at FROM routines \
             WHERE user_id = $1 AND deleted_at IS NULL ORDER BY id ASC",
        )
        .bind(user_id)
        .fetch_all(&self.db)
        .await?;
        Ok(rows.into_iter().map(routine_from_tuple).collect())
    }

    pub async fn find_public_by_user_id(&self, user_id: i64) -> Result<Vec<Routine>, RepoError> {
        let rows: Vec<RoutineTuple> = sqlx::query_as(
            "SELECT id, user_id, title, COALESCE(description, ''), privacy_status, day_time, \
             COALESCE(day_frequency, ''), created_at, updated_at FROM routines \
             WHERE user_id = $1 AND privacy_status = 'public' AND deleted_at IS NULL \
             ORDER BY id ASC",
        )
        .bind(user_id)
        .fetch_all(&self.db)
        .await?;
        Ok(rows.into_iter().map(routine_from_tuple).collect())
    }

    pub async fn update(&self, id: i64, updates: &RoutineUpdates) -> Result<(), RepoError> {
        if updates.is_empty() {
            return Ok(());
        }
        let mut builder = QueryBuilder::<Postgres>::new("UPDATE routines SET updated_at = now()");
        if let Some(value) = &updates.title {
            builder.push(", title = ").push_bind(value.clone());
        }
        if let Some(value) = &updates.description {
            builder.push(", description = ").push_bind(value.clone());
        }
        if let Some(value) = &updates.privacy_status {
            builder.push(", privacy_status = ").push_bind(value.clone());
        }
        if let Some(value) = &updates.day_time {
            builder.push(", day_time = ").push_bind(value.clone());
        }
        if let Some(value) = &updates.day_frequency {
            builder.push(", day_frequency = ").push_bind(value.clone());
        }
        builder.push(" WHERE id = ").push_bind(id);
        builder.push(" AND deleted_at IS NULL");

        builder.build().execute(&self.db).await?;
        Ok(())
    }

    pub async fn delete(&self, id: i64, user_id: i64) -> Result<(), RepoError> {
        let result = sqlx::query(
            "UPDATE routines SET deleted_at = now() \
             WHERE user_id = $1 AND id = $2 AND deleted_at IS NULL",
        )
        .bind(user_id)
        .bind(id)
        .execute(&self.db)
        .await?;
        if result.rows_affected() == 0 {
            return Err(RepoError::NotFound);
        }
        Ok(())
    }

    pub async fn set_activities(
        &self,
        routine_id: i64,
        items: &[RoutineActivity],
    ) -> Result<(), RepoError> {
        let mut tx = self.db.begin().await?;
        sqlx::query("DELETE FROM routine_activities WHERE routine_id = $1")
            .bind(routine_id)
            .execute(&mut *tx)
            .await?;
        for item in items {
            sqlx::query(
                "INSERT INTO routine_activities (routine_id, activity_id, position) \
                 VALUES ($1, $2, $3)",
            )
            .bind(item.routine_id)
            .bind(item.activity_id)
            .bind(item.position)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn get_activities(&self, routine_id: i64) -> Result<Vec<RoutineActivity>, RepoError> {
        let rows: Vec<(i64, i64, i32)> = sqlx::query_as(
            "SELECT routine_id, activity_id, position FROM routine_activities \
             WHERE routine_id = $1 ORDER BY position ASC",
        )
        .bind(routine_id)
        .fetch_all(&self.db)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(routine_id, activity_id, position)| RoutineActivity {
                routine_id,
                activity_id,
                position,
            })
            .collect())
    }

    pub async fn find_routines_by_activity_ids(
        &self,
        activity_ids: &[i64],
        user_id: i64,
    ) -> Result<HashMap<i64, Vec<RoutineRef>>, RepoError> {
        if activity_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let rows: Vec<(i64, i64, String)> = sqlx::query_as(
            "SELECT routine_activities.activity_id, routines.id, routines.title \
             FROM routine_activities \
             JOIN routines ON routines.id = routine_activities.routine_id \
             WHERE routine_activities.activity_id = ANY($1) \
               AND routines.user_id = $2 AND routines.deleted_at IS NULL \
             ORDER BY routines.title ASC",
        )
        .bind(activity_ids)
        .bind(user_id)
        .fetch_all(&self.db)
        .await?;

        let mut result: HashMap<i64, Vec<RoutineRef>> = HashMap::new();
        for (activity_id, routine_id, title) in rows {
            result.entry(activity_id).or_default().push(RoutineRef {
                id: routine_id,
                title,
            });
        }
        Ok(result)
    }
}
