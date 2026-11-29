//! JWT secret resolution, mirroring `backend/internal/infrastructure/secrets`.
//!
//! Precedence: an explicit non-placeholder `JWT_SECRET` from the environment
//! wins everywhere; otherwise AWS Secrets Manager is queried. A failed lookup
//! is fatal only when `ENVIRONMENT=prod` (the Go code's spelling), otherwise
//! it falls back to the environment value with a warning.

use anyhow::{Context, Result, anyhow, bail};
use aws_sdk_secretsmanager::Client as SecretsClient;
use tracing::warn;

use crate::config::{Config, DEFAULT_JWT_SECRET};
use crate::infrastructure::aws::load_aws_config;

/// Resolve the effective JWT secret for the server.
pub async fn load_jwt_secret(cfg: &Config) -> Result<String> {
    if !cfg.jwt_secret.is_empty() && cfg.jwt_secret != DEFAULT_JWT_SECRET {
        return Ok(cfg.jwt_secret.clone());
    }

    let sdk = load_aws_config(cfg).await;
    let client = SecretsClient::new(&sdk);

    let output = client
        .get_secret_value()
        .secret_id(&cfg.secrets_jwt_name)
        .send()
        .await;

    match output {
        Ok(out) => match out.secret_string() {
            Some(secret) if !secret.is_empty() => Ok(secret.to_string()),
            _ => {
                if cfg.environment == "prod" {
                    bail!("JWT secret from Secrets Manager is empty");
                }
                warn!("JWT secret from Secrets Manager is empty, falling back to env");
                Ok(cfg.jwt_secret.clone())
            }
        },
        Err(err) => {
            if cfg.environment == "prod" {
                return Err(anyhow!(err))
                    .context("failed to fetch JWT secret from Secrets Manager");
            }
            warn!(
                error = %err,
                "failed to fetch JWT secret from Secrets Manager, falling back to env"
            );
            Ok(cfg.jwt_secret.clone())
        }
    }
}

/// Pure precedence helper used by tests and by callers that already have the
/// Secrets Manager value.
pub fn resolve_jwt_secret(
    environment: &str,
    env_secret: &str,
    secret_manager_value: Option<&str>,
) -> Result<String> {
    if !env_secret.is_empty() && env_secret != DEFAULT_JWT_SECRET {
        return Ok(env_secret.to_string());
    }

    match secret_manager_value {
        Some(secret) if !secret.is_empty() => Ok(secret.to_string()),
        _ => {
            if environment == "prod" {
                bail!("JWT secret from Secrets Manager is empty");
            }
            Ok(env_secret.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_secret_wins() {
        assert_eq!(
            resolve_jwt_secret("prod", "real-env-secret", Some("from-aws")).unwrap(),
            "real-env-secret"
        );
    }

    #[test]
    fn aws_value_used_when_env_missing_or_placeholder() {
        assert_eq!(
            resolve_jwt_secret("prod", "", Some("from-aws")).unwrap(),
            "from-aws"
        );
        assert_eq!(
            resolve_jwt_secret("dev", DEFAULT_JWT_SECRET, Some("from-aws")).unwrap(),
            "from-aws"
        );
    }

    #[test]
    fn dev_falls_back_to_placeholder_when_lookup_missing() {
        assert_eq!(
            resolve_jwt_secret("dev", "dev-value", None).unwrap(),
            "dev-value"
        );
        assert_eq!(
            resolve_jwt_secret("dev", DEFAULT_JWT_SECRET, None).unwrap(),
            DEFAULT_JWT_SECRET
        );
    }

    #[test]
    fn prod_rejects_empty_aws_value() {
        assert!(resolve_jwt_secret("prod", "", None).is_err());
        assert!(resolve_jwt_secret("prod", "", Some("")).is_err());
    }
}
