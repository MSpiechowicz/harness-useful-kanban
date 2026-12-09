//! The embedded board's files and their caching. Only `/` returning HTML is assumed about the board's content.

use axum::http::StatusCode;
use axum::http::header::{ALLOW, CACHE_CONTROL, CONTENT_TYPE};
use harness_useful_kanban::WEB;
use serde_json::json;

use crate::support::{Daemon, authed, json_body, request, text_body, with_json, without_body};

fn embedded_asset() -> Option<String> {
    WEB.get_dir("assets")?
        .files()
        .next()
        .map(|file| format!("/{}", file.path().display()))
}

#[tokio::test]
async fn the_board_page_needs_no_token_and_is_revalidated() {
    let daemon = Daemon::new();

    for uri in ["/", "/index.html"] {
        let response = daemon.send(without_body(request("GET", uri))).await;

        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        assert!(
            response.headers()[CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        assert_eq!(response.headers()[CACHE_CONTROL], "no-cache");
    }
}

#[tokio::test]
async fn built_assets_are_cached_for_good_with_their_content_type() {
    let Some(uri) = embedded_asset() else {
        // The placeholder build has no assets; the board's build does.
        return;
    };
    let daemon = Daemon::new();

    let response = daemon.send(without_body(request("GET", &uri))).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CACHE_CONTROL], "public, max-age=31536000, immutable");

    let expected = if uri.ends_with(".js") {
        "text/javascript"
    } else if uri.ends_with(".css") {
        "text/css"
    } else {
        return;
    };
    assert!(response.headers()[CONTENT_TYPE].to_str().unwrap().starts_with(expected));
}

#[tokio::test]
async fn unknown_board_paths_load_the_page_and_a_missing_asset_is_a_404() {
    let daemon = Daemon::new();

    let index = text_body(daemon.send(without_body(request("GET", "/"))).await).await;

    let deep = daemon.send(without_body(request("GET", "/tickets/7"))).await;
    assert_eq!(deep.status(), StatusCode::OK);
    assert_eq!(deep.headers()[CACHE_CONTROL], "no-cache");
    assert_eq!(text_body(deep).await, index);

    let asset = daemon.send(without_body(request("GET", "/assets/gone-123.js"))).await;
    assert_eq!(asset.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn paths_that_climb_out_of_the_board_get_no_other_file() {
    let daemon = Daemon::new();
    let index = text_body(daemon.send(without_body(request("GET", "/"))).await).await;

    for uri in [
        "/../Cargo.toml",
        "/assets/../../Cargo.toml",
        "/%2e%2e/%2e%2e/etc/passwd",
        "/..%2f..%2fetc/passwd",
        "//etc/passwd",
        "/assets/%2e%2e/index.html",
    ] {
        let response = daemon.send(without_body(request("GET", uri))).await;
        let status = response.status();
        let body = text_body(response).await;

        assert!(
            status == StatusCode::NOT_FOUND || (status == StatusCode::OK && body == index),
            "{uri} answered {status}"
        );
        assert!(!body.contains("root:"), "{uri}");
    }
}

#[tokio::test]
async fn well_known_paths_are_a_json_404_not_the_board_page() {
    let daemon = Daemon::new();

    // Some MCP clients start OAuth discovery here after a 401 on /mcp; a board page would confuse them.
    for uri in [
        "/.well-known",
        "/.well-known/",
        "/.well-known/oauth-authorization-server",
        "/.well-known/openid-configuration",
    ] {
        let response = daemon.send(without_body(request("GET", uri))).await;

        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(json_body(response).await["error"], "not_found", "{uri}");
    }

    // A board route whose later segment looks like one still loads the page.
    let page = daemon.send(without_body(request("GET", "/tickets/.well-known"))).await;
    assert_eq!(page.status(), StatusCode::OK);
}

#[tokio::test]
async fn unknown_api_paths_answer_in_json() {
    let daemon = Daemon::new();

    let response = daemon.send(without_body(authed("GET", "/api/nope"))).await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(
        response.headers()[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    assert_eq!(json_body(response).await["error"], "not_found");
}

#[tokio::test]
async fn the_board_files_are_read_only() {
    let daemon = Daemon::new();

    let response = daemon.send(with_json(request("POST", "/"), &json!({}))).await;

    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert!(response.headers().contains_key(ALLOW));
}

#[tokio::test]
async fn api_responses_are_not_cached() {
    let daemon = Daemon::new();

    let response = daemon.send(without_body(authed("GET", "/api/board"))).await;

    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
}
