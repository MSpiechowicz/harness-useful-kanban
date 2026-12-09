//! Serves the embedded board. These files need no token.
//!
//! `/assets/*` is content-hashed and cached for good, everything else is revalidated. A GET for anything else that is
//! not under `/api`, `/mcp` or `/.well-known` gets `index.html`, so the board's own routes load on a reload; an
//! unknown `/api`, `/mcp` or `/.well-known` path gets a JSON 404 (`/.well-known/*` is reserved by RFC 8615 and
//! never a board route — some MCP clients probe it for OAuth discovery after a 401, and a board page there
//! confuses them).

use axum::http::header::{ALLOW, CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};

use crate::WEB;
use crate::api::ApiError;
use crate::mcp;

const INDEX: &str = "index.html";
const ASSETS_PREFIX: &str = "assets/";

const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const NO_CACHE: &str = "no-cache";

/// The router's fallback: the board's files, or a 404 for the API and the MCP server.
pub async fn serve(method: Method, uri: Uri) -> Response {
    let path = uri.path();

    if path == "/api" || path.starts_with("/api/") || mcp::is_mcp_path(path) {
        return ApiError::NotFound.into_response();
    }

    if path == "/.well-known" || path.starts_with("/.well-known/") {
        return ApiError::NotFound.into_response();
    }

    if method != Method::GET && method != Method::HEAD {
        return (StatusCode::METHOD_NOT_ALLOWED, [(ALLOW, "GET, HEAD")]).into_response();
    }

    let name = path.trim_start_matches('/');

    if is_safe(name)
        && let Some(file) = WEB.get_file(name)
    {
        return file_response(name, file.contents());
    }

    // A missing hashed asset is a 404, not the board's page: a stale page asking for an old build must not get HTML.
    if name.starts_with(ASSETS_PREFIX) {
        return StatusCode::NOT_FOUND.into_response();
    }

    match WEB.get_file(INDEX) {
        Some(index) => file_response(INDEX, index.contents()),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// True for a relative path made of plain segments: nothing that climbs out of the embedded folder.
/// The files are looked up by exact name in the embedded tree, so this only closes off odd names.
fn is_safe(name: &str) -> bool {
    !name.is_empty()
        && name
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != ".." && !segment.contains(['\\', '\0']))
}

fn file_response(name: &str, contents: &'static [u8]) -> Response {
    let cache = if name.starts_with(ASSETS_PREFIX) {
        IMMUTABLE
    } else {
        NO_CACHE
    };

    (
        [
            (CONTENT_TYPE, HeaderValue::from_static(content_type(name))),
            (CACHE_CONTROL, HeaderValue::from_static(cache)),
        ],
        contents,
    )
        .into_response()
}

fn content_type(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map(|(_, extension)| extension).unwrap_or("");

    match extension {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}
