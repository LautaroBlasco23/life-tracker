//! Per-IP fixed-window rate limiter, mirroring
//! `backend/internal/middleware/rate_limit.go`.
//!
//! Limits are per-process, like Go's in-memory implementation. The background
//! prune loop uses tokio: [`RateLimiter::new`] starts it automatically when a
//! tokio runtime is present, and `spawn_pruner` is available for explicit
//! control.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tracing::warn;

/// Default auth window from the Go middleware.
pub const DEFAULT_WINDOW: Duration = Duration::from_secs(60);
/// Prune cadence from the Go middleware.
pub const PRUNE_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug)]
struct RateWindow {
    count: u32,
    started: Instant,
}

/// Fixed-window counter keyed by client IP.
#[derive(Debug)]
pub struct RateLimiter {
    entries: Mutex<HashMap<String, RateWindow>>,
    limit: u32,
    window: Duration,
}

impl RateLimiter {
    /// Create a limiter, starting the tokio prune task when a runtime exists.
    pub fn new(limit: u32, window: Duration) -> Arc<Self> {
        let limiter = Arc::new(Self {
            entries: Mutex::new(HashMap::new()),
            limit: limit.max(1),
            window,
        });
        let _ = limiter.spawn_pruner();
        limiter
    }

    pub fn limit(&self) -> u32 {
        self.limit
    }

    pub fn window(&self) -> Duration {
        self.window
    }

    /// Record a request at the current instant.
    pub fn allow(&self, key: &str) -> bool {
        self.allow_at(key, Instant::now())
    }

    /// Deterministic variant used by tests.
    pub fn allow_at(&self, key: &str, now: Instant) -> bool {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        match entries.get_mut(key) {
            None => {
                entries.insert(
                    key.to_string(),
                    RateWindow {
                        count: 1,
                        started: now,
                    },
                );
                true
            }
            Some(window) => {
                if now.saturating_duration_since(window.started) >= self.window {
                    *window = RateWindow {
                        count: 1,
                        started: now,
                    };
                    true
                } else if window.count >= self.limit {
                    false
                } else {
                    window.count += 1;
                    true
                }
            }
        }
    }

    /// Remove expired windows. Public so a caller can drive pruning manually.
    pub fn prune(&self, now: Instant) {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entries.retain(|_, window| now.saturating_duration_since(window.started) < self.window);
    }

    /// Spawn the background prune loop. Returns `None` outside a tokio runtime
    /// (e.g. pure unit tests), which is safe: pruning also happens when a new
    /// window replaces an expired one.
    pub fn spawn_pruner(self: &Arc<Self>) -> Option<tokio::task::JoinHandle<()>> {
        let handle = tokio::runtime::Handle::try_current();
        match handle {
            Ok(handle) => {
                let limiter = Arc::clone(self);
                Some(handle.spawn(async move {
                    let mut ticker = tokio::time::interval(PRUNE_INTERVAL);
                    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    loop {
                        ticker.tick().await;
                        limiter.prune(Instant::now());
                    }
                }))
            }
            Err(_) => {
                warn!("no tokio runtime available for rate-limiter pruning task");
                None
            }
        }
    }
}

/// Result of a rate-limit check, with the retry hint used by the middleware.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimitDecision {
    pub allowed: bool,
    pub retry_after_seconds: u64,
}

pub fn check(limiter: &RateLimiter, key: &str) -> RateLimitDecision {
    let allowed = limiter.allow(key);
    RateLimitDecision {
        allowed,
        retry_after_seconds: limiter.window().as_secs(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_window_allows_then_blocks() {
        let limiter = RateLimiter::new(3, Duration::from_secs(60));
        let t0 = Instant::now();
        assert!(limiter.allow_at("1.1.1.1", t0));
        assert!(limiter.allow_at("1.1.1.1", t0 + Duration::from_millis(1)));
        assert!(limiter.allow_at("1.1.1.1", t0 + Duration::from_millis(2)));
        assert!(!limiter.allow_at("1.1.1.1", t0 + Duration::from_millis(3)));

        // A different IP has its own window.
        assert!(limiter.allow_at("2.2.2.2", t0 + Duration::from_millis(3)));

        // After the window elapses the counter resets.
        assert!(limiter.allow_at("1.1.1.1", t0 + Duration::from_secs(61)));
    }

    #[test]
    fn prune_removes_expired_entries() {
        let limiter = RateLimiter::new(1, Duration::from_secs(60));
        let t0 = Instant::now();
        assert!(limiter.allow_at("a", t0));
        limiter.prune(t0 + Duration::from_secs(30));
        assert_eq!(limiter.entries.lock().unwrap().len(), 1);
        limiter.prune(t0 + Duration::from_secs(60));
        assert!(limiter.entries.lock().unwrap().is_empty());
    }

    #[test]
    fn decision_reports_whole_window_seconds() {
        let limiter = RateLimiter::new(1, Duration::from_secs(60));
        let decision = check(&limiter, "ip");
        assert!(decision.allowed);
        assert_eq!(decision.retry_after_seconds, 60);
        let denied = check(&limiter, "ip");
        assert!(!denied.allowed);
        assert_eq!(denied.retry_after_seconds, 60);
    }
}
