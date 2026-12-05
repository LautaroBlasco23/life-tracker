//! Social rows read directly from PostgreSQL plus the local minimal
//! user/auth projections (the auth/user domains are not edited by this port).

use chrono::{DateTime, Utc};

pub const FOLLOW_PENDING: &str = "pending";
pub const FOLLOW_ACCEPTED: &str = "accepted";

pub const SOURCE_ACTIVITY: &str = "activity";
pub const SOURCE_ROUTINE: &str = "routine";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Follow {
    pub follower_id: i64,
    pub followee_id: i64,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub accepted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscription {
    pub id: i64,
    pub subscriber_user_id: i64,
    pub source_user_id: i64,
    pub source_type: String,
    pub source_id: i64,
    pub cloned_id: i64,
    pub created_at: DateTime<Utc>,
}

/// Minimal `users` row. Only the columns social reads are selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserRow {
    pub id: i64,
    pub first_name: String,
    pub last_name: String,
    pub profile_pic_url: Option<String>,
    pub timezone: Option<String>,
    pub profile_privacy_status: String,
}

/// Minimal `auths` row (username lives here after migration 000011).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthRow {
    pub id: i64,
    pub user_id: i64,
    pub username: String,
    pub email: String,
}
