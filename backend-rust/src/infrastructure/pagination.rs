//! Pagination helpers, mirroring `backend/internal/infrastructure/pagination`.
//!
//! Query parsing is intentionally tolerant: like Gin's `ShouldBindQuery`, a
//! missing or invalid `limit`/`offset` falls back to the defaults instead of
//! rejecting the request. A `limit` outside `1..=100` becomes 25, and a
//! negative `offset` becomes 0.

use std::collections::HashMap;

use axum::extract::{FromRequestParts, Query};
use axum::http::request::Parts;
use serde::{Deserialize, Serialize};

pub const DEFAULT_LIMIT: i64 = 25;
pub const MAX_LIMIT: i64 = 100;

/// Sanitized pagination window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pagination {
    pub limit: i64,
    pub offset: i64,
}

impl Default for Pagination {
    fn default() -> Self {
        Self {
            limit: DEFAULT_LIMIT,
            offset: 0,
        }
    }
}

impl Pagination {
    /// Apply the Go `ParseParams` rules.
    pub fn sanitize(limit: Option<i64>, offset: Option<i64>) -> Self {
        let limit = match limit {
            Some(v) if v > 0 && v <= MAX_LIMIT => v,
            _ => DEFAULT_LIMIT,
        };
        let offset = match offset {
            Some(v) if v >= 0 => v,
            _ => 0,
        };
        Self { limit, offset }
    }

    /// Parse from raw query values, ignoring invalid integers.
    pub fn from_query_map(map: &HashMap<String, String>) -> Self {
        let limit = map.get("limit").and_then(|v| v.parse::<i64>().ok());
        let offset = map.get("offset").and_then(|v| v.parse::<i64>().ok());
        Self::sanitize(limit, offset)
    }
}

impl<S> FromRequestParts<S> for Pagination
where
    S: Send + Sync,
{
    type Rejection = axum::response::Response;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        use axum::response::IntoResponse;

        let Query(map) = Query::<HashMap<String, String>>::from_request_parts(parts, state)
            .await
            .map_err(|_| {
                (
                    axum::http::StatusCode::BAD_REQUEST,
                    axum::Json(serde_json::json!({ "error": "invalid query parameters" })),
                )
                    .into_response()
            })?;
        Ok(Self::from_query_map(&map))
    }
}

/// Response envelope for list endpoints: `{items,total,limit,offset,pages}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
    pub pages: i64,
}

impl<T> Page<T> {
    /// Build a page. `items: None` serializes as `[]` like Go's `nil` slice
    /// handling in `NewPage`.
    pub fn new(items: Option<Vec<T>>, total: i64, params: Pagination) -> Self {
        let pages = if params.limit > 0 {
            // ceil(total / limit) as an integer, like math.Ceil.
            (total + params.limit - 1) / params.limit
        } else {
            0
        };
        Self {
            items: items.unwrap_or_default(),
            total,
            limit: params.limit,
            offset: params.offset,
            pages,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_clamping_match_go() {
        assert_eq!(
            Pagination::sanitize(None, None),
            Pagination {
                limit: 25,
                offset: 0
            }
        );
        assert_eq!(
            Pagination::sanitize(Some(0), Some(-5)),
            Pagination {
                limit: 25,
                offset: 0
            }
        );
        assert_eq!(
            Pagination::sanitize(Some(101), Some(3)),
            Pagination {
                limit: 25,
                offset: 3
            }
        );
        assert_eq!(
            Pagination::sanitize(Some(1), Some(0)),
            Pagination {
                limit: 1,
                offset: 0
            }
        );
        assert_eq!(
            Pagination::sanitize(Some(100), Some(9)),
            Pagination {
                limit: 100,
                offset: 9
            }
        );
    }

    #[test]
    fn query_map_ignores_invalid_values() {
        let mut map = HashMap::new();
        map.insert("limit".into(), "abc".into());
        map.insert("offset".into(), "-2".into());
        assert_eq!(
            Pagination::from_query_map(&map),
            Pagination {
                limit: 25,
                offset: 0
            }
        );

        map.insert("limit".into(), "10".into());
        map.insert("offset".into(), "20".into());
        assert_eq!(
            Pagination::from_query_map(&map),
            Pagination {
                limit: 10,
                offset: 20
            }
        );
    }

    #[test]
    fn page_uses_ceil_division_and_empty_items() {
        let page = Page::new(
            Some(vec![1, 2, 3]),
            3,
            Pagination {
                limit: 2,
                offset: 0,
            },
        );
        assert_eq!(page.pages, 2);
        assert_eq!(page.items, vec![1, 2, 3]);

        let page: Page<u8> = Page::new(None, 0, Pagination::default());
        assert!(page.items.is_empty());
        assert_eq!(page.pages, 0);
        let json = serde_json::to_value(&page).unwrap();
        assert_eq!(json["items"], serde_json::json!([]));
    }

    #[test]
    fn page_serializes_go_field_names() {
        let page = Page::new(
            Some(vec!["a"]),
            1,
            Pagination {
                limit: 25,
                offset: 0,
            },
        );
        let json = serde_json::to_value(&page).unwrap();
        assert_eq!(json["items"], serde_json::json!(["a"]));
        assert_eq!(json["total"], 1);
        assert_eq!(json["limit"], 25);
        assert_eq!(json["offset"], 0);
        assert_eq!(json["pages"], 1);
    }
}
