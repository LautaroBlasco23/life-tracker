//! Visibility rules, ported from `social/service/visibility.go`.

use crate::domains::activity::error::RepoError;

use super::model::FOLLOW_ACCEPTED;
use super::repo::{FollowRepository, UserRepository};

#[derive(Clone)]
pub struct VisibilityService {
    user_repo: UserRepository,
    follow_repo: FollowRepository,
}

impl VisibilityService {
    pub fn new(user_repo: UserRepository, follow_repo: FollowRepository) -> Self {
        Self {
            user_repo,
            follow_repo,
        }
    }

    /// A viewer can see a profile shell and its public content when they are
    /// the owner, the profile is public, or they have an accepted follow. A
    /// missing follow is `Ok(false)`, never an error.
    pub async fn can_view_profile(&self, viewer_id: i64, owner_id: i64) -> Result<bool, RepoError> {
        if viewer_id == owner_id {
            return Ok(true);
        }

        let owner = self.user_repo.find_by_id(owner_id).await?;
        let Some(owner) = owner else {
            return Err(RepoError::NotFound);
        };
        if owner.profile_privacy_status == "public" {
            return Ok(true);
        }

        let follow = self.follow_repo.find_follow(viewer_id, owner_id).await?;
        Ok(follow.is_some_and(|follow| follow.status == FOLLOW_ACCEPTED))
    }

    /// A viewer can see a specific piece of content: own content always,
    /// private content never (for others), otherwise fall back to profile
    /// visibility.
    pub async fn can_view_content(
        &self,
        viewer_id: i64,
        owner_id: i64,
        privacy: &str,
    ) -> Result<bool, RepoError> {
        if viewer_id == owner_id {
            return Ok(true);
        }
        if privacy == "private" {
            return Ok(false);
        }
        self.can_view_profile(viewer_id, owner_id).await
    }
}
