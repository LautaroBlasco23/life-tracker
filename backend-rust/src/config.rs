//! Configuration, mirroring `backend/internal/config/config.go`.
//!
//! Every default, fallback and validation rule intentionally matches the Go
//! implementation so both runtimes can point at the same environment files
//! during the migration. `Config::load` also performs the same local
//! `.env` / `.env.test` discovery walk, but never overrides variables that are
//! already present in the process environment.

use std::collections::HashSet;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use tracing::warn;

/// Internal-only Prometheus port, deliberately not configurable (Go hard-codes
/// it in `cmd/main`).
pub const METRICS_PORT: u16 = 9091;

/// Default request-body ceiling: 32 MB import cap plus multipart overhead.
pub const DEFAULT_MAX_BODY_BYTES: i64 = 40 << 20;

/// Legacy JWT placeholder used by the Go config. It must never reach a
/// running non-test server.
pub const DEFAULT_JWT_SECRET: &str = "default-secret-change-this";

/// Placeholder secrets that are rejected outside the test environment.
const INSECURE_SECRETS: &[&str] = &[
    DEFAULT_JWT_SECRET,
    "your-secret-key-here",
    "dev-secret-change-me",
    "changeme",
    "secret",
];

/// Runtime configuration. Field names and defaults mirror the Go `Config`
/// struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub environment: String,
    pub port: String,
    /// Kept for environment-file compatibility; unused by the Rust runtime.
    pub gin_mode: String,

    // PostgreSQL
    pub db_host: String,
    pub db_port: String,
    pub db_user: String,
    pub db_password: String,
    pub db_name: String,
    pub db_ssl_mode: String,

    // MongoDB
    pub mongo_uri: String,
    pub mongo_database: String,

    // JWT
    pub jwt_secret: String,
    pub jwt_expiry: String,
    pub jwt_refresh_expiry: String,

    // AWS
    pub aws_region: String,
    pub aws_endpoint_url: String,
    pub s3_bucket: String,
    pub s3_public_url: String,
    pub secrets_jwt_name: String,
    pub app_runtime: String,

    pub cors_allowed_origins: String,

    /// Global request-body cap applied by middleware.
    pub max_body_bytes: i64,

    /// Per-IP fixed-window limits for the public auth and account-enumeration
    /// endpoints (`AUTH_RATE_LIMIT`, `ENUM_RATE_LIMIT`).
    pub auth_rate_limit: u32,
    pub enum_rate_limit: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self::from_lookup(|_| None)
    }
}

impl Config {
    /// Load configuration from the process environment, first applying the
    /// same env-file discovery the Go backend uses (`.env`, or `.env.test`
    /// when `ENVIRONMENT=test`). Existing variables always win.
    pub fn load() -> Self {
        // Go initializes the rate-limit globals at package init, before
        // Config.Load loads dotenv, so `.env` values never affect them.
        // Preserve that behavior by reading them from the process environment
        // before any env file is loaded.
        let auth_rate_limit = process_env_u32("AUTH_RATE_LIMIT", 10);
        let enum_rate_limit = process_env_u32("ENUM_RATE_LIMIT", 30);

        let environment = env_non_empty("ENVIRONMENT").unwrap_or_else(|| "dev".to_string());
        let file = if environment == "test" {
            ".env.test"
        } else {
            ".env"
        };

        match find_env_file(file) {
            Some(path) => {
                // `dotenvy::from_path` does not override existing variables,
                // matching godotenv.Load.
                if let Err(err) = dotenvy::from_path(&path) {
                    warn!(path = %path.display(), error = %err, "error loading env file");
                }
            }
            None => warn!(
                file,
                "no env file found, using system environment variables"
            ),
        }

        let mut config = Self::from_lookup(env_non_empty);
        config.auth_rate_limit = auth_rate_limit;
        config.enum_rate_limit = enum_rate_limit;
        config
    }

    /// Build a configuration from an injected lookup function. Used by tests
    /// and by [`Config::load`]; empty values are treated as unset exactly like
    /// the Go `getEnv` helper.
    pub fn from_lookup<F>(mut get: F) -> Self
    where
        F: FnMut(&str) -> Option<String>,
    {
        let get_str = |get: &mut F, key: &str, default: &str| -> String {
            match get(key) {
                Some(v) if !v.is_empty() => v,
                _ => default.to_string(),
            }
        };

        let mongo_uri = match get("MONGO_URI") {
            Some(v) if !v.is_empty() => v,
            _ => {
                let host = get_str(&mut get, "MONGO_HOST", "localhost");
                let port = get_str(&mut get, "MONGO_PORT", "27017");
                let user = get_str(&mut get, "MONGO_USER", "admin");
                let pass = get_str(&mut get, "MONGO_PASSWORD", "password");
                format!("mongodb://{user}:{pass}@{host}:{port}")
            }
        };

        let aws_region = get_str(&mut get, "AWS_REGION", "us-east-1");
        let aws_endpoint_url = get_str(&mut get, "AWS_ENDPOINT_URL", "");
        let s3_bucket = get_str(&mut get, "S3_BUCKET", "lifetracker-images");

        let s3_public_url = match get("S3_PUBLIC_URL") {
            Some(v) if !v.is_empty() => v,
            _ => {
                if aws_endpoint_url.is_empty() {
                    format!("https://{s3_bucket}.s3.{aws_region}.amazonaws.com")
                } else {
                    // Dev lane serves images through the web nginx same-origin
                    // proxy; see the Go config comment.
                    "http://127.0.0.1:3000".to_string()
                }
            }
        };

        Self {
            environment: get_str(&mut get, "ENVIRONMENT", "dev"),
            port: get_str(&mut get, "PORT", "8080"),
            gin_mode: get_str(&mut get, "GIN_MODE", "release"),

            db_host: get_str(&mut get, "DB_HOST", "localhost"),
            db_port: get_str(&mut get, "DB_PORT", "5432"),
            db_user: get_str(&mut get, "DB_USER", "postgres"),
            db_password: get_str(&mut get, "DB_PASSWORD", "password"),
            db_name: get_str(&mut get, "DB_NAME", "golang_api"),
            db_ssl_mode: get_str(&mut get, "DB_SSLMODE", "disable"),

            mongo_uri,
            mongo_database: get_str(&mut get, "MONGO_DATABASE", "life_tracker"),

            jwt_secret: get_str(&mut get, "JWT_SECRET", DEFAULT_JWT_SECRET),
            jwt_expiry: get_str(&mut get, "JWT_EXPIRY", "24h"),
            jwt_refresh_expiry: get_str(&mut get, "JWT_REFRESH_EXPIRY", "168h"),

            aws_region,
            aws_endpoint_url,
            s3_bucket,
            s3_public_url,
            secrets_jwt_name: get_str(&mut get, "SECRETS_JWT_NAME", "life-tracker/jwt-secret"),
            app_runtime: get_str(&mut get, "APP_RUNTIME", ""),

            cors_allowed_origins: get_str(&mut get, "CORS_ALLOWED_ORIGINS", "*"),

            max_body_bytes: max_body_bytes_from(&mut get),
            auth_rate_limit: env_u32(&mut get, "AUTH_RATE_LIMIT", 10),
            enum_rate_limit: env_u32(&mut get, "ENUM_RATE_LIMIT", 30),
        }
    }

    pub fn is_serverless(&self) -> bool {
        self.app_runtime == "serverless"
    }

    /// PostgreSQL connection URL. The Go backend builds a libpq keyword DSN;
    /// sqlx only accepts URLs, so the same values are assembled into
    /// `postgres://user:pass@host:port/db?sslmode=...` with percent-encoding.
    pub fn postgres_dsn(&self) -> String {
        let mut url = url::Url::parse("postgres://localhost").expect("static URL is valid");
        let _ = url.set_host(Some(&self.db_host));
        let _ = url.set_username(&self.db_user);
        let _ = url.set_password(Some(&self.db_password));
        if let Ok(port) = self.db_port.parse::<u16>() {
            let _ = url.set_port(Some(port));
        }
        url.set_path(&format!("/{}", self.db_name));
        url.query_pairs_mut()
            .append_pair("sslmode", &self.db_ssl_mode);
        url.to_string()
    }

    /// Validate minimum production safety, mirroring `Config.Validate`.
    /// Skipped for the test environment so unit suites stay self-contained.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.environment == "test" {
            return Ok(());
        }

        if self.jwt_secret.is_empty() {
            return Err(ConfigError::Invalid(
                "JWT_SECRET is not set: generate one with `openssl rand -hex 32` and put it in .env"
                    .to_string(),
            ));
        }
        if INSECURE_SECRETS.contains(&self.jwt_secret.as_str()) {
            return Err(ConfigError::Invalid(
                "JWT_SECRET is an insecure placeholder: generate a real secret with `openssl rand -hex 32` and put it in .env"
                    .to_string(),
            ));
        }
        if self.jwt_secret.len() < 32 {
            warn!("JWT_SECRET is shorter than 32 characters; use `openssl rand -hex 32`");
        }

        if self.db_password.is_empty() || self.db_password == "password" {
            return Err(ConfigError::Invalid(
                "DB_PASSWORD is not set (or is the insecure default): set a real password in .env"
                    .to_string(),
            ));
        }

        if self.mongo_uri.contains(":password@") {
            if self.environment == "production" {
                return Err(ConfigError::Invalid(
                    "MONGO credentials are unset (falling back to the insecure default): set MONGO_URI or MONGO_PASSWORD in .env"
                        .to_string(),
                ));
            }
            warn!(
                "MONGO credentials are unset or the insecure default; set MONGO_URI or MONGO_PASSWORD in .env"
            );
        }

        if self.environment == "production" && self.cors_allowed_origins == "*" {
            return Err(ConfigError::Invalid(
                "CORS_ALLOWED_ORIGINS must list explicit origins in production; \"*\" is only for local dev"
                    .to_string(),
            ));
        }

        Ok(())
    }

    /// Parsed access-token lifetime.
    pub fn access_token_ttl(&self) -> Result<Duration, ConfigError> {
        parse_go_duration(&self.jwt_expiry)
            .map_err(|e| ConfigError::Invalid(format!("invalid JWT_EXPIRY duration: {e}")))
    }

    /// Parsed refresh-token lifetime.
    pub fn refresh_token_ttl(&self) -> Result<Duration, ConfigError> {
        parse_go_duration(&self.jwt_refresh_expiry)
            .map_err(|e| ConfigError::Invalid(format!("invalid JWT_REFRESH_EXPIRY duration: {e}")))
    }
}

/// Configuration failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    Invalid(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for ConfigError {}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

fn process_env_u32(key: &str, fallback: u32) -> u32 {
    env_non_empty(key)
        .and_then(|raw| raw.parse::<u32>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(fallback)
}

fn env_u32<F>(get: &mut F, key: &str, fallback: u32) -> u32
where
    F: FnMut(&str) -> Option<String>,
{
    match get(key) {
        Some(raw) if !raw.is_empty() => raw
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0)
            .unwrap_or(fallback),
        _ => fallback,
    }
}

fn max_body_bytes_from<F>(get: &mut F) -> i64
where
    F: FnMut(&str) -> Option<String>,
{
    let Some(raw) = get("MAX_BODY_BYTES").filter(|v| !v.is_empty()) else {
        return DEFAULT_MAX_BODY_BYTES;
    };
    match raw.parse::<i64>() {
        Ok(v) if v > 0 => v,
        _ => {
            warn!(
                value = %raw,
                default = DEFAULT_MAX_BODY_BYTES,
                "invalid MAX_BODY_BYTES, using default"
            );
            DEFAULT_MAX_BODY_BYTES
        }
    }
}

/// Walk up from the current directory looking for `filename`, exactly like
/// `findEnvFile` in Go.
pub fn find_env_file(filename: &str) -> Option<PathBuf> {
    let mut dir = std::env::current_dir().ok()?;
    loop {
        let candidate = dir.join(filename);
        if candidate.is_file() {
            return Some(candidate);
        }
        let parent = dir.parent()?;
        if parent == dir {
            return None;
        }
        dir = parent.to_path_buf();
    }
}

/// Parse a Go `time.ParseDuration` string. Supports the duration units the
/// backend config uses (`ns`, `us`/`µs`, `ms`, `s`, `m`, `h`), decimals and a
/// leading sign.
pub fn parse_go_duration(raw: &str) -> Result<Duration, DurationParseError> {
    let input = raw.trim();
    if input.is_empty() {
        return Err(DurationParseError::Empty);
    }
    let (negative, rest) = match input.as_bytes()[0] {
        b'-' => (true, &input[1..]),
        b'+' => (false, &input[1..]),
        _ => (false, input),
    };
    if rest.is_empty() {
        return Err(DurationParseError::Empty);
    }
    if rest == "0" {
        return Ok(Duration::ZERO);
    }

    let bytes = rest.as_bytes();
    let mut i = 0usize;
    let mut nanos: f64 = 0.0;
    while i < bytes.len() {
        let number_start = i;
        let mut seen_dot = false;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || (bytes[i] == b'.' && !seen_dot)) {
            if bytes[i] == b'.' {
                seen_dot = true;
            }
            i += 1;
        }
        if i == number_start {
            return Err(DurationParseError::InvalidUnit(
                rest[number_start..].to_string(),
            ));
        }
        let number: f64 = rest[number_start..i]
            .parse()
            .map_err(|_| DurationParseError::InvalidNumber(rest[number_start..i].to_string()))?;

        let unit_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_digit() && bytes[i] != b'.' {
            i += 1;
        }
        let unit = &rest[unit_start..i];
        let multiplier = match unit {
            "ns" => 1.0,
            "us" | "µs" | "μs" => 1_000.0,
            "ms" => 1_000_000.0,
            "s" => 1_000_000_000.0,
            "m" => 60.0 * 1_000_000_000.0,
            "h" => 3_600.0 * 1_000_000_000.0,
            _ => return Err(DurationParseError::InvalidUnit(unit.to_string())),
        };
        nanos += number * multiplier;
    }

    if !nanos.is_finite() || nanos < 0.0 {
        return Err(DurationParseError::Overflow);
    }
    let total = if negative { -nanos } else { nanos };
    if total < -(u64::MAX as f64) || total > u64::MAX as f64 {
        return Err(DurationParseError::Overflow);
    }

    // `Duration` cannot represent negative spans; token lifetimes are always
    // non-negative, so reject negatives explicitly.
    if negative {
        return Err(DurationParseError::Negative);
    }
    Ok(Duration::from_nanos(nanos as u64))
}

/// Errors returned by [`parse_go_duration`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DurationParseError {
    Empty,
    Negative,
    InvalidNumber(String),
    InvalidUnit(String),
    Overflow,
}

impl fmt::Display for DurationParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty duration"),
            Self::Negative => f.write_str("negative duration"),
            Self::InvalidNumber(v) => write!(f, "invalid duration number {v:?}"),
            Self::InvalidUnit(v) => write!(f, "unknown duration unit {v:?}"),
            Self::Overflow => f.write_str("duration overflow"),
        }
    }
}

impl std::error::Error for DurationParseError {}

/// Parse a comma-separated CORS origin list exactly like the Go middleware:
/// `*` means wildcard, otherwise each comma-separated entry is trimmed.
pub fn parse_cors_origins(raw: &str) -> (bool, HashSet<String>) {
    if raw == "*" {
        return (true, HashSet::new());
    }
    (
        false,
        raw.split(',').map(|o| o.trim().to_string()).collect(),
    )
}

/// Helper for tests and callers that want to override a single variable in a
/// temporary environment map.
pub fn lookup_from_map(
    map: &std::collections::HashMap<String, String>,
) -> impl FnMut(&str) -> Option<String> + '_ {
    move |key| map.get(key).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg_with(pairs: &[(&str, &str)]) -> Config {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        Config::from_lookup(lookup_from_map(&map))
    }

    #[test]
    fn defaults_match_go() {
        let cfg = Config::from_lookup(|_| None);
        assert_eq!(cfg.environment, "dev");
        assert_eq!(cfg.port, "8080");
        assert_eq!(cfg.db_host, "localhost");
        assert_eq!(cfg.db_port, "5432");
        assert_eq!(cfg.db_user, "postgres");
        assert_eq!(cfg.db_password, "password");
        assert_eq!(cfg.db_name, "golang_api");
        assert_eq!(cfg.db_ssl_mode, "disable");
        assert_eq!(cfg.mongo_uri, "mongodb://admin:password@localhost:27017");
        assert_eq!(cfg.mongo_database, "life_tracker");
        assert_eq!(cfg.jwt_secret, DEFAULT_JWT_SECRET);
        assert_eq!(cfg.jwt_expiry, "24h");
        assert_eq!(cfg.jwt_refresh_expiry, "168h");
        assert_eq!(cfg.aws_region, "us-east-1");
        assert_eq!(cfg.s3_bucket, "lifetracker-images");
        assert_eq!(
            cfg.s3_public_url,
            "https://lifetracker-images.s3.us-east-1.amazonaws.com"
        );
        assert_eq!(cfg.secrets_jwt_name, "life-tracker/jwt-secret");
        assert_eq!(cfg.app_runtime, "");
        assert_eq!(cfg.cors_allowed_origins, "*");
        assert_eq!(cfg.max_body_bytes, DEFAULT_MAX_BODY_BYTES);
        assert_eq!(cfg.auth_rate_limit, 10);
        assert_eq!(cfg.enum_rate_limit, 30);
        assert!(!cfg.is_serverless());
    }

    #[test]
    fn empty_values_fall_back_to_defaults() {
        let cfg = cfg_with(&[("PORT", ""), ("DB_NAME", "")]);
        assert_eq!(cfg.port, "8080");
        assert_eq!(cfg.db_name, "golang_api");
    }

    #[test]
    fn local_s3_endpoint_switches_default_public_url() {
        let cfg = cfg_with(&[("AWS_ENDPOINT_URL", "http://127.0.0.1:9297")]);
        assert_eq!(cfg.s3_public_url, "http://127.0.0.1:3000");
    }

    #[test]
    fn explicit_s3_public_url_wins() {
        let cfg = cfg_with(&[
            ("AWS_ENDPOINT_URL", "http://127.0.0.1:9297"),
            ("S3_PUBLIC_URL", "https://images.example.test/"),
        ]);
        assert_eq!(cfg.s3_public_url, "https://images.example.test/");
    }

    #[test]
    fn mongo_uri_override_wins() {
        let cfg = cfg_with(&[
            ("MONGO_URI", "mongodb://custom:secret@db:27017"),
            ("MONGO_HOST", "ignored"),
        ]);
        assert_eq!(cfg.mongo_uri, "mongodb://custom:secret@db:27017");
    }

    #[test]
    fn rate_limits_ignore_invalid_values() {
        let cfg = cfg_with(&[
            ("AUTH_RATE_LIMIT", "0"),
            ("ENUM_RATE_LIMIT", "not-a-number"),
        ]);
        assert_eq!(cfg.auth_rate_limit, 10);
        assert_eq!(cfg.enum_rate_limit, 30);

        let cfg = cfg_with(&[("AUTH_RATE_LIMIT", "100"), ("ENUM_RATE_LIMIT", "200")]);
        assert_eq!(cfg.auth_rate_limit, 100);
        assert_eq!(cfg.enum_rate_limit, 200);
    }

    #[test]
    fn max_body_bytes_rejects_invalid() {
        let cfg = cfg_with(&[("MAX_BODY_BYTES", "-1")]);
        assert_eq!(cfg.max_body_bytes, DEFAULT_MAX_BODY_BYTES);
        let cfg = cfg_with(&[("MAX_BODY_BYTES", "1234")]);
        assert_eq!(cfg.max_body_bytes, 1234);
    }

    #[test]
    fn validate_skips_test_environment() {
        let cfg = cfg_with(&[("ENVIRONMENT", "test")]);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn validate_rejects_placeholder_secret() {
        let cfg = cfg_with(&[
            ("ENVIRONMENT", "dev"),
            ("JWT_SECRET", "default-secret-change-this"),
            ("DB_PASSWORD", "real-password"),
        ]);
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn validate_rejects_default_db_password() {
        let cfg = cfg_with(&[
            ("JWT_SECRET", "a-very-long-and-real-secret-value-123456"),
            ("DB_PASSWORD", "password"),
        ]);
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn validate_rejects_wildcard_cors_in_production() {
        let cfg = cfg_with(&[
            ("ENVIRONMENT", "production"),
            ("JWT_SECRET", "a-very-long-and-real-secret-value-123456"),
            ("DB_PASSWORD", "real-password"),
            ("MONGO_URI", "mongodb://user:real@mongo:27017"),
        ]);
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn validate_production_allows_explicit_cors() {
        let cfg = cfg_with(&[
            ("ENVIRONMENT", "production"),
            ("JWT_SECRET", "a-very-long-and-real-secret-value-123456"),
            ("DB_PASSWORD", "real-password"),
            ("MONGO_URI", "mongodb://user:real@mongo:27017"),
            ("CORS_ALLOWED_ORIGINS", "https://app.example.com"),
        ]);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn parse_cors() {
        let (all, set) = parse_cors_origins("*");
        assert!(all);
        assert!(set.is_empty());
        let (all, set) = parse_cors_origins("https://a.test, https://b.test ,");
        assert!(!all);
        assert!(set.contains("https://a.test"));
        assert!(set.contains("https://b.test"));
        assert!(set.contains(""));
    }

    #[test]
    fn parses_go_durations() {
        assert_eq!(
            parse_go_duration("24h").unwrap(),
            Duration::from_secs(86_400)
        );
        assert_eq!(
            parse_go_duration("168h").unwrap(),
            Duration::from_secs(604_800)
        );
        assert_eq!(
            parse_go_duration("1h30m").unwrap(),
            Duration::from_secs(5_400)
        );
        assert_eq!(
            parse_go_duration("1500ms").unwrap(),
            Duration::from_millis(1500)
        );
        assert_eq!(
            parse_go_duration(".5s").unwrap(),
            Duration::from_millis(500)
        );
        assert_eq!(parse_go_duration("0").unwrap(), Duration::ZERO);
        assert!(parse_go_duration("1d").is_err());
        assert!(parse_go_duration("").is_err());
        assert!(parse_go_duration("-1h").is_err());
        assert!(parse_go_duration("abc").is_err());
    }

    #[test]
    fn parses_config_durations() {
        let cfg = cfg_with(&[("JWT_EXPIRY", "2h"), ("JWT_REFRESH_EXPIRY", "7d")]);
        assert_eq!(cfg.access_token_ttl().unwrap(), Duration::from_secs(7_200));
        assert!(cfg.refresh_token_ttl().is_err());
    }

    #[test]
    fn postgres_dsn_matches_configured_values() {
        let cfg = cfg_with(&[
            ("DB_HOST", "db"),
            ("DB_PORT", "5433"),
            ("DB_USER", "u"),
            ("DB_PASSWORD", "p"),
            ("DB_NAME", "n"),
            ("DB_SSLMODE", "require"),
        ]);
        assert_eq!(
            cfg.postgres_dsn(),
            "postgres://u:p@db:5433/n?sslmode=require"
        );
    }
}
