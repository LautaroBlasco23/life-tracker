//! JWT claims, signing/verification and the authenticated-user extractor.
//!
//! Mirrors the original Go backend's auth middleware and token
//! generation:
//! HS256 only, `type == "access"` for protected routes, `userId` as a numeric
//! claim and the same JSON error messages/statuses.

mod claims;
mod extractor;
mod jwt;

pub use claims::{Claims, TokenPair};
pub use extractor::AuthenticatedUser;
pub use jwt::{
    AuthConfig, JwtError, decode_claims, issue_token, issue_token_pair, verify_access_token,
};
