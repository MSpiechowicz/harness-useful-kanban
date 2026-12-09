//! Who may call the daemon: the `Host` check, the token (bearer header or session cookie) and the CSRF header.
//!
//! The token is checked on every `/api` route, also on localhost, except `POST /api/session`, which is how the board
//! trades the token for a session cookie. The cookie holds a random session id, never the token: the daemon keeps
//! only the SHA-256 hash of the id (in the database), so a session can be revoked and outlives a restart. The bearer
//! header accepts only the token and the cookie only a live session. A request that sends an `Authorization` header
//! is judged by it alone.
//!
//! The MCP server at `/mcp` takes the bearer token only (no cookie) and refuses a foreign `Origin` — one that does
//! not name this machine on the port the daemon listens on. The bearer is the
//! board token, which unlocks every tool, or a job's scoped token (design 6), which unlocks only that job's `task_*`
//! tools while the job is open. The runner socket at `/runner` takes the board token only too, and refuses any
//! `Origin`: a runner is no browser. The webhook endpoint at `/webhooks/<forge>` takes no token — the forge's
//! signature verifies the call — but it refuses a foreign `Origin` the same way: a browser page cannot forge one.

use std::fmt::Write as _;
use std::net::SocketAddr;

use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, COOKIE, HOST, ORIGIN};
use axum::http::{HeaderMap, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};

use crate::api::ApiError;
use crate::mcp;
use crate::runner;
use crate::state::AppState;
use crate::store::Store;
use crate::token;

/// The session cookie's name.
pub const COOKIE_NAME: &str = "harness_kanban";

/// What a bearer token on `/mcp` unlocked (design 6): the board token gives the caller every tool; a job's scoped
/// token gives only that job's `task_*` tools. Decided in [`guard_mcp`], read by the MCP entry handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpScope {
    /// The board token: every tool, logged as `mcp`.
    Master,
    /// A job's scoped token: only that job's task tools, logged as `job#<id>`.
    Job(i64),
}

/// How long a session lasts, in seconds (the cookie's `Max-Age`).
pub const SESSION_SECONDS: i64 = 30 * 24 * 60 * 60;

/// A session id is this many hex characters (32 random bytes).
const SESSION_ID_LEN: usize = 64;

/// A state-changing request that is signed in by cookie must carry this header with the value `1`. A page on another
/// site cannot add a custom header without a CORS preflight, which the daemon never allows.
pub const CSRF_HEADER: &str = "x-harness-kanban";

/// The host names that always reach the daemon: it only listens on this machine.
const LOOPBACK_HOSTS: [&str; 3] = ["localhost", "127.0.0.1", "::1"];

/// The token and the address the daemon is bound to.
pub struct Auth {
    token: String,
    listen_host: String,
    listen_port: u16,
}

impl std::fmt::Debug for Auth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Auth").finish_non_exhaustive()
    }
}

/// How a request proved the token.
#[derive(Debug, PartialEq, Eq)]
enum Credential {
    Missing,
    Wrong,
    Bearer,
    Cookie,
}

impl Auth {
    pub fn new(token: String, listen: SocketAddr) -> Self {
        Self {
            token,
            listen_host: listen.ip().to_string(),
            listen_port: listen.port(),
        }
    }

    /// True when `candidate` is the token (compared in constant time).
    pub fn accepts(&self, candidate: &str) -> bool {
        token::matches(candidate, &self.token)
    }

    /// True when the `Host` header names this machine or the address the daemon listens on. It is the defence against
    /// DNS rebinding, where another site's name resolves to 127.0.0.1.
    fn host_allowed(&self, headers: &HeaderMap) -> bool {
        let Some(host) = headers.get(HOST).and_then(|value| value.to_str().ok()) else {
            return false;
        };

        let Some(name) = host_name(host) else {
            return false;
        };

        self.name_allowed(name)
    }

    /// True when every `Origin` header of the request names this machine or the listen address. A request without
    /// one (a command-line client) passes; `Origin: null`, which a sandboxed page or a redirect sends, does not, and
    /// neither does a scheme other than `http` or `https` (an extension page, for example).
    fn origin_allowed(&self, headers: &HeaderMap) -> bool {
        headers.get_all(ORIGIN).iter().all(|value| {
            let name = value
                .to_str()
                .ok()
                .and_then(|origin| origin.split_once("://"))
                .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
                .and_then(|(_, authority)| host_name(authority));

            name.is_some_and(|name| self.name_allowed(name))
        })
    }

    /// The `/mcp` rule for a present `Origin`: it must name this machine on the port the daemon listens on, so only
    /// a page served by the daemon itself (or a client that sends none, like a CLI) passes — a page on another
    /// local port is a different local app, not an MCP client of this daemon. `Origin: null` and non-http schemes
    /// are refused as in [`Auth::origin_allowed`].
    fn mcp_origin_allowed(&self, headers: &HeaderMap) -> bool {
        headers.get_all(ORIGIN).iter().all(|value| {
            let Some((scheme, authority)) = value
                .to_str()
                .ok()
                .and_then(|origin| origin.split_once("://"))
                .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
            else {
                return false;
            };

            let Some(name) = host_name(authority) else {
                return false;
            };

            // An origin without a port means the scheme's default port.
            let default_port = if scheme.eq_ignore_ascii_case("https") { 443 } else { 80 };
            let port = authority_port(authority).unwrap_or(default_port);

            port == self.listen_port && self.name_allowed(name)
        })
    }

    fn name_allowed(&self, name: &str) -> bool {
        LOOPBACK_HOSTS.iter().any(|allowed| name.eq_ignore_ascii_case(allowed))
            || name.eq_ignore_ascii_case(&self.listen_host)
    }

    /// True when the request carries the token as a bearer header; a cookie never counts.
    pub fn has_bearer(&self, headers: &HeaderMap) -> bool {
        headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(bearer_token)
            .is_some_and(|candidate| self.accepts(candidate))
    }

    async fn credential(&self, headers: &HeaderMap, store: &Store) -> Credential {
        if let Some(value) = headers.get(AUTHORIZATION) {
            let candidate = value.to_str().ok().and_then(bearer_token);

            return match candidate {
                Some(candidate) if self.accepts(candidate) => Credential::Bearer,
                _ => Credential::Wrong,
            };
        }

        let ids = session_ids(headers);

        if ids.is_empty() {
            return Credential::Missing;
        }

        for id in ids {
            // Looked up by hash: no comparison of the raw id with a stored one.
            match store.session_is_valid(hash_session_id(id)).await {
                Ok(true) => return Credential::Cookie,
                Ok(false) => {}
                // Fails closed, but leaves a trace: a broken store must not look like a signed-out user silently.
                Err(error) => tracing::error!("session lookup failed: {error}"),
            }
        }

        Credential::Wrong
    }
}

/// A new random session id: 32 random bytes as 64 hex characters.
pub fn new_session_id() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; SESSION_ID_LEN / 2];
    getrandom::fill(&mut bytes)?;

    Ok(hex(&bytes))
}

/// What the database stores for a session id: its SHA-256 as hex. Text that is no session id is hashed as it is.
pub fn hash_session_id(id: &str) -> String {
    hex(&Sha256::digest(id.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            write!(text, "{byte:02x}").expect("writing to a String cannot fail");
            text
        })
}

/// The values of the session cookie in the request that look like a session id.
pub fn session_ids(headers: &HeaderMap) -> Vec<&str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter(|(name, value)| *name == COOKIE_NAME && is_session_id(value))
        .map(|(_, value)| value)
        .collect()
}

fn is_session_id(text: &str) -> bool {
    text.len() == SESSION_ID_LEN && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The cookie that signs the browser in, holding the session id.
pub fn session_cookie(session_id: &str) -> String {
    format!("{COOKIE_NAME}={session_id}; Path=/; HttpOnly; SameSite=Strict; Max-Age={SESSION_SECONDS}")
}

/// The cookie that ends the session.
pub fn clearing_cookie() -> String {
    format!("{COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0")
}

/// Runs before every handler: refuses a foreign `Host`, an `/mcp` or `/runner` request that is not a bearer-token call
/// from this machine, and an `/api` request without the token or, signed in by cookie, without the CSRF header.
pub async fn guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if !state.auth.host_allowed(request.headers()) {
        return ApiError::Forbidden("this host name is not allowed").into_response();
    }

    if mcp::is_mcp_path(request.uri().path()) {
        return guard_mcp(&state, request, next).await;
    }

    if runner::is_runner_path(request.uri().path()) {
        return guard_runner(&state, request, next).await;
    }

    // A webhook carries no token: the forge's signature is the credential. A browser page on another site must not
    // be able to POST one either, so a present `Origin` has to name this machine (a forge's server sends none).
    if crate::webhooks::is_webhook_path(request.uri().path()) {
        if !state.auth.origin_allowed(request.headers()) {
            return ApiError::Forbidden("this origin is not allowed").into_response();
        }

        return next.run(request).await;
    }

    if !needs_token(&request) {
        return next.run(request).await;
    }

    match state.auth.credential(request.headers(), &state.store).await {
        Credential::Bearer => {}
        Credential::Cookie => {
            if !is_read_only(request.method()) && !has_csrf_header(request.headers()) {
                return ApiError::Forbidden("a cookie-authenticated change needs the X-Harness-Kanban header")
                    .into_response();
            }
        }
        Credential::Missing | Credential::Wrong => return ApiError::Unauthorized.into_response(),
    }

    next.run(request).await
}

/// The `/mcp` checks: a present `Origin` must be this machine on the listen port (a browser page on another site —
/// or on another local port — is no MCP client of this daemon), and the token must come as a bearer header. A
/// session cookie is refused: MCP clients are not browsers, and a cookie is what a cross-site request would carry.
/// The bearer is the board token or one job's scoped token (design 6); which one decides the [`McpScope`] the
/// request continues with.
async fn guard_mcp(state: &AppState, mut request: Request, next: Next) -> Response {
    if !state.auth.mcp_origin_allowed(request.headers()) {
        return ApiError::Forbidden("this origin is not allowed").into_response();
    }

    let candidate = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(bearer_token);

    let Some(candidate) = candidate else {
        return ApiError::Unauthorized.into_response();
    };

    let scope = if state.auth.accepts(candidate) {
        McpScope::Master
    } else {
        match state.store.job_token_job(candidate).await {
            Ok(Some(job_id)) => McpScope::Job(job_id),
            // Fails closed, but leaves a trace: a broken store must not look like a wrong token silently.
            Ok(None) => return ApiError::Unauthorized.into_response(),
            Err(error) => {
                tracing::error!("job token lookup failed: {error}");

                return ApiError::Unauthorized.into_response();
            }
        }
    };

    request.extensions_mut().insert(scope);

    next.run(request).await
}

/// The `/runner` checks: no `Origin` at all (a browser always sends one on a WebSocket, and a page on any site, this
/// one included, must not drive a runner connection), and the token as a bearer header, never a cookie.
async fn guard_runner(state: &AppState, request: Request, next: Next) -> Response {
    if request.headers().contains_key(ORIGIN) {
        return ApiError::Forbidden("a runner connection must not send an Origin").into_response();
    }

    if !state.auth.has_bearer(request.headers()) {
        return ApiError::Unauthorized.into_response();
    }

    next.run(request).await
}

/// True for `/api` routes other than the sign-in.
fn needs_token(request: &Request) -> bool {
    let path = request.uri().path();
    let is_api = path == "/api" || path.starts_with("/api/");
    let is_sign_in = request.method() == Method::POST && path == "/api/session";

    is_api && !is_sign_in
}

fn is_read_only(method: &Method) -> bool {
    method == Method::GET || method == Method::HEAD
}

fn has_csrf_header(headers: &HeaderMap) -> bool {
    headers.get(CSRF_HEADER).is_some_and(|value| value.as_bytes() == b"1")
}

/// The token of `Bearer <token>` (the scheme is case-insensitive).
fn bearer_token(value: &str) -> Option<&str> {
    let (scheme, token) = value.split_once(' ')?;

    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
}

/// The port of an authority (`host:port`, `[::1]:port`), when it names a valid one.
fn authority_port(value: &str) -> Option<u16> {
    let port = match value.strip_prefix('[') {
        Some(rest) => rest.split_once(']')?.1.strip_prefix(':')?,
        None => value.split_once(':')?.1,
    };

    port.parse().ok()
}

/// The host of a `Host` header without its port; `None` when the header is not `host` or `host:port`.
/// An IPv6 address comes in brackets (`[::1]:4327`) and is returned without them.
fn host_name(value: &str) -> Option<&str> {
    let (name, port) = match value.strip_prefix('[') {
        Some(rest) => {
            let (name, after) = rest.split_once(']')?;
            let port = match after {
                "" => None,
                _ => Some(after.strip_prefix(':')?),
            };

            (name, port)
        }
        None => match value.split_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (value, None),
        },
    };

    let port_ok = port.is_none_or(|port| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()));

    (port_ok && !name.is_empty()).then_some(name)
}
