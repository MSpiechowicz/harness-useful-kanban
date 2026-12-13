//! Images for tickets: the board uploads one (also before the ticket exists) and links it from the ticket's Markdown
//! as `![alt](/api/attachments/<id>)`; the browser and the MCP tool `ticket_attachment` read it back by id.
//!
//! Only PNG, JPEG, GIF and WebP are taken, and the bytes must start the way the declared type says: an upload is never
//! served under a type it is not. SVG is out on purpose, as it can carry script.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{FromRequest, Path, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

use super::{ApiError, parse_id};
use crate::state::AppState;

/// The largest image, in bytes: the body limit of the upload route (the other routes keep the small global one).
pub const MAX_BYTES: usize = 10 * 1024 * 1024;

/// The image types taken, as the `Content-Type` of the upload.
const TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// `POST /api/attachments`: the raw image as the body, its type as `Content-Type`. 201 with
/// `{id, url, content_type, size}`; 415 for another type, 413 past [`MAX_BYTES`], 400 when the bytes are no such image.
pub async fn upload(State(state): State<AppState>, request: Request) -> Result<Response, ApiError> {
    let content_type = declared_type(request.headers()).ok_or(ApiError::UnsupportedImageType)?;

    let bytes = Bytes::from_request(request, &state).await.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError::PayloadTooLarge
        } else {
            ApiError::invalid("the request body could not be read")
        }
    })?;

    if bytes.is_empty() {
        return Err(ApiError::invalid("the image is empty"));
    }

    if !has_signature(content_type, &bytes) {
        return Err(ApiError::invalid(format!("the body is not a {content_type} image")));
    }

    let info = state
        .store
        .add_attachment(content_type.to_owned(), bytes.to_vec())
        .await?;

    Ok((StatusCode::CREATED, Json(info)).into_response())
}

/// `GET /api/attachments/{id}`: the image, as it was uploaded. A browser may keep it for good: an attachment never
/// changes, and the cache stays private because the answer needed a sign-in.
pub async fn show(State(state): State<AppState>, Path(id): Path<String>) -> Result<Response, ApiError> {
    let attachment = state.store.attachment(parse_id(&id)?).await?;

    // The type was checked on the way in, so it is a valid header value; anything else is a broken row.
    let content_type = HeaderValue::from_str(&attachment.content_type).map_err(|_| ApiError::Internal)?;

    let headers = [
        (CONTENT_TYPE, content_type),
        (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
        (
            CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=31536000, immutable"),
        ),
        (CONTENT_DISPOSITION, HeaderValue::from_static("inline")),
    ];

    Ok((headers, attachment.data).into_response())
}

/// The allowed image type the request declares, without parameters and in lower case.
fn declared_type(headers: &HeaderMap) -> Option<&'static str> {
    let value = headers.get(CONTENT_TYPE)?.to_str().ok()?;
    let essence = value.split(';').next().unwrap_or_default().trim();

    TYPES.into_iter().find(|allowed| essence.eq_ignore_ascii_case(allowed))
}

/// Whether `data` starts the way an image of `content_type` does.
fn has_signature(content_type: &str, data: &[u8]) -> bool {
    match content_type {
        "image/png" => data.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => data.starts_with(&[0xFF, 0xD8, 0xFF]),
        "image/gif" => data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a"),
        // A RIFF container whose form type, after the 4-byte length, is WEBP.
        "image/webp" => data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP",
        _ => false,
    }
}
