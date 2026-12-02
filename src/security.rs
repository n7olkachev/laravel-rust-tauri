//! Security layer protecting the embedded loopback Laravel HTTP server.
//!
//! Because the desktop WebView talks to Laravel over `http://127.0.0.1:<port>`, another local
//! process or a malicious webpage opened in the user's browser could otherwise probe or CSRF
//! the loopback port. [`DesktopGuard`] prevents this with four layered defenses:
//!
//! 1. **Per-launch CSPRNG secret ([`LaunchToken`]):** 256 bits of OS entropy generated at startup.
//! 2. **Bootstrap cookie exchange (`/__tauri/bootstrap`):** Every window opens with the launch
//!    token in its bootstrap URL. The guard verifies the token in constant time, sets an
//!    `HttpOnly; SameSite=Lax; Path=/` cookie (`__laravel_tauri_session`), and redirects (`302`)
//!    to the sanitized relative route. Subsequent page loads, form posts, Inertia requests, SSE
//!    streams, and Reverb WebSockets authenticate automatically via that cookie (or via the
//!    `X-Laravel-Tauri-Token` request header).
//! 3. **Strict `Host` and `Origin` checks:** Requests whose `Host` header does not match the
//!    bound loopback authority, or whose `Origin` header (when present) does not match the bound
//!    origin, are rejected with `403 Forbidden`.
//! 4. **Transport secret isolation:** Before forwarding an authenticated request to Laravel's
//!    router, the guard strips `__laravel_tauri_session` from the `Cookie` header and removes
//!    `X-Laravel-Tauri-Token`, so Laravel's `EncryptCookies` never tries to decrypt it and user
//!    handlers or logs never accidentally expose it.

use std::convert::Infallible;
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use axum::body::Body;
use axum::extract::Request;
use axum::response::{IntoResponse, Response};
use http::{HeaderValue, Method, StatusCode, header};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use tower::{Layer, Service};

use crate::error::{Result, TauriError};

/// Path used by newly opened Tauri windows to exchange the launch token for an `HttpOnly` cookie.
pub const BOOTSTRAP_PATH: &str = "/__tauri/bootstrap";

/// Cookie set by [`BOOTSTRAP_PATH`] and verified on every subsequent request.
pub const SESSION_COOKIE: &str = "__laravel_tauri_session";

/// Alternative request header accepted in place of [`SESSION_COOKIE`].
pub const TOKEN_HEADER: &str = "x-laravel-tauri-token";

/// Cryptographically random per-launch secret authenticating the WebView to the localhost server.
#[derive(Clone)]
pub struct LaunchToken(Arc<str>);

impl LaunchToken {
    /// Generate a fresh 256-bit (64-hex-character) token from the OS CSPRNG.
    pub fn generate() -> Result<Self> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|err| TauriError::Random(err.to_string()))?;
        let mut hex = String::with_capacity(64);
        for byte in bytes {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
        }
        Ok(Self(Arc::from(hex)))
    }

    /// Construct a token from a known string (primarily for deterministic tests).
    #[must_use]
    pub fn from_secret(secret: impl Into<String>) -> Self {
        Self(Arc::from(secret.into()))
    }

    /// The raw token string. Avoid logging this value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Constant-time comparison against an untrusted candidate string.
    #[must_use]
    pub fn matches(&self, candidate: &str) -> bool {
        constant_time_eq(self.0.as_bytes(), candidate.as_bytes())
    }
}

impl fmt::Debug for LaunchToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LaunchToken([REDACTED])")
    }
}

/// Build the initial bootstrap URL that authenticates a window and redirects it to `target_path`.
#[must_use]
pub fn bootstrap_url(base_url: &str, token: &LaunchToken, target_path: &str) -> String {
    let base = base_url.trim_end_matches('/');
    let next = sanitize_next_path(target_path);
    let encoded_next = utf8_percent_encode(&next, NON_ALPHANUMERIC);
    format!("{base}{BOOTSTRAP_PATH}?token={}&next={encoded_next}", token.as_str())
}

/// Normalize a relative redirect target and reject open-redirect payloads.
///
/// Only same-origin relative paths starting with a single `/` (and no backslashes or ASCII control
/// characters) are permitted. Anything else falls back to `"/"`.
#[must_use]
pub fn sanitize_next_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !trimmed.starts_with('/')
        || trimmed.starts_with("//")
        || trimmed.starts_with("/\\")
        || trimmed.contains('\\')
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return "/".to_owned();
    }
    trimmed.to_owned()
}

/// Tower layer wrapping a Laravel `axum::Router` with [`DesktopGuard`].
#[derive(Clone, Debug)]
pub struct DesktopGuardLayer {
    config: Arc<GuardConfig>,
}

#[derive(Debug)]
struct GuardConfig {
    authority: String,
    origin: String,
    token: LaunchToken,
}

impl DesktopGuardLayer {
    /// Create a guard locked to the given bound loopback socket address and launch token.
    #[must_use]
    pub fn new(addr: SocketAddr, token: LaunchToken) -> Self {
        let authority = format!("{}:{}", addr.ip(), addr.port());
        let origin = format!("http://{authority}");
        Self {
            config: Arc::new(GuardConfig {
                authority,
                origin,
                token,
            }),
        }
    }
}

impl<S> Layer<S> for DesktopGuardLayer {
    type Service = DesktopGuard<S>;

    fn layer(&self, inner: S) -> Self::Service {
        DesktopGuard {
            inner,
            config: Arc::clone(&self.config),
        }
    }
}

/// Tower service enforcing loopback host, origin, and per-launch token authentication.
#[derive(Clone, Debug)]
pub struct DesktopGuard<S> {
    inner: S,
    config: Arc<GuardConfig>,
}

impl<S> Service<Request> for DesktopGuard<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = std::result::Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<std::result::Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut request: Request) -> Self::Future {
        let config = Arc::clone(&self.config);
        let mut inner = self.inner.clone();

        Box::pin(async move {
            // 1. Validate `Host` header (blocks DNS rebinding).
            if let Some(host) = request.headers().get(header::HOST) {
                let Ok(host_str) = host.to_str() else {
                    return Ok(forbidden("invalid Host header"));
                };
                if !host_str.eq_ignore_ascii_case(&config.authority) {
                    return Ok(forbidden("untrusted Host header"));
                }
            }

            // 2. Validate `Origin` header when present (blocks cross-origin browser probing/CSRF).
            if let Some(origin) = request.headers().get(header::ORIGIN) {
                let Ok(origin_str) = origin.to_str() else {
                    return Ok(forbidden("invalid Origin header"));
                };
                if !origin_str.eq_ignore_ascii_case(&config.origin) {
                    return Ok(forbidden("untrusted Origin header"));
                }
            }

            // 3. Handle the bootstrap cookie exchange endpoint.
            if request.uri().path() == BOOTSTRAP_PATH {
                if !matches!(*request.method(), Method::GET | Method::HEAD) {
                    return Ok((StatusCode::METHOD_NOT_ALLOWED, "method not allowed").into_response());
                }
                return Ok(handle_bootstrap(&request, &config));
            }

            // 4. Authenticate via `X-Laravel-Tauri-Token` header or `__laravel_tauri_session` cookie.
            let header_authed = request
                .headers()
                .get(TOKEN_HEADER)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|candidate| config.token.matches(candidate));

            let cookie_authed = extract_cookie(request.headers(), SESSION_COOKIE)
                .is_some_and(|candidate| config.token.matches(&candidate));

            if !header_authed && !cookie_authed {
                return Ok(forbidden("missing or invalid desktop launch token"));
            }

            // 5. Strip internal transport credentials before forwarding into Laravel.
            request.headers_mut().remove(TOKEN_HEADER);
            strip_cookie(request.headers_mut(), SESSION_COOKIE);

            let mut response = match inner.call(request).await {
                Ok(response) => response,
                Err(never) => match never {},
            };
            response
                .headers_mut()
                .entry(header::REFERRER_POLICY)
                .or_insert(HeaderValue::from_static("same-origin"));
            Ok(response)
        })
    }
}

fn handle_bootstrap(request: &Request, config: &GuardConfig) -> Response {
    let query = request.uri().query().unwrap_or_default();
    let mut provided_token: Option<String> = None;
    let mut next_raw: Option<String> = None;

    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let decoded = percent_decode_str(value).decode_utf8_lossy().into_owned();
        match key {
            "token" => provided_token = Some(decoded),
            "next" => next_raw = Some(decoded),
            _ => {}
        }
    }

    let Some(token) = provided_token else {
        return forbidden("missing bootstrap token");
    };
    if !config.token.matches(&token) {
        return forbidden("invalid bootstrap token");
    }

    let location = sanitize_next_path(next_raw.as_deref().unwrap_or("/"));
    let cookie_value = format!(
        "{SESSION_COOKIE}={}; HttpOnly; SameSite=Lax; Path=/",
        config.token.as_str()
    );

    let mut response = Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, location)
        .header(header::SET_COOKIE, cookie_value)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::REFERRER_POLICY, "no-referrer")
        .body(Body::empty())
        .expect("bootstrap redirect is a valid HTTP response");
    response
        .headers_mut()
        .insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    response
}

fn forbidden(reason: &'static str) -> Response {
    (StatusCode::FORBIDDEN, [(header::CACHE_CONTROL, "no-store")], reason).into_response()
}

fn extract_cookie(headers: &http::HeaderMap, name: &str) -> Option<String> {
    for value in headers.get_all(header::COOKIE) {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for part in raw.split(';') {
            let Some((k, v)) = part.trim().split_once('=') else {
                continue;
            };
            if k.trim() == name {
                return Some(v.trim().to_owned());
            }
        }
    }
    None
}

fn strip_cookie(headers: &mut http::HeaderMap, name: &str) {
    let kept: Vec<String> = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|raw| raw.split(';'))
        .map(str::trim)
        .filter(|pair| !pair.is_empty() && pair.split_once('=').is_none_or(|(k, _)| k.trim() != name))
        .map(ToOwned::to_owned)
        .collect();

    headers.remove(header::COOKIE);
    if !kept.is_empty()
        && let Ok(joined) = HeaderValue::from_str(&kept.join("; "))
    {
        headers.insert(header::COOKIE, joined);
    }
}

/// Constant-time byte slice equality.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_token_is_random_and_redacted_in_debug() {
        let a = LaunchToken::generate().unwrap();
        let b = LaunchToken::generate().unwrap();
        assert_eq!(a.as_str().len(), 64);
        assert_ne!(a.as_str(), b.as_str());
        assert!(a.matches(a.as_str()));
        assert!(!a.matches(b.as_str()));
        assert!(!a.matches("short"));
        assert_eq!(format!("{a:?}"), "LaunchToken([REDACTED])");
    }

    #[test]
    fn sanitize_next_path_rejects_open_redirects() {
        assert_eq!(sanitize_next_path("/notes/42?tab=edit"), "/notes/42?tab=edit");
        assert_eq!(sanitize_next_path(""), "/");
        assert_eq!(sanitize_next_path("https://evil.example"), "/");
        assert_eq!(sanitize_next_path("//evil.example"), "/");
        assert_eq!(sanitize_next_path("/\\evil.example"), "/");
        assert_eq!(sanitize_next_path("/ok\r\nSet-Cookie: bad=1"), "/");
    }

    #[test]
    fn strip_cookie_preserves_laravel_cookies() {
        let mut headers = http::HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("laravel_session=abc; __laravel_tauri_session=secret; XSRF-TOKEN=xyz"),
        );
        strip_cookie(&mut headers, SESSION_COOKIE);
        assert_eq!(
            headers.get(header::COOKIE).unwrap().to_str().unwrap(),
            "laravel_session=abc; XSRF-TOKEN=xyz"
        );
    }

    #[test]
    fn strip_cookie_removes_header_when_only_transport_cookie_was_present() {
        let mut headers = http::HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("__laravel_tauri_session=secret"),
        );
        strip_cookie(&mut headers, SESSION_COOKIE);
        assert!(headers.get(header::COOKIE).is_none());
    }
}
