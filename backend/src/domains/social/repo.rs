//! Social repositories: follows, subscriptions and the minimal auth/user
//! reads. All SQL mirrors the GORM queries (including soft-delete scopes).

use chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres, Transaction};

use crate::domains::activity::error::RepoError;
use crate::domains::activity::model::{Activity, DAY_TIME_NOT_SPECIFIED, PRIVACY_PRIVATE};
use crate::domains::routine::model::Routine;

use super::model::{AuthRow, Follow, Subscription, UserRow};

type FollowTuple = (i64, i64, String, DateTime<Utc>, Option<DateTime<Utc>>);
type SubscriptionTuple = (i64, i64, i64, String, i64, i64, DateTime<Utc>);

fn follow_from_tuple(row: FollowTuple) -> Follow {
    Follow {
        follower_id: row.0,
        followee_id: row.1,
        status: row.2,
        created_at: row.3,
        accepted_at: row.4,
    }
}

fn subscription_from_tuple(row: SubscriptionTuple) -> Subscription {
    Subscription {
        id: row.0,
        subscriber_user_id: row.1,
        source_user_id: row.2,
        source_type: row.3,
        source_id: row.4,
        cloned_id: row.5,
        created_at: row.6,
    }
}

#[derive(Clone)]
pub struct FollowRepository {
    db: PgPool,
}

impl FollowRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    pub async fn create(&self, follow: &Follow) -> Result<(), RepoError> {
        sqlx::query(
            "INSERT INTO follows (follower_id, followee_id, status, created_at, accepted_at) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(follow.follower_id)
        .bind(follow.followee_id)
        .bind(&follow.status)
        .bind(follow.created_at)
        .bind(follow.accepted_at)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    pub async fn find_follow(
        &self,
        follower_id: i64,
        followee_id: i64,
    ) -> Result<Option<Follow>, RepoError> {
        let row: Option<FollowTuple> = sqlx::query_as(
            "SELECT follower_id, followee_id, status, created_at, accepted_at FROM follows \
             WHERE follower_id = $1 AND followee_id = $2",
        )
        .bind(follower_id)
        .bind(followee_id)
        .fetch_optional(&self.db)
        .await?;
        Ok(row.map(follow_from_tuple))
    }

    pub async fn update_status(
        &self,
        follower_id: i64,
        followee_id: i64,
        status: &str,
        accepted_at: Option<DateTime<Utc>>,
    ) -> Result<(), RepoError> {
        if let Some(accepted_at) = accepted_at {
            sqlx::query(
                "UPDATE follows SET status = $3, accepted_at = $4 \
                 WHERE follower_id = $1 AND followee_id = $2",
            )
            .bind(follower_id)
            .bind(followee_id)
            .bind(status)
            .bind(accepted_at)
            .execute(&self.db)
            .await?;
        } else {
            sqlx::query(
                "UPDATE follows SET status = $3 \
                 WHERE follower_id = $1 AND followee_id = $2",
            )
            .bind(follower_id)
            .bind(followee_id)
            .bind(status)
            .execute(&self.db)
            .await?;
        }
        Ok(())
    }

    pub async fn delete(&self, follower_id: i64, followee_id: i64) -> Result<(), RepoError> {
        let result = sqlx::query("DELETE FROM follows WHERE follower_id = $1 AND followee_id = $2")
            .bind(follower_id)
            .bind(followee_id)
            .execute(&self.db)
            .await?;
        if result.rows_affected() == 0 {
            return Err(RepoError::NotFound);
        }
        Ok(())
    }

    pub async fn find_pending_for_followee(
        &self,
        followee_id: i64,
    ) -> Result<Vec<Follow>, RepoError> {
        let rows: Vec<FollowTuple> = sqlx::query_as(
            "SELECT follower_id, followee_id, status, created_at, accepted_at FROM follows \
             WHERE followee_id = $1 AND status = 'pending' ORDER BY follower_id ASC",
        )
        .bind(followee_id)
        .fetch_all(&self.db)
        .await?;
        Ok(rows.into_iter().map(follow_from_tuple).collect())
    }

    pub async fn find_followers(
        &self,
        followee_id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Follow>, i64), RepoError> {
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM follows WHERE followee_id = $1 AND status = 'accepted'",
        )
        .bind(followee_id)
        .fetch_one(&self.db)
        .await?;

        let rows: Vec<FollowTuple> = sqlx::query_as(
            "SELECT follower_id, followee_id, status, created_at, accepted_at FROM follows \
             WHERE followee_id = $1 AND status = 'accepted' \
             ORDER BY follower_id ASC LIMIT $2 OFFSET $3",
        )
        .bind(followee_id)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.db)
        .await?;
        Ok((rows.into_iter().map(follow_from_tuple).collect(), total))
    }

    pub async fn find_following(
        &self,
        follower_id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Follow>, i64), RepoError> {
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM follows WHERE follower_id = $1 AND status = 'accepted'",
        )
        .bind(follower_id)
        .fetch_one(&self.db)
        .await?;

        let rows: Vec<FollowTuple> = sqlx::query_as(
            "SELECT follower_id, followee_id, status, created_at, accepted_at FROM follows \
             WHERE follower_id = $1 AND status = 'accepted' \
             ORDER BY followee_id ASC LIMIT $2 OFFSET $3",
        )
        .bind(follower_id)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.db)
        .await?;
        Ok((rows.into_iter().map(follow_from_tuple).collect(), total))
    }

    pub async fn count_followers(&self, followee_id: i64) -> Result<i64, RepoError> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM follows WHERE followee_id = $1 AND status = 'accepted'",
        )
        .bind(followee_id)
        .fetch_one(&self.db)
        .await?;
        Ok(count)
    }

    pub async fn count_following(&self, follower_id: i64) -> Result<i64, RepoError> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM follows WHERE follower_id = $1 AND status = 'accepted'",
        )
        .bind(follower_id)
        .fetch_one(&self.db)
        .await?;
        Ok(count)
    }
}

#[derive(Clone)]
pub struct SubscriptionRepository {
    db: PgPool,
}

impl SubscriptionRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    pub async fn find_existing(
        &self,
        subscriber_user_id: i64,
        source_type: &str,
        source_id: i64,
    ) -> Result<Option<Subscription>, RepoError> {
        let row: Option<SubscriptionTuple> = sqlx::query_as(
            "SELECT id, subscriber_user_id, source_user_id, source_type, source_id, cloned_id, \
             created_at FROM subscriptions \
             WHERE subscriber_user_id = $1 AND source_type = $2 AND source_id = $3 \
             AND deleted_at IS NULL",
        )
        .bind(subscriber_user_id)
        .bind(source_type)
        .bind(source_id)
        .fetch_optional(&self.db)
        .await?;
        Ok(row.map(subscription_from_tuple))
    }

    pub async fn find_by_subscriber(
        &self,
        subscriber_user_id: i64,
    ) -> Result<Vec<Subscription>, RepoError> {
        let rows: Vec<SubscriptionTuple> = sqlx::query_as(
            "SELECT id, subscriber_user_id, source_user_id, source_type, source_id, cloned_id, \
             created_at FROM subscriptions \
             WHERE subscriber_user_id = $1 AND deleted_at IS NULL ORDER BY id ASC",
        )
        .bind(subscriber_user_id)
        .fetch_all(&self.db)
        .await?;
        Ok(rows.into_iter().map(subscription_from_tuple).collect())
    }

    pub async fn delete(&self, id: i64, subscriber_user_id: i64) -> Result<(), RepoError> {
        // GORM ignores RowsAffected here; deleting a missing row still succeeds.
        sqlx::query(
            "UPDATE subscriptions SET deleted_at = now() \
             WHERE subscriber_user_id = $1 AND id = $2 AND deleted_at IS NULL",
        )
        .bind(subscriber_user_id)
        .bind(id)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    pub async fn create_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        subscriber_user_id: i64,
        source_user_id: i64,
        source_type: &str,
        source_id: i64,
        cloned_id: i64,
    ) -> Result<Subscription, RepoError> {
        let (id, created_at): (i64, DateTime<Utc>) = sqlx::query_as(
            "INSERT INTO subscriptions (subscriber_user_id, source_user_id, source_type, \
             source_id, cloned_id, created_at) VALUES ($1, $2, $3, $4, $5, now()) \
             RETURNING id, created_at",
        )
        .bind(subscriber_user_id)
        .bind(source_user_id)
        .bind(source_type)
        .bind(source_id)
        .bind(cloned_id)
        .fetch_one(&mut **tx)
        .await?;

        Ok(Subscription {
            id,
            subscriber_user_id,
            source_user_id,
            source_type: source_type.to_string(),
            source_id,
            cloned_id,
            created_at,
        })
    }

    /// Clone an activity exactly like the Go subscription handler: active,
    /// private, and with the source's schedule copied.
    pub async fn clone_activity_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        subscriber_user_id: i64,
        source: &Activity,
    ) -> Result<i64, RepoError> {
        let now = Utc::now();
        let day_time = if source.day_time.is_empty() {
            DAY_TIME_NOT_SPECIFIED
        } else {
            source.day_time.as_str()
        };
        let (id,): (i64,) = sqlx::query_as(
            "INSERT INTO activities (user_id, title, description, frequency, day_frequency, \
             day_time, privacy_status, completion_amount, is_active, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, true, $9, $10) RETURNING id",
        )
        .bind(subscriber_user_id)
        .bind(&source.title)
        .bind(&source.description)
        .bind(&source.frequency)
        .bind(&source.day_frequency)
        .bind(day_time)
        .bind(PRIVACY_PRIVATE)
        .bind(i64::from(source.completion_amount))
        .bind(now)
        .bind(now)
        .fetch_one(&mut **tx)
        .await?;
        Ok(id)
    }

    /// Clone a routine. Go copies only user/title/description/privacy; the DB
    /// defaults backfill `day_time='notSpecified'` and `day_frequency=''`.
    pub async fn clone_routine_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        subscriber_user_id: i64,
        source: &Routine,
    ) -> Result<i64, RepoError> {
        let now = Utc::now();
        let (id,): (i64,) = sqlx::query_as(
            "INSERT INTO routines (user_id, title, description, privacy_status, day_time, \
             day_frequency, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, '', $6, $7) RETURNING id",
        )
        .bind(subscriber_user_id)
        .bind(&source.title)
        .bind(&source.description)
        .bind(PRIVACY_PRIVATE)
        .bind(DAY_TIME_NOT_SPECIFIED)
        .bind(now)
        .bind(now)
        .fetch_one(&mut **tx)
        .await?;
        Ok(id)
    }

    pub async fn add_routine_activity_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        routine_id: i64,
        activity_id: i64,
        position: i32,
    ) -> Result<(), RepoError> {
        sqlx::query(
            "INSERT INTO routine_activities (routine_id, activity_id, position) \
             VALUES ($1, $2, $3)",
        )
        .bind(routine_id)
        .bind(activity_id)
        .bind(position)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct AuthRepository {
    db: PgPool,
}

impl AuthRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    pub async fn find_by_username(&self, username: &str) -> Result<Option<AuthRow>, RepoError> {
        let row: Option<(i64, i64, String, String)> = sqlx::query_as(
            "SELECT id, user_id, username, email FROM auths \
             WHERE LOWER(username) = LOWER($1) AND deleted_at IS NULL",
        )
        .bind(username)
        .fetch_optional(&self.db)
        .await?;
        Ok(row.map(|(id, user_id, username, email)| AuthRow {
            id,
            user_id,
            username,
            email,
        }))
    }

    pub async fn find_by_user_id(&self, user_id: i64) -> Result<Option<AuthRow>, RepoError> {
        let row: Option<(i64, i64, String, String)> = sqlx::query_as(
            "SELECT id, user_id, username, email FROM auths \
             WHERE user_id = $1 AND deleted_at IS NULL",
        )
        .bind(user_id)
        .fetch_optional(&self.db)
        .await?;
        Ok(row.map(|(id, user_id, username, email)| AuthRow {
            id,
            user_id,
            username,
            email,
        }))
    }
}

#[derive(Clone)]
pub struct UserRepository {
    db: PgPool,
}

impl UserRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    pub async fn find_by_id(&self, id: i64) -> Result<Option<UserRow>, RepoError> {
        use sqlx::Row;

        let Some(row) = sqlx::query(
            "SELECT id, first_name, last_name, profile_pic_url, timezone, \
             profile_privacy_status FROM users \
             WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(id)
        .fetch_optional(&self.db)
        .await?
        else {
            return Ok(None);
        };

        Ok(Some(UserRow {
            id: row.try_get("id")?,
            first_name: row.try_get("first_name")?,
            last_name: row.try_get("last_name")?,
            profile_pic_url: row.try_get("profile_pic_url")?,
            timezone: row.try_get("timezone")?,
            profile_privacy_status: row.try_get("profile_privacy_status")?,
        }))
    }
}
