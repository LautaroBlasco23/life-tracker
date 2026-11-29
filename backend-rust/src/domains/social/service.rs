//! Follow, subscription and public-profile services, ported from
//! `backend/internal/domain/social/service`.

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use mongodb::Database;
use sqlx::PgPool;

use crate::domains::activity::error::{DomainError, DomainResult, RepoError};
use crate::domains::activity::model::{Activity, PRIVACY_PRIVATE};
use crate::domains::activity::repo::{ActivityRecordRepository, ActivityRepository};
use crate::domains::activity::streak::window;
use crate::domains::activity::streak::{self, Input as StreakInput};
use crate::domains::activity::time_util::{format_day, owner_tz};
use crate::domains::routine::dto::RoutineActivityItem;
use crate::domains::routine::model::Routine;
use crate::domains::routine::repo::RoutineRepository;

use super::dto::{
    FollowResponse, FollowerItem, PublicActivityCard, PublicProfileResponse, PublicRoutineCard,
    PublicUserCard, SubscribeRequest, SubscriptionResponse,
};
use super::model::{FOLLOW_ACCEPTED, FOLLOW_PENDING, SOURCE_ACTIVITY, SOURCE_ROUTINE, UserRow};
use super::repo::{AuthRepository, FollowRepository, SubscriptionRepository, UserRepository};
use super::visibility::VisibilityService;

// ============================================================================
// Follow service
// ============================================================================

#[derive(Clone)]
pub struct FollowService {
    follow_repo: FollowRepository,
    user_repo: UserRepository,
    auth_repo: AuthRepository,
    visibility: VisibilityService,
}

impl FollowService {
    pub fn new(db: PgPool) -> Self {
        let follow_repo = FollowRepository::new(db.clone());
        let user_repo = UserRepository::new(db.clone());
        let auth_repo = AuthRepository::new(db);
        let visibility = VisibilityService::new(user_repo.clone(), follow_repo.clone());
        Self {
            follow_repo,
            user_repo,
            auth_repo,
            visibility,
        }
    }

    pub async fn follow(
        &self,
        follower_id: i64,
        target_username: &str,
    ) -> DomainResult<FollowResponse> {
        let target_auth = self
            .auth_repo
            .find_by_username(target_username)
            .await
            .map_err(|_| DomainError::new("failed to find user"))?;
        let target_auth = target_auth.ok_or_else(|| DomainError::new("user not found"))?;

        let target = self
            .user_repo
            .find_by_id(target_auth.user_id)
            .await
            .map_err(|_| DomainError::new("failed to find user"))?
            .ok_or_else(|| DomainError::new("user not found"))?;

        if follower_id == target.id {
            return Err(DomainError::new("cannot follow yourself"));
        }

        let existing = self
            .follow_repo
            .find_follow(follower_id, target.id)
            .await
            .map_err(|_| DomainError::new("failed to find follow"))?;
        if let Some(existing) = existing {
            return Ok(FollowResponse {
                status: existing.status,
            });
        }

        let status = if target.profile_privacy_status == PRIVACY_PRIVATE {
            FOLLOW_PENDING
        } else {
            FOLLOW_ACCEPTED
        };
        let now = Utc::now();
        let follow = super::model::Follow {
            follower_id,
            followee_id: target.id,
            status: status.to_string(),
            created_at: now,
            accepted_at: (status == FOLLOW_ACCEPTED).then_some(now),
        };
        self.follow_repo
            .create(&follow)
            .await
            .map_err(|_| DomainError::new("failed to create follow"))?;

        Ok(FollowResponse {
            status: status.to_string(),
        })
    }

    pub async fn unfollow(&self, follower_id: i64, target_username: &str) -> DomainResult<()> {
        let target_auth = self
            .auth_repo
            .find_by_username(target_username)
            .await
            .map_err(|_| DomainError::new("user not found"))?
            .ok_or_else(|| DomainError::new("user not found"))?;

        self.follow_repo
            .delete(follower_id, target_auth.user_id)
            .await
            .map_err(|err| match err {
                RepoError::NotFound => DomainError::new("not following this user"),
                _ => DomainError::new("failed to delete follow"),
            })
    }

    pub async fn get_pending_requests(&self, followee_id: i64) -> DomainResult<Vec<FollowerItem>> {
        let follows = self
            .follow_repo
            .find_pending_for_followee(followee_id)
            .await
            .map_err(|_| DomainError::new("failed to fetch pending requests"))?;

        let mut items = Vec::with_capacity(follows.len());
        for follow in follows {
            let Ok(Some(user)) = self.user_repo.find_by_id(follow.follower_id).await else {
                continue;
            };
            items.push(self.to_follower_item(&user).await);
        }
        Ok(items)
    }

    pub async fn accept_follow(&self, followee_id: i64, follower_id: i64) -> DomainResult<()> {
        let existing = self
            .follow_repo
            .find_follow(follower_id, followee_id)
            .await
            .map_err(|_| DomainError::new("failed to fetch follow request"))?;
        if existing.is_none() {
            return Err(DomainError::new("follow request not found"));
        }

        self.follow_repo
            .update_status(follower_id, followee_id, FOLLOW_ACCEPTED, Some(Utc::now()))
            .await
            .map_err(|_| DomainError::new("failed to update follow request"))
    }

    pub async fn reject_follow(&self, followee_id: i64, follower_id: i64) -> DomainResult<()> {
        self.follow_repo
            .delete(follower_id, followee_id)
            .await
            .map_err(|err| match err {
                RepoError::NotFound => DomainError::new("follow request not found"),
                _ => DomainError::new("failed to delete follow request"),
            })
    }

    pub async fn get_followers(
        &self,
        viewer_id: i64,
        target_username: &str,
        limit: i64,
        offset: i64,
    ) -> DomainResult<(Vec<FollowerItem>, i64)> {
        let target_auth = self
            .auth_repo
            .find_by_username(target_username)
            .await
            .map_err(|_| DomainError::new("user not found"))?
            .ok_or_else(|| DomainError::new("user not found"))?;

        match self
            .visibility
            .can_view_profile(viewer_id, target_auth.user_id)
            .await
        {
            Ok(true) => {}
            _ => return Err(DomainError::new("access denied")),
        }

        let (follows, total) = self
            .follow_repo
            .find_followers(target_auth.user_id, limit, offset)
            .await
            .map_err(|_| DomainError::new("failed to fetch followers"))?;

        let mut items = Vec::with_capacity(follows.len());
        for follow in follows {
            let Ok(Some(user)) = self.user_repo.find_by_id(follow.follower_id).await else {
                continue;
            };
            items.push(self.to_follower_item(&user).await);
        }
        Ok((items, total))
    }

    pub async fn get_following(
        &self,
        viewer_id: i64,
        target_username: &str,
        limit: i64,
        offset: i64,
    ) -> DomainResult<(Vec<FollowerItem>, i64)> {
        let target_auth = self
            .auth_repo
            .find_by_username(target_username)
            .await
            .map_err(|_| DomainError::new("user not found"))?
            .ok_or_else(|| DomainError::new("user not found"))?;

        match self
            .visibility
            .can_view_profile(viewer_id, target_auth.user_id)
            .await
        {
            Ok(true) => {}
            _ => return Err(DomainError::new("access denied")),
        }

        let (follows, total) = self
            .follow_repo
            .find_following(target_auth.user_id, limit, offset)
            .await
            .map_err(|_| DomainError::new("failed to fetch following"))?;

        let mut items = Vec::with_capacity(follows.len());
        for follow in follows {
            let Ok(Some(user)) = self.user_repo.find_by_id(follow.followee_id).await else {
                continue;
            };
            items.push(self.to_follower_item(&user).await);
        }
        Ok((items, total))
    }

    async fn to_follower_item(&self, user: &UserRow) -> FollowerItem {
        let username = match self.auth_repo.find_by_user_id(user.id).await {
            Ok(Some(auth)) => auth.username,
            _ => String::new(),
        };
        FollowerItem {
            user_id: user.id,
            first_name: user.first_name.clone(),
            last_name: user.last_name.clone(),
            username,
        }
    }
}

// ============================================================================
// Subscription service
// ============================================================================

#[derive(Clone)]
pub struct SubscriptionService {
    db: PgPool,
    sub_repo: SubscriptionRepository,
    activity_repo: ActivityRepository,
    routine_repo: RoutineRepository,
    visibility: VisibilityService,
}

impl SubscriptionService {
    pub fn new(db: PgPool) -> Self {
        let follow_repo = FollowRepository::new(db.clone());
        let user_repo = UserRepository::new(db.clone());
        let visibility = VisibilityService::new(user_repo, follow_repo);
        Self {
            sub_repo: SubscriptionRepository::new(db.clone()),
            activity_repo: ActivityRepository::new(db.clone()),
            routine_repo: RoutineRepository::new(db.clone()),
            visibility,
            db,
        }
    }

    pub async fn subscribe(
        &self,
        subscriber_id: i64,
        req: &SubscribeRequest,
    ) -> DomainResult<SubscriptionResponse> {
        match req.source_type.as_str() {
            SOURCE_ACTIVITY => {
                self.subscribe_to_activity(subscriber_id, req.source_id)
                    .await
            }
            SOURCE_ROUTINE => {
                self.subscribe_to_routine(subscriber_id, req.source_id)
                    .await
            }
            _ => Err(DomainError::new("invalid source type")),
        }
    }

    async fn subscribe_to_activity(
        &self,
        subscriber_id: i64,
        source_id: i64,
    ) -> DomainResult<SubscriptionResponse> {
        let source = self
            .activity_repo
            .find_by_id_any(source_id)
            .await
            .map_err(|_| DomainError::new("activity not found"))?;

        match self
            .visibility
            .can_view_content(subscriber_id, source.user_id, &source.privacy_status)
            .await
        {
            Ok(true) => {}
            _ => return Err(DomainError::new("access denied")),
        }

        if let Some(existing) = self
            .sub_repo
            .find_existing(subscriber_id, SOURCE_ACTIVITY, source_id)
            .await
            .map_err(|_| DomainError::new("failed to subscribe"))?
        {
            return Ok(to_subscription_response(&existing));
        }

        let mut tx = self
            .db
            .begin()
            .await
            .map_err(|_| DomainError::new("failed to subscribe"))?;
        let cloned_id =
            SubscriptionRepository::clone_activity_in_tx(&mut tx, subscriber_id, &source)
                .await
                .map_err(|_| DomainError::new("failed to subscribe"))?;
        let subscription = SubscriptionRepository::create_in_tx(
            &mut tx,
            subscriber_id,
            source.user_id,
            SOURCE_ACTIVITY,
            source.id,
            cloned_id,
        )
        .await
        .map_err(|_| DomainError::new("failed to subscribe"))?;
        tx.commit()
            .await
            .map_err(|_| DomainError::new("failed to subscribe"))?;

        Ok(to_subscription_response(&subscription))
    }

    async fn subscribe_to_routine(
        &self,
        subscriber_id: i64,
        source_id: i64,
    ) -> DomainResult<SubscriptionResponse> {
        let source = self
            .routine_repo
            .find_by_id_public(source_id)
            .await
            .map_err(|_| DomainError::new("routine not found"))?;

        match self
            .visibility
            .can_view_content(subscriber_id, source.user_id, &source.privacy_status)
            .await
        {
            Ok(true) => {}
            _ => return Err(DomainError::new("access denied")),
        }

        if let Some(existing) = self
            .sub_repo
            .find_existing(subscriber_id, SOURCE_ROUTINE, source_id)
            .await
            .map_err(|_| DomainError::new("failed to subscribe"))?
        {
            return Ok(to_subscription_response(&existing));
        }

        let source_activities = self
            .routine_repo
            .get_activities(source_id)
            .await
            .unwrap_or_default();
        let activity_ids: Vec<i64> = source_activities
            .iter()
            .map(|item| item.activity_id)
            .collect();
        let source_acts = self
            .activity_repo
            .find_by_ids(&activity_ids)
            .await
            .unwrap_or_default();
        let activity_map: HashMap<i64, Activity> = source_acts
            .into_iter()
            .map(|activity| (activity.id, activity))
            .collect();

        let mut tx = self
            .db
            .begin()
            .await
            .map_err(|_| DomainError::new("failed to subscribe"))?;
        let cloned_routine_id =
            SubscriptionRepository::clone_routine_in_tx(&mut tx, subscriber_id, &source)
                .await
                .map_err(|_| DomainError::new("failed to subscribe"))?;

        for (position, item) in source_activities.iter().enumerate() {
            let Some(source_activity) = activity_map.get(&item.activity_id) else {
                continue;
            };
            let cloned_activity_id = SubscriptionRepository::clone_activity_in_tx(
                &mut tx,
                subscriber_id,
                source_activity,
            )
            .await
            .map_err(|_| DomainError::new("failed to subscribe"))?;
            SubscriptionRepository::add_routine_activity_in_tx(
                &mut tx,
                cloned_routine_id,
                cloned_activity_id,
                position as i32,
            )
            .await
            .map_err(|_| DomainError::new("failed to subscribe"))?;
        }

        let subscription = SubscriptionRepository::create_in_tx(
            &mut tx,
            subscriber_id,
            source.user_id,
            SOURCE_ROUTINE,
            source.id,
            cloned_routine_id,
        )
        .await
        .map_err(|_| DomainError::new("failed to subscribe"))?;
        tx.commit()
            .await
            .map_err(|_| DomainError::new("failed to subscribe"))?;

        Ok(to_subscription_response(&subscription))
    }

    pub async fn get_my_subscriptions(
        &self,
        subscriber_id: i64,
    ) -> DomainResult<Vec<SubscriptionResponse>> {
        let subs = self
            .sub_repo
            .find_by_subscriber(subscriber_id)
            .await
            .map_err(|_| DomainError::new("failed to fetch subscriptions"))?;
        Ok(subs.iter().map(to_subscription_response).collect())
    }

    pub async fn unsubscribe(&self, subscriber_id: i64, subscription_id: i64) -> DomainResult<()> {
        self.sub_repo
            .delete(subscription_id, subscriber_id)
            .await
            .map_err(|_| DomainError::new("failed to delete subscription"))
    }
}

fn to_subscription_response(subscription: &super::model::Subscription) -> SubscriptionResponse {
    SubscriptionResponse {
        source_type: subscription.source_type.clone(),
        source_id: subscription.source_id,
        cloned_id: subscription.cloned_id,
        id: subscription.id,
    }
}

// ============================================================================
// Public profile service
// ============================================================================

#[derive(Clone)]
pub struct ProfileService {
    user_repo: UserRepository,
    auth_repo: AuthRepository,
    follow_repo: FollowRepository,
    sub_repo: SubscriptionRepository,
    routine_repo: RoutineRepository,
    activity_repo: ActivityRepository,
    record_repo: ActivityRecordRepository,
    visibility: VisibilityService,
}

impl ProfileService {
    pub fn new(db: PgPool, mongo: &Database) -> Self {
        let follow_repo = FollowRepository::new(db.clone());
        let user_repo = UserRepository::new(db.clone());
        let auth_repo = AuthRepository::new(db.clone());
        let visibility = VisibilityService::new(user_repo.clone(), follow_repo.clone());
        Self {
            user_repo,
            auth_repo,
            follow_repo,
            sub_repo: SubscriptionRepository::new(db.clone()),
            routine_repo: RoutineRepository::new(db.clone()),
            activity_repo: ActivityRepository::new(db.clone()),
            record_repo: ActivityRecordRepository::new(mongo),
            visibility,
        }
    }

    pub async fn get_public_profile(
        &self,
        viewer_id: i64,
        username: &str,
    ) -> DomainResult<PublicProfileResponse> {
        let (target, mut card, can_view) = self.resolve_profile_target(viewer_id, username).await?;
        self.decorate_follow_status(viewer_id, &target, &mut card)
            .await?;

        let followers_count = self
            .follow_repo
            .count_followers(target.id)
            .await
            .map_err(|_| DomainError::new("failed to count followers"))?;
        let following_count = self
            .follow_repo
            .count_following(target.id)
            .await
            .map_err(|_| DomainError::new("failed to count following"))?;

        let mut response = PublicProfileResponse {
            card,
            followers_count,
            following_count,
            public_routines_count: 0,
            public_activities_count: 0,
            can_view_content: false,
            routines: Vec::new(),
            activities: Vec::new(),
        };
        if !can_view {
            return Ok(response);
        }
        response.can_view_content = true;

        let owner_tz = owner_tz(&target.timezone);
        let subscribed = self.viewer_subscription_map(viewer_id, target.id).await;

        let (routines, routine_items, standalone, daily) =
            self.profile_content(&target, owner_tz).await?;

        response.public_routines_count = routines.len() as i64;
        response.public_activities_count = standalone.len() as i64;
        response.routines =
            build_routine_cards(&routines, &routine_items, &daily, owner_tz, &subscribed);
        response.activities = build_activity_cards(&standalone, &daily, owner_tz, &subscribed);
        Ok(response)
    }

    async fn resolve_profile_target(
        &self,
        viewer_id: i64,
        username: &str,
    ) -> DomainResult<(UserRow, PublicUserCard, bool)> {
        let target_auth = self
            .auth_repo
            .find_by_username(username)
            .await
            .map_err(|_| DomainError::new("failed to find user"))?
            .ok_or_else(|| DomainError::new("user not found"))?;

        let target = self
            .user_repo
            .find_by_id(target_auth.user_id)
            .await
            .map_err(|_| DomainError::new("user not found"))?
            .ok_or_else(|| DomainError::new("user not found"))?;

        let can_view = self
            .visibility
            .can_view_profile(viewer_id, target.id)
            .await
            .map_err(|_| DomainError::new("failed to check profile visibility"))?;

        let card = PublicUserCard {
            profile_pic_url: target.profile_pic_url.clone(),
            username: target_auth.username,
            first_name: target.first_name.clone(),
            last_name: target.last_name.clone(),
            profile_privacy_status: target.profile_privacy_status.clone(),
            follow_status: String::new(),
            id: target.id,
            is_following: false,
        };
        Ok((target, card, can_view))
    }

    async fn decorate_follow_status(
        &self,
        viewer_id: i64,
        target: &UserRow,
        card: &mut PublicUserCard,
    ) -> DomainResult<()> {
        if viewer_id == target.id {
            return Ok(());
        }
        let existing = self
            .follow_repo
            .find_follow(viewer_id, target.id)
            .await
            .map_err(|_| DomainError::new("failed to load follow status"))?;
        if let Some(follow) = existing {
            card.is_following = follow.status == FOLLOW_ACCEPTED;
            card.follow_status = follow.status;
        }
        Ok(())
    }

    async fn viewer_subscription_map(&self, viewer_id: i64, target_id: i64) -> HashSet<String> {
        let mut subscribed = HashSet::new();
        if viewer_id == target_id {
            return subscribed;
        }
        let Ok(subs) = self.sub_repo.find_by_subscriber(viewer_id).await else {
            return subscribed;
        };
        for subscription in subs {
            subscribed.insert(source_key(
                &subscription.source_type,
                subscription.source_id,
            ));
        }
        subscribed
    }

    async fn profile_content(
        &self,
        target: &UserRow,
        owner_tz: chrono_tz::Tz,
    ) -> DomainResult<(
        Vec<Routine>,
        HashMap<i64, Vec<RoutineActivityItem>>,
        Vec<Activity>,
        HashMap<i64, HashMap<String, i32>>,
    )> {
        let routines = self
            .routine_repo
            .find_public_by_user_id(target.id)
            .await
            .map_err(|_| DomainError::new("failed to fetch routines"))?;

        let mut routine_activity_ids: HashSet<i64> = HashSet::new();
        let mut routine_activity_items: HashMap<i64, Vec<RoutineActivityItem>> = HashMap::new();
        for routine in &routines {
            let items = self.fetch_routine_activities(routine.id).await;
            for item in &items {
                routine_activity_ids.insert(item.activity_id);
            }
            routine_activity_items.insert(routine.id, items);
        }

        let public_activities = self
            .activity_repo
            .find_public_by_user_id(target.id)
            .await
            .map_err(|_| DomainError::new("failed to fetch activities"))?;
        let standalone: Vec<Activity> = public_activities
            .into_iter()
            .filter(|activity| !routine_activity_ids.contains(&activity.id))
            .collect();

        let mut all_ids: Vec<i64> = routine_activity_ids.into_iter().collect();
        all_ids.extend(standalone.iter().map(|activity| activity.id));

        let mut daily: HashMap<i64, HashMap<String, i32>> = HashMap::new();
        if !all_ids.is_empty() {
            let (from, to) = window(owner_tz, streak::DEFAULT_WINDOW_DAYS);
            daily = self
                .record_repo
                .get_daily_counts(target.id, &all_ids, from, to, owner_tz)
                .await
                .unwrap_or_else(|_| HashMap::new());
        }

        Ok((routines, routine_activity_items, standalone, daily))
    }

    async fn fetch_routine_activities(&self, routine_id: i64) -> Vec<RoutineActivityItem> {
        let items = match self.routine_repo.get_activities(routine_id).await {
            Ok(items) if !items.is_empty() => items,
            _ => return Vec::new(),
        };

        let ids: Vec<i64> = items.iter().map(|item| item.activity_id).collect();
        let activities = self
            .activity_repo
            .find_by_ids(&ids)
            .await
            .unwrap_or_default();
        let activity_map: HashMap<i64, Activity> = activities
            .into_iter()
            .map(|activity| (activity.id, activity))
            .collect();

        items
            .iter()
            .map(|item| {
                let activity = activity_map.get(&item.activity_id);
                RoutineActivityItem {
                    activity_id: item.activity_id,
                    activity_title: activity.map(|a| a.title.clone()).unwrap_or_default(),
                    description: activity.map(|a| a.description.clone()).unwrap_or_default(),
                    frequency: activity.map(|a| a.frequency.clone()).unwrap_or_default(),
                    day_frequency: activity
                        .map(|a| a.day_frequency.clone())
                        .unwrap_or_default(),
                    day_time: activity.map(|a| a.day_time.clone()).unwrap_or_default(),
                    privacy_status: activity
                        .map(|a| a.privacy_status.clone())
                        .unwrap_or_default(),
                    completion_amount: activity.map(|a| a.completion_amount).unwrap_or(0),
                    position: item.position,
                    today_completions: 0,
                    scheduled_today: false,
                }
            })
            .collect()
    }
}

fn build_routine_cards(
    routines: &[Routine],
    routine_items: &HashMap<i64, Vec<RoutineActivityItem>>,
    daily: &HashMap<i64, HashMap<String, i32>>,
    owner_tz: chrono_tz::Tz,
    subscribed: &HashSet<String>,
) -> Vec<PublicRoutineCard> {
    let mut cards = Vec::with_capacity(routines.len());
    for routine in routines {
        let items = routine_items.get(&routine.id).cloned().unwrap_or_default();
        let inputs: Vec<StreakInput> = items
            .iter()
            .map(|item| StreakInput {
                activity_id: item.activity_id,
                frequency: item.frequency.clone(),
                day_frequency: streak::parse_day_frequency(&item.day_frequency),
                completion_amount: item.completion_amount,
            })
            .collect();
        let streak = streak::compute(daily, &inputs, owner_tz, streak::DEFAULT_WINDOW_DAYS);
        cards.push(PublicRoutineCard {
            id: routine.id,
            title: routine.title.clone(),
            description: routine.description.clone(),
            streak: Some(streak),
            activities: items,
            subscribed: subscribed.contains(&source_key(SOURCE_ROUTINE, routine.id)),
        });
    }
    cards
}

fn build_activity_cards(
    standalone: &[Activity],
    daily: &HashMap<i64, HashMap<String, i32>>,
    owner_tz: chrono_tz::Tz,
    subscribed: &HashSet<String>,
) -> Vec<PublicActivityCard> {
    let mut cards = Vec::with_capacity(standalone.len());
    for activity in standalone {
        let streak = streak::compute(
            daily,
            &[StreakInput {
                activity_id: activity.id,
                frequency: activity.frequency.clone(),
                day_frequency: streak::parse_day_frequency(&activity.day_frequency),
                completion_amount: activity.completion_amount,
            }],
            owner_tz,
            streak::DEFAULT_WINDOW_DAYS,
        );
        cards.push(PublicActivityCard {
            id: activity.id,
            title: activity.title.clone(),
            description: activity.description.clone(),
            frequency: activity.frequency.clone(),
            day_frequency: activity.day_frequency.clone(),
            day_time: activity.day_time.clone(),
            completion_amount: activity.completion_amount,
            streak: Some(streak),
            subscribed: subscribed.contains(&source_key(SOURCE_ACTIVITY, activity.id)),
        });
    }
    cards
}

fn source_key(source_type: &str, source_id: i64) -> String {
    format!("{source_type}:{source_id}")
}

/// Exposed for tests: `format_day` is part of the streak bucketing contract
/// used when comparing owner-timezone dates.
pub fn activity_day_key(activity_day: chrono::DateTime<chrono::Utc>, tz: chrono_tz::Tz) -> String {
    format_day(activity_day, tz)
}

/// Exposed for tests: the streak window used by profiles.
pub fn profile_window(
    tz: chrono_tz::Tz,
) -> (chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>) {
    window(tz, streak::DEFAULT_WINDOW_DAYS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_keys_match_go_format() {
        assert_eq!(source_key("activity", 7), "activity:7");
        assert_eq!(source_key("routine", 3), "routine:3");
    }

    #[test]
    fn subscription_response_uses_go_field_names() {
        let subscription = super::super::model::Subscription {
            id: 1,
            subscriber_user_id: 2,
            source_user_id: 3,
            source_type: "activity".into(),
            source_id: 4,
            cloned_id: 5,
            created_at: Utc::now(),
        };
        let json = serde_json::to_value(to_subscription_response(&subscription)).unwrap();
        assert_eq!(json["sourceType"], "activity");
        assert_eq!(json["sourceId"], 4);
        assert_eq!(json["clonedId"], 5);
        assert_eq!(json["id"], 1);
    }

    #[test]
    fn build_cards_marks_subscriptions() {
        let mut subscribed = HashSet::new();
        subscribed.insert("activity:7".to_string());
        let activity = Activity {
            id: 7,
            user_id: 1,
            title: "Run".into(),
            description: "D".into(),
            frequency: "daily".into(),
            day_frequency: String::new(),
            day_time: "morning".into(),
            privacy_status: "public".into(),
            completion_amount: 1,
            is_active: true,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        let cards = build_activity_cards(
            &[activity],
            &HashMap::new(),
            chrono_tz::Tz::UTC,
            &subscribed,
        );
        assert!(cards[0].subscribed);
        assert!(cards[0].streak.is_some());
    }

    #[test]
    fn expected_types_are_used() {
        let _: Option<Routine> = None;
    }
}
