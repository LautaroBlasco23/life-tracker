//! Routine rows and response projection.

use chrono::{DateTime, Utc};

use super::dto::{RoutineActivityItem, RoutineResponse};

#[derive(Debug, Clone, PartialEq)]
pub struct Routine {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub description: String,
    pub privacy_status: String,
    pub day_time: String,
    pub day_frequency: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Routine {
    pub fn to_response(&self, activities: Vec<RoutineActivityItem>) -> RoutineResponse {
        RoutineResponse {
            created_at: self.created_at,
            updated_at: self.updated_at,
            title: self.title.clone(),
            description: self.description.clone(),
            privacy_status: self.privacy_status.clone(),
            day_time: self.day_time.clone(),
            day_frequency: self.day_frequency.clone(),
            activities,
            is_completed_today: false,
            id: self.id,
            user_id: self.user_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineActivity {
    pub routine_id: i64,
    pub activity_id: i64,
    pub position: i32,
}
