//! Per-request context shared across middleware layers.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicI64, Ordering};

use axum::http::HeaderMap;

pub const REQUEST_ID_HEADER: &str = "x-request-id";

/// Data every middleware layer can read/write for the current request.
#[derive(Debug)]
pub struct RequestContext {
    pub request_id: String,
    /// Best-effort client IP, resolved like Gin's `ClientIP()`.
    pub client_ip: String,
    user_id: AtomicI64,
}

impl RequestContext {
    pub fn new(request_id: String, client_ip: String) -> Self {
        Self {
            request_id,
            client_ip,
            user_id: AtomicI64::new(-1),
        }
    }

    pub fn set_user_id(&self, user_id: i64) {
        self.user_id.store(user_id, Ordering::Relaxed);
    }

    pub fn user_id(&self) -> Option<i64> {
        match self.user_id.load(Ordering::Relaxed) {
            id if id >= 0 => Some(id),
            _ => None,
        }
    }
}

/// 32 lowercase hex characters, matching Go's `newRequestID`.
pub fn new_request_id() -> String {
    use rand::Rng;

    let mut bytes = [0u8; 16];
    let mut rng = rand::rng();
    rng.fill(&mut bytes);
    let mut out = String::with_capacity(32);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Resolve the client IP. Forwarded headers are honored only when the direct
/// peer is one of Gin's trusted proxies (`127.0.0.1` or `172.16.0.0/12`). When
/// there is no peer address at all (Lambda adapters), the forwarded headers
/// are trusted because the platform sets them.
pub fn resolve_client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    let forwarded = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let real_ip = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);

    match peer {
        Some(peer) if is_trusted_proxy(peer.ip()) => forwarded
            .or(real_ip)
            .unwrap_or_else(|| peer.ip().to_string()),
        Some(peer) => peer.ip().to_string(),
        None => forwarded.or(real_ip).unwrap_or_default(),
    }
}

/// Gin's configured trusted proxies: `127.0.0.1` and `172.16.0.0/12`.
pub fn is_trusted_proxy(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4 == Ipv4Addr::new(127, 0, 0, 1)
                || (v4.octets()[0] == 172 && (16..=31).contains(&v4.octets()[1]))
        }
        // Gin's configured proxy list has no IPv6 entries.
        IpAddr::V6(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(*name, HeaderValue::from_str(value).unwrap());
        }
        map
    }

    #[test]
    fn request_ids_are_32_lowercase_hex_chars() {
        let id = new_request_id();
        assert_eq!(id.len(), 32);
        assert!(
            id.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_ne!(id, new_request_id());
    }

    #[test]
    fn forwarded_headers_only_trusted_from_proxies() {
        let map = headers(&[("x-forwarded-for", "203.0.113.9, 10.0.0.1")]);
        let trusted = Some(SocketAddr::from(([127, 0, 0, 1], 1234)));
        assert_eq!(resolve_client_ip(&map, trusted), "203.0.113.9");

        let docker = Some(SocketAddr::from(([172, 18, 0, 2], 1234)));
        assert_eq!(resolve_client_ip(&map, docker), "203.0.113.9");

        let untrusted = Some(SocketAddr::from(([198, 51, 100, 4], 1234)));
        assert_eq!(resolve_client_ip(&map, untrusted), "198.51.100.4");
    }

    #[test]
    fn x_real_ip_is_the_fallback() {
        let map = headers(&[("x-real-ip", "198.51.100.7")]);
        let trusted = Some(SocketAddr::from(([127, 0, 0, 1], 1)));
        assert_eq!(resolve_client_ip(&map, trusted), "198.51.100.7");
    }

    #[test]
    fn no_peer_trusts_forwarded_headers() {
        let map = headers(&[("x-forwarded-for", "198.51.100.8")]);
        assert_eq!(resolve_client_ip(&map, None), "198.51.100.8");
        assert_eq!(resolve_client_ip(&HeaderMap::new(), None), "");
    }
}
