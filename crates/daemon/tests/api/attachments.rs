//! Images for tickets: the upload, what it refuses, and the bytes coming back as they went in.

use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE, COOKIE, X_CONTENT_TYPE_OPTIONS};
use axum::http::request::Builder;
use axum::http::{Request, Response, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};

use crate::support::{Daemon, authed, json_body, request, without_body};

const MAX_BYTES: usize = 10 * 1024 * 1024;

/// The bytes of an image of `content_type` that start the way the type says, padded to `len` bytes.
fn image(content_type: &str, len: usize) -> Vec<u8> {
    let mut bytes = match content_type {
        "image/png" => b"\x89PNG\r\n\x1a\n".to_vec(),
        "image/jpeg" => vec![0xFF, 0xD8, 0xFF, 0xE0],
        "image/gif" => b"GIF89a".to_vec(),
        "image/webp" => b"RIFF\x24\x00\x00\x00WEBPVP8 ".to_vec(),
        other => panic!("no signature for {other}"),
    };

    // Not a real picture, but distinct bytes, so a copy that mangles them shows.
    let mut next = 0u8;
    while bytes.len() < len {
        bytes.push(next);
        next = next.wrapping_add(7);
    }

    bytes
}

fn upload_with(builder: Builder, content_type: Option<&str>, body: Vec<u8>) -> Request<Body> {
    let builder = match content_type {
        Some(content_type) => builder.header(CONTENT_TYPE, content_type),
        None => builder,
    };

    builder.body(Body::from(body)).unwrap()
}

fn upload(content_type: &str, body: Vec<u8>) -> Request<Body> {
    upload_with(authed("POST", "/api/attachments"), Some(content_type), body)
}

async fn bytes_of(response: Response<Body>) -> Vec<u8> {
    response.into_body().collect().await.unwrap().to_bytes().to_vec()
}

#[tokio::test]
async fn an_uploaded_image_comes_back_byte_for_byte_with_its_type_and_cache_headers() {
    let daemon = Daemon::new();

    for content_type in ["image/png", "image/jpeg", "image/gif", "image/webp"] {
        let picture = image(content_type, 300);

        let response = daemon.send(upload(content_type, picture.clone())).await;
        assert_eq!(response.status(), StatusCode::CREATED, "{content_type}");

        let created = json_body(response).await;
        let id = created["id"].as_i64().unwrap();

        assert_eq!(
            created,
            json!({ "id": id, "url": format!("/api/attachments/{id}"), "content_type": content_type, "size": 300 })
        );

        let response = daemon
            .send(without_body(authed("GET", created["url"].as_str().unwrap())))
            .await;
        assert_eq!(response.status(), StatusCode::OK);

        let headers = response.headers();
        assert_eq!(headers.get(CONTENT_TYPE).unwrap(), content_type);
        assert_eq!(headers.get(X_CONTENT_TYPE_OPTIONS).unwrap(), "nosniff");
        assert_eq!(
            headers.get(CACHE_CONTROL).unwrap(),
            "private, max-age=31536000, immutable"
        );
        assert_eq!(headers.get(CONTENT_DISPOSITION).unwrap(), "inline");

        assert_eq!(bytes_of(response).await, picture, "{content_type}");
    }
}

#[tokio::test]
async fn the_type_may_carry_parameters_and_any_case() {
    let daemon = Daemon::new();

    let response = daemon
        .send(upload("Image/PNG; charset=binary", image("image/png", 20)))
        .await;

    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(json_body(response).await["content_type"], "image/png");
}

#[tokio::test]
async fn the_browser_uploads_with_its_cookie_and_the_csrf_header_and_shows_the_image_with_the_cookie_alone() {
    let daemon = Daemon::new();
    let session = daemon.sign_in().await;
    let cookie = format!("harness_kanban={session}");
    let picture = image("image/png", 64);

    let without_csrf = upload_with(
        request("POST", "/api/attachments").header(COOKIE, &cookie),
        Some("image/png"),
        picture.clone(),
    );
    assert_eq!(daemon.send(without_csrf).await.status(), StatusCode::FORBIDDEN);

    let with_csrf = upload_with(
        request("POST", "/api/attachments")
            .header(COOKIE, &cookie)
            .header("x-harness-kanban", "1"),
        Some("image/png"),
        picture.clone(),
    );
    let response = daemon.send(with_csrf).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let url = json_body(response).await["url"].as_str().unwrap().to_owned();

    // An <img src> sends the cookie and nothing else.
    let shown = daemon
        .send(without_body(request("GET", &url).header(COOKIE, &cookie)))
        .await;
    assert_eq!(shown.status(), StatusCode::OK);
    assert_eq!(bytes_of(shown).await, picture);
}

#[tokio::test]
async fn a_type_that_is_not_one_of_the_four_images_is_a_415() {
    let daemon = Daemon::new();

    for declared in [
        Some("text/plain"),
        Some("application/json"),
        Some("application/octet-stream"),
        Some("image/svg+xml"),
        Some("image/bmp"),
        Some("image/pngx"),
        None,
    ] {
        let response = daemon
            .send(upload_with(
                authed("POST", "/api/attachments"),
                declared,
                image("image/png", 40),
            ))
            .await;

        assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE, "{declared:?}");
        assert_eq!(json_body(response).await["error"], "unsupported_media_type");
    }
}

#[tokio::test]
async fn bytes_that_do_not_match_the_declared_type_are_a_400_and_store_nothing() {
    let daemon = Daemon::new();

    let jpeg_as_png = image("image/jpeg", 40);
    let png_as_webp = image("image/png", 40);
    let mut riff_without_webp = image("image/webp", 40);
    riff_without_webp[8..12].copy_from_slice(b"WAVE");

    for (declared, body) in [
        ("image/png", jpeg_as_png),
        ("image/webp", png_as_webp),
        ("image/webp", riff_without_webp),
        ("image/gif", b"GIF90a".to_vec()),
        ("image/png", b"<html><script>alert(1)</script></html>".to_vec()),
        ("image/png", Vec::new()),
    ] {
        let response = daemon.send(upload(declared, body)).await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{declared}");
        assert_eq!(json_body(response).await["error"], "invalid_request");
    }

    let missing = daemon.send(without_body(authed("GET", "/api/attachments/1"))).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn ten_mebibytes_pass_and_one_more_byte_is_a_413() {
    let daemon = Daemon::new();

    let response = daemon.send(upload("image/png", image("image/png", MAX_BYTES))).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(json_body(response).await["size"], MAX_BYTES);

    let response = daemon
        .send(upload("image/png", image("image/png", MAX_BYTES + 1)))
        .await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(json_body(response).await["error"], "payload_too_large");

    // The raised limit belongs to the upload alone: a JSON route still refuses a body that is only a little large.
    let big = json!({ "title": "x".repeat(70 * 1024) });
    let response = daemon
        .send(crate::support::with_json(authed("POST", "/api/tickets"), &big))
        .await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn both_routes_need_the_token() {
    let daemon = Daemon::new();

    let created = daemon.send(upload("image/png", image("image/png", 20))).await;
    assert_eq!(created.status(), StatusCode::CREATED);

    let post = upload_with(
        request("POST", "/api/attachments"),
        Some("image/png"),
        image("image/png", 20),
    );
    assert_eq!(daemon.send(post).await.status(), StatusCode::UNAUTHORIZED);

    let get = without_body(request("GET", "/api/attachments/1"));
    assert_eq!(daemon.send(get).await.status(), StatusCode::UNAUTHORIZED);

    let stale = without_body(request("GET", "/api/attachments/1").header(COOKIE, "harness_kanban=nope"));
    assert_eq!(daemon.send(stale).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_attachment_that_does_not_exist_is_a_404() {
    let daemon = Daemon::new();

    for path in ["/api/attachments/1", "/api/attachments/999", "/api/attachments/nope"] {
        let response = daemon.send(without_body(authed("GET", path))).await;

        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        assert_eq!(json_body(response).await["error"], "not_found");
    }
}

#[tokio::test]
async fn an_image_can_be_uploaded_before_its_ticket_and_linked_from_the_description() {
    let daemon = Daemon::new();

    let created = json_body(daemon.send(upload("image/png", image("image/png", 50))).await).await;
    let description = format!("Broken layout: ![screenshot]({})", created["url"].as_str().unwrap());

    let ticket = json_body(
        daemon
            .send(crate::support::with_json(
                authed("POST", "/api/tickets"),
                &json!({ "title": "Layout", "description": description }),
            ))
            .await,
    )
    .await;

    assert_eq!(ticket["description"], Value::String(description));
}
