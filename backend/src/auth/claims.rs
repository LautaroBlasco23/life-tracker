//! Wire-compatible JWT claim shapes.

use serde::{Deserialize, Serialize};

/// Claims shared by access and refresh tokens.
///
/// JSON layout matches Go's embedded `jwt.RegisteredClaims` + custom fields:
/// `{"email","type","userId","exp","iat","nbf","jti"}`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Claims {
    #[serde(default)]
    pub email: String,
    #[serde(rename = "type", default)]
    pub token_type: String,
    #[serde(rename = "userId", default)]
    pub user_id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exp: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iat: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nbf: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jti: Option<String>,
}

impl Claims {
    pub fn is_access(&self) -> bool {
        self.token_type == "access"
    }
}

/// Access/refresh pair returned by the auth domain.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokenPair {
    #[serde(rename = "accessToken")]
    pub access_token: String,
    #[serde(rename = "refreshToken")]
    pub refresh_token: String,
    #[serde(rename = "tokenType")]
    pub token_type: String,
    #[serde(rename = "expiresIn")]
    pub expires_in: i64,
}
