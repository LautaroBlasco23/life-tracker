//! Shared AWS SDK configuration, mirroring `backend/internal/aws/aws.go`.
//!
//! Local dev (floci / the AWS emulator) injects static `test` credentials when
//! the environment does not provide any; real deployments always provide
//! credentials through the standard AWS chain, but the Go backend's behavior
//! of defaulting to `test` is preserved for parity.

use aws_config::{BehaviorVersion, Region, SdkConfig};
use aws_credential_types::Credentials;
use aws_sdk_s3::config::Builder as S3ConfigBuilder;

use crate::config::Config;

/// Build the process-wide AWS SDK config used by S3 and Secrets Manager.
pub async fn load_aws_config(cfg: &Config) -> SdkConfig {
    let region = if cfg.aws_region.is_empty() {
        "us-east-1".to_string()
    } else {
        cfg.aws_region.clone()
    };

    let access_key = std::env::var("AWS_ACCESS_KEY_ID")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "test".to_string());
    let secret_key = std::env::var("AWS_SECRET_ACCESS_KEY")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "test".to_string());

    let mut loader = aws_config::defaults(BehaviorVersion::latest())
        .region(Region::new(region))
        .credentials_provider(Credentials::new(
            access_key,
            secret_key,
            None,
            None,
            "life-tracker-static",
        ));

    if !cfg.aws_endpoint_url.is_empty() {
        loader = loader.endpoint_url(cfg.aws_endpoint_url.clone());
    }

    loader.load().await
}

/// Build an S3 client with path-style addressing (required by floci and
/// LocalStack) from the shared SDK config.
pub fn s3_client(sdk_config: &SdkConfig) -> aws_sdk_s3::Client {
    let config = S3ConfigBuilder::from(sdk_config)
        .force_path_style(true)
        .build();
    aws_sdk_s3::Client::from_conf(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn builds_config_with_region_and_local_endpoint() {
        let cfg = Config {
            aws_region: "eu-west-1".to_string(),
            aws_endpoint_url: "http://127.0.0.1:9297".to_string(),
            ..Config::default()
        };
        let sdk = load_aws_config(&cfg).await;
        assert_eq!(sdk.region().map(|r| r.as_ref()), Some("eu-west-1"));
    }
}
