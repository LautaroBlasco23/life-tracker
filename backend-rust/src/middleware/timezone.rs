//! Timezone handling, mirroring
//! `backend/internal/middleware/timezone_middleware.go`.
//!
//! `X-Timezone` is parsed as an IANA name; unknown values fall back to UTC.
//! Domains read the resolved [`Timezone`] through the extractor or request
//! extensions.

use axum::extract::{FromRequestParts, Request};
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::Response;
use chrono_tz::Tz;

/// Resolved request timezone. `Default` is UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timezone(pub Tz);

impl Default for Timezone {
    fn default() -> Self {
        Self(Tz::UTC)
    }
}

impl Timezone {
    /// Parse an `X-Timezone` header value; invalid names become UTC.
    pub fn from_header(raw: &str) -> Self {
        if raw.is_empty() {
            return Self::default();
        }
        raw.parse::<Tz>()
            .map(Self)
            .unwrap_or_else(|_| Self::default())
    }

    pub fn tz(&self) -> Tz {
        self.0
    }
}

impl<S> FromRequestParts<S> for Timezone
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(parts
            .extensions
            .get::<Timezone>()
            .copied()
            .unwrap_or_default())
    }
}

pub async fn timezone_middleware(mut req: Request, next: Next) -> Response {
    let timezone = req
        .headers()
        .get("x-timezone")
        .and_then(|value| value.to_str().ok())
        .map(Timezone::from_header)
        .unwrap_or_default();
    req.extensions_mut().insert(timezone);
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_iana_names() {
        assert_eq!(
            Timezone::from_header("America/New_York").tz(),
            chrono_tz::America::New_York
        );
        assert_eq!(Timezone::from_header("UTC").tz(), Tz::UTC);
        assert_eq!(Timezone::from_header("Etc/UTC").tz(), chrono_tz::Etc::UTC);
    }

    #[test]
    fn invalid_or_empty_falls_back_to_utc() {
        assert_eq!(Timezone::from_header("Mars/Olympus").tz(), Tz::UTC);
        assert_eq!(Timezone::from_header("").tz(), Tz::UTC);
    }
}
