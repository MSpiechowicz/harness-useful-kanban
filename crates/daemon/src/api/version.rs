//! `GET /api/version`.

use axum::Json;
use harness_useful_kanban_protocol::PROTOCOL_VERSION;
use serde_json::{Value, json};

pub async fn show() -> Json<Value> {
    Json(json!({
        "name": "harness-useful-kanban",
        "version": crate::VERSION,
        "protocol": PROTOCOL_VERSION,
    }))
}
