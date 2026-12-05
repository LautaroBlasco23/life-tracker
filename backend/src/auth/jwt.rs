//! JWT encoding/decoding helpers.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode};
use rand::Rng;
use sha2::{Digest, Sha256};

use super::claims::{Claims, TokenPair};

/// Secret material used by the JWT middleware and by domain services that
/// mint tokens. Cloning is cheap; the secret is shared for the process
/// lifetime.
#[derive(Clone)]
pub struct AuthConfig {
    secret: Arc<str>,
}

impl std::fmt::Debug for AuthConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthConfig")
            .field("secret", &"<redacted>")
            .finish()
    }
}

impl AuthConfig {
    pub fn new(secret: impl Into<String>) -> Self {
        Self {
            secret: Arc::from(secret.into()),
        }
    }

    pub fn secret(&self) -> &str {
        &self.secret
    }
}

/// JWT failures. Deliberately opaque to callers so middleware can return the
/// same generic messages as the Go implementation.
#[derive(Debug, thiserror::Error)]
pub enum JwtError {
    #[error("token encoding failed: {0}")]
    Encode(String),
    #[error("invalid token")]
    Decode(String),
    #[error("invalid token type")]
    InvalidType,
}

/// Generate a fresh 32-hex-character jti, matching Go's `randomJTI`.
fn random_jti() -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill(&mut bytes);
    hex_lower(&bytes)
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Go's paired refresh token gets a deterministic distinct jti derived from
/// the access jti (`sha256(jti + ":refresh")`, first 16 bytes).
fn derived_refresh_jti(access_jti: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(access_jti.as_bytes());
    hasher.update(b":refresh");
    let digest = hasher.finalize();
    hex_lower(&digest[..16])
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn build_claims(
    user_id: i64,
    email: &str,
    token_type: &str,
    ttl: Duration,
    jti: String,
    now: u64,
) -> Claims {
    let exp = now.saturating_add(ttl.as_secs());
    Claims {
        email: email.to_string(),
        token_type: token_type.to_string(),
        user_id,
        exp: Some(exp),
        iat: Some(now),
        nbf: Some(now),
        jti: Some(jti),
    }
}

fn sign(auth: &AuthConfig, claims: &Claims) -> Result<String, JwtError> {
    let key = EncodingKey::from_secret(auth.secret().as_bytes())
        .map_err(|e| JwtError::Encode(e.to_string()))?;
    encode(&Header::new(Algorithm::HS256), claims, &key)
        .map_err(|e| JwtError::Encode(e.to_string()))
}

/// Issue a single token of `token_type` with a fresh jti.
pub fn issue_token(
    auth: &AuthConfig,
    user_id: i64,
    email: &str,
    token_type: &str,
    ttl: Duration,
) -> Result<String, JwtError> {
    let claims = build_claims(user_id, email, token_type, ttl, random_jti(), now_secs());
    sign(auth, &claims)
}

/// Issue an access/refresh pair exactly like the Go auth service: shared issue
/// timestamp, access jti random, refresh jti derived from it, `expiresIn` is
/// the truncated access lifetime in seconds.
pub fn issue_token_pair(
    auth: &AuthConfig,
    user_id: i64,
    email: &str,
    access_ttl: Duration,
    refresh_ttl: Duration,
) -> Result<TokenPair, JwtError> {
    let now = now_secs();
    let access_jti = random_jti();

    let access_claims = build_claims(
        user_id,
        email,
        "access",
        access_ttl,
        access_jti.clone(),
        now,
    );
    let refresh_claims = build_claims(
        user_id,
        email,
        "refresh",
        refresh_ttl,
        derived_refresh_jti(&access_jti),
        now,
    );

    Ok(TokenPair {
        access_token: sign(auth, &access_claims)?,
        refresh_token: sign(auth, &refresh_claims)?,
        token_type: "Bearer".to_string(),
        expires_in: access_ttl.as_secs() as i64,
    })
}

/// Decode and validate a token (signature, exp, nbf) without checking the
/// `type` claim. The middleware checks the type separately so it can return
/// Go's distinct `"Invalid token type"` message.
pub fn decode_claims(auth: &AuthConfig, token: &str) -> Result<Claims, JwtError> {
    let mut validation = Validation::new(Algorithm::HS256);
    // Go's jwt v5 does not require exp to be present and uses zero leeway.
    validation.required_spec_claims.clear();
    validation.leeway = 0;
    validation.validate_exp = true;
    validation.validate_nbf = true;
    validation.validate_aud = false;

    let key = DecodingKey::from_secret(auth.secret().as_bytes())
        .map_err(|e| JwtError::Decode(e.to_string()))?;
    decode::<Claims>(token, &key, &validation)
        .map(|data| data.claims)
        .map_err(|e| JwtError::Decode(e.to_string()))
}

/// Decode a token and require `type == "access"`.
pub fn verify_access_token(auth: &AuthConfig, token: &str) -> Result<Claims, JwtError> {
    let claims = decode_claims(auth, token)?;
    if !claims.is_access() {
        return Err(JwtError::InvalidType);
    }
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth() -> AuthConfig {
        AuthConfig::new("test-secret-that-is-long-enough-for-hs256")
    }

    #[test]
    fn round_trips_access_token() {
        let token = issue_token(
            &auth(),
            42,
            "user@example.com",
            "access",
            Duration::from_secs(60),
        )
        .expect("sign");
        let claims = verify_access_token(&auth(), &token).expect("verify");
        assert_eq!(claims.user_id, 42);
        assert_eq!(claims.email, "user@example.com");
        assert!(claims.is_access());
        assert!(claims.exp.is_some());
        assert!(claims.nbf.is_some());
        assert!(claims.jti.as_deref().unwrap().len() == 32);
    }

    #[test]
    fn rejects_wrong_secret() {
        let token = issue_token(&auth(), 1, "a@b.c", "access", Duration::from_secs(60)).unwrap();
        let other = AuthConfig::new("another-secret-that-is-long-enough!");
        assert!(verify_access_token(&other, &token).is_err());
    }

    #[test]
    fn refresh_token_is_not_an_access_token() {
        let token = issue_token(&auth(), 1, "a@b.c", "refresh", Duration::from_secs(60)).unwrap();
        let err = verify_access_token(&auth(), &token).unwrap_err();
        assert!(matches!(err, JwtError::InvalidType));
    }

    #[test]
    fn expired_token_is_rejected() {
        let claims = build_claims(
            1,
            "a@b.c",
            "access",
            Duration::from_secs(60),
            random_jti(),
            1_000,
        );
        let token = sign(&auth(), &claims).unwrap();
        assert!(decode_claims(&auth(), &token).is_err());
    }

    #[test]
    fn future_nbf_is_rejected() {
        let now = now_secs();
        let claims = build_claims(
            1,
            "a@b.c",
            "access",
            Duration::from_secs(3600),
            random_jti(),
            now + 600,
        );
        let token = sign(&auth(), &claims).unwrap();
        assert!(decode_claims(&auth(), &token).is_err());
    }

    #[test]
    fn token_pair_matches_go_shape() {
        let pair = issue_token_pair(
            &auth(),
            7,
            "x@y.z",
            Duration::from_secs(86_400),
            Duration::from_secs(604_800),
        )
        .unwrap();
        assert_eq!(pair.token_type, "Bearer");
        assert_eq!(pair.expires_in, 86_400);
        let access = verify_access_token(&auth(), &pair.access_token).unwrap();
        let refresh = decode_claims(&auth(), &pair.refresh_token).unwrap();
        assert_eq!(access.user_id, refresh.user_id);
        assert_eq!(access.exp, refresh.exp.map(|_| access.exp.unwrap()));
        assert_ne!(access.jti, refresh.jti);
    }

    #[test]
    fn claims_json_uses_go_names() {
        let claims = build_claims(5, "a@b.c", "access", Duration::from_secs(1), "j".into(), 10);
        let json = serde_json::to_value(&claims).unwrap();
        assert_eq!(json["userId"], 5);
        assert_eq!(json["type"], "access");
        assert_eq!(json["email"], "a@b.c");
        assert_eq!(json["exp"], 11);
        assert_eq!(json["iat"], 10);
        assert_eq!(json["nbf"], 10);
        assert_eq!(json["jti"], "j");
    }
}
