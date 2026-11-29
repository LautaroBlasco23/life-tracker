//! User business logic, mirroring
//! `backend/internal/domain/user/service/user_service.go`.

use std::sync::Arc;

use chrono::Utc;
use chrono_tz::Tz;
use sqlx::PgPool;

use crate::domains::auth::repository::{AuthRepository, RepositoryError as AuthRepositoryError};
use crate::domains::auth::service::validate_username_format;
use crate::infrastructure::AppMetrics;
use crate::infrastructure::ImageStore;
use crate::infrastructure::s3::{MAX_IMAGE_SIZE, extension_lower};

use super::model::{PublicUserCard, UpdateUserRequest, UserResponse, UserRow};
use super::repository::{NewUser, RepositoryError, UserRepository, UserUpdate};

/// Name of the social follow status that counts as "following".
const FOLLOW_STATUS_ACCEPTED: &str = "accepted";

/// Go's `time.LoadLocation` accepts the special name `Local` (the server's
/// local zone) in addition to IANA names. `chrono_tz` has no `Local`, so the
/// value is accepted and stored verbatim; only timezone *calculations* fall
/// back to UTC (see `UserRow::timezone_location`).
pub fn is_valid_timezone(value: &str) -> bool {
    value == "Local" || value.parse::<Tz>().is_ok()
}

/// Validate an uploaded avatar exactly like Go's `validateImageFile`.
pub fn validate_image_file(size: usize, filename: &str) -> Result<(), String> {
    if size > MAX_IMAGE_SIZE {
        return Err("file size exceeds 10MB limit".into());
    }
    let ext = extension_lower(filename).unwrap_or_default();
    if !matches!(ext.as_str(), ".jpg" | ".jpeg" | ".png" | ".webp") {
        return Err("invalid file type, only JPG, PNG, and WebP are allowed".into());
    }
    Ok(())
}

/// Go's `extractImageIDFromURL`: last path segment, query string removed.
pub fn extract_image_id_from_url(url: &str) -> String {
    let last = url.rsplit('/').next().unwrap_or_default();
    match last.split_once('?') {
        Some((id, _)) => id.to_string(),
        None => last.to_string(),
    }
}

/// `buildUserUpdates`: translate a request into typed column updates.
pub fn build_user_updates(req: &UpdateUserRequest) -> Vec<UserUpdate> {
    let mut updates = Vec::new();
    if let Some(value) = &req.first_name {
        updates.push(UserUpdate::FirstName(value.clone()));
    }
    if let Some(value) = &req.last_name {
        updates.push(UserUpdate::LastName(value.clone()));
    }
    if let Some(value) = &req.profile_pic_url {
        updates.push(UserUpdate::ProfilePicUrl(Some(value.clone())));
    }
    if let Some(value) = &req.timezone {
        updates.push(UserUpdate::Timezone(Some(value.clone())));
    }
    if let Some(value) = &req.profile_privacy_status {
        updates.push(UserUpdate::ProfilePrivacyStatus(value.clone()));
    }
    updates
}

#[derive(Clone)]
pub struct UserService {
    user_repo: UserRepository,
    auth_repo: AuthRepository,
    images: Arc<ImageStore>,
    metrics: Arc<AppMetrics>,
}

impl UserService {
    pub fn new(pool: PgPool, images: Arc<ImageStore>, metrics: Arc<AppMetrics>) -> Self {
        Self {
            user_repo: UserRepository::new(pool.clone()),
            auth_repo: AuthRepository::new(pool),
            images,
            metrics,
        }
    }

    fn map_user_error(err: RepositoryError) -> String {
        match err {
            RepositoryError::NotFound => "user not found".into(),
            RepositoryError::Database(_) => "failed to fetch user".into(),
        }
    }

    async fn find_user(&self, user_id: i64) -> Result<UserRow, String> {
        self.user_repo
            .find_by_id(user_id)
            .await
            .map_err(Self::map_user_error)
    }

    async fn find_auth(
        &self,
        user_id: i64,
    ) -> Result<crate::domains::auth::model::AuthRow, String> {
        self.auth_repo
            .find_by_user_id(user_id)
            .await
            .map_err(|_| "failed to fetch user auth".to_string())
    }

    pub async fn get_my_profile(&self, user_id: i64, email: &str) -> Result<UserResponse, String> {
        let user = self.find_user(user_id).await?;
        let auth = self.find_auth(user_id).await?;
        Ok(user.to_response(email, &auth.username))
    }

    pub async fn get_user_by_id(&self, user_id: i64) -> Result<UserResponse, String> {
        let user = self.find_user(user_id).await?;
        let auth = self.find_auth(user_id).await?;
        Ok(user.to_response(&auth.email, &auth.username))
    }

    pub async fn get_user_timezone(&self, user_id: i64) -> Result<Tz, String> {
        match self.user_repo.find_by_id(user_id).await {
            Ok(user) => Ok(user.timezone_location()),
            Err(RepositoryError::NotFound) => Ok(Tz::UTC),
            Err(RepositoryError::Database(err)) => Err(err.to_string()),
        }
    }

    /// `current_username` mirrors Gin's context value (the Go middleware never
    /// sets one, so production passes an empty string).
    pub async fn update_profile(
        &self,
        user_id: i64,
        email: &str,
        current_username: &str,
        req: &UpdateUserRequest,
    ) -> Result<UserResponse, String> {
        let user = self.find_user(user_id).await?;

        if let Some(new_username) = &req.username
            && new_username != current_username
        {
            validate_username_format(new_username)?;
            let exists = self
                .auth_repo
                .username_exists(new_username)
                .await
                .map_err(|_| "failed to check username availability".to_string())?;
            if exists {
                return Err("username already taken".into());
            }
            self.auth_repo
                .update_username(user_id, &new_username.to_lowercase())
                .await
                .map_err(|_| "failed to update username".to_string())?;
        }

        let updates = build_user_updates(req);
        if updates.is_empty() && req.username.is_none() {
            return Ok(user.to_response(email, current_username));
        }

        if let Some(timezone) = &req.timezone
            && !is_valid_timezone(timezone)
        {
            return Err("invalid timezone".into());
        }

        if !updates.is_empty() {
            self.user_repo
                .update(user_id, &updates)
                .await
                .map_err(|_| "failed to update user".to_string())?;
        }

        self.fetch_updated_user_response(user_id, email).await
    }

    /// Idempotent: once set, the timestamp is kept.
    pub async fn complete_onboarding(&self, user_id: i64) -> Result<UserResponse, String> {
        let mut user = self.find_user(user_id).await?;

        if user.onboarding_completed_at.is_none() {
            let now = Utc::now();
            self.user_repo
                .update(user_id, &[UserUpdate::OnboardingCompletedAt(now)])
                .await
                .map_err(|_| "failed to update user".to_string())?;
            user.onboarding_completed_at = Some(now);
        }

        let auth = self.find_auth(user_id).await?;
        Ok(user.to_response(&auth.email, &auth.username))
    }

    async fn fetch_updated_user_response(
        &self,
        user_id: i64,
        email: &str,
    ) -> Result<UserResponse, String> {
        let user = self
            .user_repo
            .find_by_id(user_id)
            .await
            .map_err(|_| "failed to fetch updated user".to_string())?;
        let auth = self.find_auth(user_id).await?;
        Ok(user.to_response(email, &auth.username))
    }

    pub async fn get_all_users(&self) -> Result<Vec<PublicUserCard>, String> {
        let users = self
            .user_repo
            .find_all()
            .await
            .map_err(|_| "failed to fetch users".to_string())?;

        let mut cards = Vec::with_capacity(users.len());
        for user in &users {
            let Ok(auth) = self.auth_repo.find_by_user_id(user.id).await else {
                continue; // Skip users without auth
            };
            cards.push(public_card(user, &auth.username));
        }
        Ok(cards)
    }

    pub async fn upload_profile_image(
        &self,
        user_id: i64,
        filename: &str,
        data: &[u8],
    ) -> Result<UserResponse, String> {
        validate_image_file(data.len(), filename)?;

        let user = self
            .user_repo
            .find_by_id(user_id)
            .await
            .map_err(|_| "user not found".to_string())?;

        let old_image_id = user
            .profile_pic_url
            .as_deref()
            .filter(|url| !url.is_empty())
            .map(extract_image_id_from_url)
            .unwrap_or_default();

        let url = self
            .images
            .upload_profile_image(user_id, data, filename)
            .await
            .map_err(|err| format!("failed to upload image: {err}"))?;

        self.user_repo
            .update(
                user_id,
                &[
                    UserUpdate::ProfilePicUrl(Some(url.clone())),
                    UserUpdate::ThumbnailUrl(Some(url)),
                ],
            )
            .await
            .map_err(|_| "failed to update user profile".to_string())?;

        if !old_image_id.is_empty()
            && let Err(err) = self
                .images
                .delete_image(&old_image_id, &user_id.to_string())
                .await
        {
            tracing::warn!(image_id = %old_image_id, error = %err, "failed to delete old profile image");
        }

        self.metrics.record_profile_image_upload();

        let user = self
            .user_repo
            .find_by_id(user_id)
            .await
            .map_err(|err| err.to_string())?;
        let auth = self.find_auth(user_id).await?;
        Ok(user.to_response(&auth.email, &auth.username))
    }

    pub async fn delete_profile_image(&self, user_id: i64) -> Result<(), String> {
        let user = self
            .user_repo
            .find_by_id(user_id)
            .await
            .map_err(|_| "user not found".to_string())?;

        let Some(url) = user
            .profile_pic_url
            .as_deref()
            .filter(|url| !url.is_empty())
        else {
            return Err("no profile image to delete".into());
        };

        let image_id = extract_image_id_from_url(url);
        if !image_id.is_empty() {
            self.images
                .delete_image(&image_id, &user_id.to_string())
                .await
                .map_err(|err| format!("failed to delete image: {err}"))?;
        }

        self.user_repo
            .update(
                user_id,
                &[
                    UserUpdate::ProfilePicUrl(None),
                    UserUpdate::ThumbnailUrl(None),
                ],
            )
            .await
            .map_err(|_| "failed to update user profile".to_string())?;

        self.metrics.record_profile_image_delete();

        Ok(())
    }

    pub async fn get_user_by_username(&self, username: &str) -> Result<UserResponse, String> {
        let auth = match self.auth_repo.find_by_username(username).await {
            Ok(auth) => auth,
            Err(AuthRepositoryError::AuthNotFound) => return Err("user not found".into()),
            Err(_) => return Err("failed to fetch user".into()),
        };

        let user = self.find_user(auth.user_id).await?;
        Ok(user.to_response(&auth.email, &auth.username))
    }

    pub async fn search_users(
        &self,
        viewer_id: i64,
        prefix: &str,
        limit: i64,
    ) -> Result<Vec<PublicUserCard>, String> {
        let limit = if limit <= 0 { 25 } else { limit };
        let auths = self
            .auth_repo
            .search_by_username_prefix(prefix, viewer_id, limit)
            .await
            .map_err(|_| "failed to search users".to_string())?;

        let mut cards = Vec::with_capacity(auths.len());
        for auth in auths {
            let Ok(user) = self.user_repo.find_by_id(auth.user_id).await else {
                continue; // Skip users that can't be found
            };

            let mut card = public_card(&user, &auth.username);

            if viewer_id != 0
                && viewer_id != user.id
                && let Ok(Some(status)) =
                    self.user_repo.find_follow_status(viewer_id, user.id).await
            {
                card.is_following = status == FOLLOW_STATUS_ACCEPTED;
                card.follow_status = status;
            }

            cards.push(card);
        }
        Ok(cards)
    }

    pub async fn username_exists(&self, username: &str) -> Result<bool, String> {
        self.auth_repo
            .username_exists(username)
            .await
            .map_err(|err| err.to_string())
    }

    pub async fn email_exists(&self, email: &str) -> Result<bool, String> {
        self.auth_repo
            .email_exists(email)
            .await
            .map_err(|err| err.to_string())
    }
}

fn public_card(user: &UserRow, username: &str) -> PublicUserCard {
    PublicUserCard {
        profile_pic_url: user.profile_pic_url.clone(),
        username: username.to_string(),
        first_name: user.first_name.clone(),
        last_name: user.last_name.clone(),
        profile_privacy_status: user.profile_privacy_status.clone(),
        follow_status: "none".into(),
        id: user.id,
        is_following: false,
    }
}

/// Kept so repository integration tests can build a row without the service.
pub fn new_user(first_name: &str, last_name: &str) -> NewUser {
    NewUser {
        first_name: first_name.into(),
        last_name: last_name.into(),
        ..NewUser::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timezone_validation_accepts_local_like_go() {
        assert!(is_valid_timezone("UTC"));
        assert!(is_valid_timezone("America/New_York"));
        assert!(is_valid_timezone("Local"));
        assert!(!is_valid_timezone(""));
        assert!(!is_valid_timezone("local"));
        assert!(!is_valid_timezone("Not/AZone"));
    }

    #[test]
    fn image_validation_matches_go_messages() {
        assert!(validate_image_file(1024, "test.jpg").is_ok());
        assert!(validate_image_file(1024, "test.png").is_ok());
        assert!(validate_image_file(1024, "test.webp").is_ok());
        assert!(validate_image_file(1024, "test.jpeg").is_ok());

        assert_eq!(
            validate_image_file(11 * 1024 * 1024, "test.jpg").unwrap_err(),
            "file size exceeds 10MB limit"
        );
        let err = validate_image_file(1024, "test.pdf").unwrap_err();
        assert!(err.contains("invalid file type"));
        let err = validate_image_file(1024, "test.exe").unwrap_err();
        assert!(err.contains("invalid file type"));
    }

    #[test]
    fn image_id_extraction_matches_go() {
        assert_eq!(
            extract_image_id_from_url("https://storage.example.com/images/user123.jpg"),
            "user123.jpg"
        );
        assert_eq!(
            extract_image_id_from_url(
                "https://storage.example.com/images/user123.jpg?token=abc123"
            ),
            "user123.jpg"
        );
        assert_eq!(extract_image_id_from_url(""), "");
        assert_eq!(
            extract_image_id_from_url("https://cdn.example.com/v1/users/profiles/image123.png"),
            "image123.png"
        );
    }

    #[test]
    fn build_updates_matches_go_keys() {
        let req = UpdateUserRequest {
            first_name: Some("John".into()),
            last_name: Some("Doe".into()),
            username: None,
            profile_pic_url: Some("http://example.com/pic.jpg".into()),
            timezone: Some("America/New_York".into()),
            profile_privacy_status: Some("private".into()),
        };
        let updates = build_user_updates(&req);
        assert_eq!(
            updates,
            vec![
                UserUpdate::FirstName("John".into()),
                UserUpdate::LastName("Doe".into()),
                UserUpdate::ProfilePicUrl(Some("http://example.com/pic.jpg".into())),
                UserUpdate::Timezone(Some("America/New_York".into())),
                UserUpdate::ProfilePrivacyStatus("private".into()),
            ]
        );

        assert!(build_user_updates(&UpdateUserRequest::default()).is_empty());
    }

    #[test]
    fn new_user_helper_builds_minimal_row() {
        let user = new_user("A", "B");
        assert_eq!(user.first_name, "A");
        assert_eq!(user.last_name, "B");
        assert!(user.timezone.is_none());
    }
}
