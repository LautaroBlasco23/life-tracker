//! JWT claims, signing/verification and the authenticated-user extractor.
//!
//! Mirrors `backend/internal/middleware/auth_middleware.go` and the token
//! generation in `backend/internal/domain/auth/service/auth_service.go`:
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
