//! Structured JSON logging (stdout), mirroring
//! `backend/internal/infrastructure/logging`.

use std::io::Write;

use tracing::Level;

/// Parse `LOG_LEVEL` the same way the Go backend does.
pub fn parse_level(raw: Option<&str>) -> Level {
    match raw.map(str::to_ascii_lowercase).as_deref() {
        Some("debug") => Level::DEBUG,
        Some("warn" | "warning") => Level::WARN,
        Some("error") => Level::ERROR,
        _ => Level::INFO,
    }
}

/// Install the process-wide JSON subscriber. Idempotent: a second call is a
/// no-op so tests and the server can both call it safely.
pub fn init() {
    let level = parse_level(std::env::var("LOG_LEVEL").ok().as_deref());
    let result = tracing_subscriber::fmt()
        .json()
        .flatten_event(true)
        .with_current_span(false)
        .with_span_list(false)
        .with_target(false)
        .with_ansi(false)
        .with_max_level(level)
        .with_writer(std::io::stdout)
        .try_init();
    if let Err(err) = result {
        // Only expected when a subscriber was already installed (tests,
        // embedding). Write to stderr directly; tracing is not available yet.
        let _ = writeln!(std::io::stderr(), "logging already initialized: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_levels_like_go() {
        assert_eq!(parse_level(None), Level::INFO);
        assert_eq!(parse_level(Some("")), Level::INFO);
        assert_eq!(parse_level(Some("debug")), Level::DEBUG);
        assert_eq!(parse_level(Some("WARN")), Level::WARN);
        assert_eq!(parse_level(Some("warning")), Level::WARN);
        assert_eq!(parse_level(Some("error")), Level::ERROR);
        assert_eq!(parse_level(Some("trace")), Level::INFO);
    }
}
