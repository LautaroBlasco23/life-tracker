//! S3-backed image storage, mirroring
//! `backend/internal/infrastructure/imagestore`.
//!
//! Keys, validation rules, content types and public URL construction match the
//! Go implementation exactly:
//!
//! * avatars: `users/{userId}/avatar`
//! * note images: `notes/{userId}/{uuidv4}{ext}`
//! * allowed extensions: `.jpg`, `.jpeg`, `.png`, `.webp`
//! * maximum size: 10 MB
//! * public URL: `{S3_PUBLIC_URL}/{bucket}/{key}`
//!
//! When `AWS_ENDPOINT_URL` is set (local emulator lane) the client uses
//! path-style addressing and can lazily (re)provision the bucket, including
//! disabling Block Public Access before attaching the public-read policy.

use std::path::Path;

use aws_sdk_s3::Client;
use aws_sdk_s3::error::ProvideErrorMetadata;
use aws_sdk_s3::operation::create_bucket::CreateBucketError;
use aws_sdk_s3::operation::head_bucket::HeadBucketError;
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::types::PublicAccessBlockConfiguration;
use tracing::warn;
use uuid::Uuid;

use crate::config::Config;
use crate::infrastructure::aws::{load_aws_config, s3_client};

/// Maximum accepted image size (10 MB).
pub const MAX_IMAGE_SIZE: usize = 10 * 1024 * 1024;

/// Errors returned by the image store.
#[derive(Debug, thiserror::Error)]
pub enum ImageStoreError {
    #[error("{0}")]
    Validation(&'static str),
    #[error("failed to check image bucket {bucket:?}: {message}")]
    BucketCheck { bucket: String, message: String },
    #[error("failed to create image bucket {bucket:?}: {message}")]
    BucketCreate { bucket: String, message: String },
    #[error("failed to provision image bucket {bucket:?}: {message}")]
    BucketProvision { bucket: String, message: String },
    #[error("failed to upload image to S3: {0}")]
    Upload(String),
    #[error("failed to delete image from S3: {0}")]
    Delete(String),
}

/// S3 image store. Cloneable? The AWS client is cheap to clone, but the store
/// is placed behind `Arc` in [`crate::server::AppState`].
pub struct ImageStore {
    client: Client,
    bucket: String,
    base_url: String,
    /// True only for the local emulator lane (`AWS_ENDPOINT_URL` set).
    provisioning: bool,
}

impl std::fmt::Debug for ImageStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageStore")
            .field("bucket", &self.bucket)
            .field("base_url", &self.base_url)
            .field("provisioning", &self.provisioning)
            .finish_non_exhaustive()
    }
}

impl ImageStore {
    /// Build the store from configuration. Loads the shared AWS SDK config and
    /// creates a path-style S3 client.
    pub async fn new(cfg: &Config) -> Result<Self, ImageStoreError> {
        let sdk = load_aws_config(cfg).await;
        let client = s3_client(&sdk);
        Ok(Self {
            client,
            bucket: cfg.s3_bucket.clone(),
            base_url: cfg.s3_public_url.trim_end_matches('/').to_string(),
            provisioning: !cfg.aws_endpoint_url.is_empty(),
        })
    }

    /// Build from an existing client. Useful for tests with a fake S3
    /// endpoint.
    pub fn from_client(
        client: Client,
        bucket: impl Into<String>,
        base_url: impl Into<String>,
        provisioning: bool,
    ) -> Self {
        Self {
            client,
            bucket: bucket.into(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
            provisioning,
        }
    }

    pub fn bucket(&self) -> &str {
        &self.bucket
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn is_provisioning(&self) -> bool {
        self.provisioning
    }

    /// Provision the image bucket in the local emulator lane: create it when
    /// missing, disable Block Public Access, attach the public-read GetObject
    /// policy. No-op when the bucket already exists.
    ///
    /// Only call this when `AWS_ENDPOINT_URL` is set; against real AWS the
    /// bucket and policy are managed outside the application.
    pub async fn ensure_bucket(&self) -> Result<(), ImageStoreError> {
        match self.client.head_bucket().bucket(&self.bucket).send().await {
            Ok(_) => return Ok(()),
            Err(err) => {
                let not_found =
                    matches!(err.as_service_error(), Some(HeadBucketError::NotFound(_)))
                        || err
                            .raw_response()
                            .map(|r| r.status().as_u16() == 404)
                            .unwrap_or(false);
                if !not_found {
                    return Err(ImageStoreError::BucketCheck {
                        bucket: self.bucket.clone(),
                        message: err.to_string(),
                    });
                }
            }
        }

        if let Err(err) = self
            .client
            .create_bucket()
            .bucket(&self.bucket)
            .send()
            .await
        {
            let already_exists = match err.as_service_error() {
                Some(CreateBucketError::BucketAlreadyExists(_))
                | Some(CreateBucketError::BucketAlreadyOwnedByYou(_)) => true,
                Some(other) => matches!(
                    other.code(),
                    Some("BucketAlreadyExists" | "BucketAlreadyOwnedByYou")
                ),
                None => false,
            };
            if !already_exists {
                return Err(ImageStoreError::BucketCreate {
                    bucket: self.bucket.clone(),
                    message: err.to_string(),
                });
            }
        }

        // Block Public Access is on for fresh buckets (real S3 semantics) and
        // blocks public bucket policies, so it must be disabled first.
        if let Err(err) = self
            .client
            .put_public_access_block()
            .bucket(&self.bucket)
            .public_access_block_configuration(
                PublicAccessBlockConfiguration::builder()
                    .block_public_acls(false)
                    .ignore_public_acls(false)
                    .block_public_policy(false)
                    .restrict_public_buckets(false)
                    .build(),
            )
            .send()
            .await
        {
            return Err(ImageStoreError::BucketProvision {
                bucket: self.bucket.clone(),
                message: err.to_string(),
            });
        }

        let policy = public_read_policy(&self.bucket);
        if let Err(err) = self
            .client
            .put_bucket_policy()
            .bucket(&self.bucket)
            .policy(policy)
            .send()
            .await
        {
            return Err(ImageStoreError::BucketProvision {
                bucket: self.bucket.clone(),
                message: err.to_string(),
            });
        }

        Ok(())
    }

    /// Upload an avatar. Returns the public URL (Go returns the URL twice;
    /// callers only need one). Overwrites the stable per-user key.
    pub async fn upload_profile_image(
        &self,
        user_id: i64,
        image_data: &[u8],
        filename: &str,
    ) -> Result<String, ImageStoreError> {
        validate_image(image_data, filename)?;
        let key = format!("users/{user_id}/avatar");
        self.put_object(&key, image_data, content_type_for(filename))
            .await?;
        Ok(self.public_url(&key))
    }

    /// Upload a note image under a unique key.
    pub async fn upload_note_image(
        &self,
        user_id: i64,
        image_data: &[u8],
        filename: &str,
    ) -> Result<String, ImageStoreError> {
        validate_image(image_data, filename)?;
        let ext = extension_lower(filename).unwrap_or_default();
        let key = format!("notes/{user_id}/{}{}", Uuid::new_v4(), ext);
        self.put_object(&key, image_data, content_type_for(filename))
            .await?;
        Ok(self.public_url(&key))
    }

    /// Delete an avatar. S3 deletes are idempotent; missing objects and
    /// buckets are treated as success like the Go client's NotFound handling.
    pub async fn delete_image(
        &self,
        _image_id: &str,
        user_id: &str,
    ) -> Result<(), ImageStoreError> {
        let key = format!("users/{user_id}/avatar");
        match self
            .client
            .delete_object()
            .bucket(&self.bucket)
            .key(&key)
            .send()
            .await
        {
            Ok(_) => Ok(()),
            Err(err) => {
                let code = err
                    .as_service_error()
                    .and_then(|e| e.code())
                    .unwrap_or_default();
                if matches!(code, "NotFound" | "NoSuchKey" | "NoSuchBucket") {
                    Ok(())
                } else {
                    Err(ImageStoreError::Delete(err.to_string()))
                }
            }
        }
    }

    /// No-op: kept so call sites mirror the Go `Close` contract.
    pub fn close(&self) {}

    async fn put_object(
        &self,
        key: &str,
        data: &[u8],
        content_type: &str,
    ) -> Result<(), ImageStoreError> {
        match self.send_put(key, data, content_type).await {
            Ok(()) => Ok(()),
            Err(err) => {
                let code = err
                    .as_service_error()
                    .and_then(|e| e.code())
                    .unwrap_or_default();
                // Emulator restart lost the in-memory bucket: re-provision and
                // retry once. Never done against real AWS (provisioning false).
                if self.provisioning && code == "NoSuchBucket" {
                    warn!("image bucket vanished; re-provisioning and retrying upload");
                    self.ensure_bucket().await?;
                    return self
                        .send_put(key, data, content_type)
                        .await
                        .map_err(|e| ImageStoreError::Upload(e.to_string()));
                }
                Err(ImageStoreError::Upload(err.to_string()))
            }
        }
    }

    async fn send_put(
        &self,
        key: &str,
        data: &[u8],
        content_type: &str,
    ) -> Result<
        (),
        Box<aws_sdk_s3::error::SdkError<aws_sdk_s3::operation::put_object::PutObjectError>>,
    > {
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(key)
            .body(ByteStream::from(data.to_vec()))
            .content_type(content_type)
            .send()
            .await
            .map(|_| ())
            .map_err(Box::new)
    }

    fn public_url(&self, key: &str) -> String {
        format!("{}/{}/{}", self.base_url, self.bucket, key)
    }
}

/// Exact public-read policy used by the Go emulator provisioning.
pub fn public_read_policy(bucket: &str) -> String {
    format!(
        "{{\"Version\":\"2012-10-17\",\"Statement\":[{{\"Sid\":\"PublicReadGetObject\",\"Effect\":\"Allow\",\"Principal\":\"*\",\"Action\":\"s3:GetObject\",\"Resource\":\"arn:aws:s3:::{bucket}/*\"}}]}}"
    )
}

/// Validate size and extension exactly like the Go client.
pub fn validate_image(image_data: &[u8], filename: &str) -> Result<(), ImageStoreError> {
    if image_data.len() > MAX_IMAGE_SIZE {
        return Err(ImageStoreError::Validation("file size exceeds 10MB limit"));
    }
    let ext = extension_lower(filename).unwrap_or_default();
    if !matches!(ext.as_str(), ".jpg" | ".jpeg" | ".png" | ".webp") {
        return Err(ImageStoreError::Validation(
            "invalid file type, only JPG, PNG, and WebP are allowed",
        ));
    }
    Ok(())
}

/// Lowercase extension including the dot, like `filepath.Ext` + `ToLower`.
pub fn extension_lower(filename: &str) -> Option<String> {
    let ext = Path::new(filename).extension()?.to_string_lossy();
    Some(format!(".{}", ext.to_ascii_lowercase()))
}

/// Content type mapping, identical to the Go helper.
pub fn content_type_for(filename: &str) -> &'static str {
    match extension_lower(filename).as_deref() {
        Some(".jpg" | ".jpeg") => "image/jpeg",
        Some(".png") => "image/png",
        Some(".webp") => "image/webp",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_handling_matches_go() {
        assert_eq!(extension_lower("Photo.JPG").as_deref(), Some(".jpg"));
        assert_eq!(extension_lower("a.b.PnG").as_deref(), Some(".png"));
        assert_eq!(extension_lower("noext"), None);
    }

    #[test]
    fn validation_matches_go_messages() {
        assert!(validate_image(b"x", "a.png").is_ok());
        assert!(validate_image(b"x", "a.jpeg").is_ok());
        assert!(validate_image(b"x", "a.webp").is_ok());
        assert!(validate_image(b"x", "a.gif").is_err());
        assert!(validate_image(b"x", "a").is_err());

        let oversized = vec![0u8; MAX_IMAGE_SIZE + 1];
        assert!(validate_image(&oversized, "a.png").is_err());
    }

    #[test]
    fn content_types_match_go() {
        assert_eq!(content_type_for("a.jpg"), "image/jpeg");
        assert_eq!(content_type_for("a.JPEG"), "image/jpeg");
        assert_eq!(content_type_for("a.png"), "image/png");
        assert_eq!(content_type_for("a.webp"), "image/webp");
        assert_eq!(content_type_for("a.gif"), "application/octet-stream");
    }

    #[test]
    fn policy_is_public_read() {
        let policy = public_read_policy("images");
        assert!(policy.contains("arn:aws:s3:::images/*"));
        assert!(policy.contains("\"Principal\":\"*\""));
        assert!(policy.contains("\"Action\":\"s3:GetObject\""));
    }

    #[test]
    fn public_url_shape_matches_go() {
        let store = ImageStore::from_client(
            aws_sdk_s3::Client::from_conf(
                aws_sdk_s3::Config::builder()
                    .behavior_version(aws_sdk_s3::config::BehaviorVersion::latest())
                    .region(aws_sdk_s3::config::Region::new("us-east-1"))
                    .credentials_provider(aws_sdk_s3::config::Credentials::new(
                        "t", "s", None, None, "test",
                    ))
                    .build(),
            ),
            "bucket",
            "https://images.test/",
            false,
        );
        assert_eq!(
            store.public_url("users/1/avatar"),
            "https://images.test/bucket/users/1/avatar"
        );
        assert_eq!(store.base_url(), "https://images.test");
    }
}
