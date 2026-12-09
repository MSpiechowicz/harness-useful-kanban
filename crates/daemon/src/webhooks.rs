//! The forge webhook endpoint (design 10): `POST /webhooks/<forge>`. The forge calls it when something happens on a
//! PR — a review, a check — so an approval is seen at once instead of on the next poll. The call carries no board
//! token; it is authenticated by the forge's signature over the raw body, which [`Forge::verify_webhook`] checks
//! against the configured `project.webhook_secret`. A verified event wakes the poller immediately; an unverifiable
//! one is refused and polling stays the fallback.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};

use crate::api::ApiError;
use crate::forge::flow;
use crate::state::AppState;

/// True for the webhook paths: `/webhooks` and `/webhooks/<forge>`. The auth guard checks these for a foreign
/// `Origin` but asks for no token — the signature is the credential.
pub fn is_webhook_path(path: &str) -> bool {
    path == "/webhooks" || path.starts_with("/webhooks/")
}

/// `POST /webhooks/{forge}`: verify the signature, then run one poll round at once. `202` on a verified event,
/// `404` for a forge the daemon is not configured with, `401` when the signature does not verify.
pub async fn receive(
    State(state): State<AppState>,
    Path(forge): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let adapter = state.forge();

    if forge != adapter.name() {
        return Err(ApiError::NotFound);
    }

    let event = adapter.verify_webhook(&headers, &body).await.map_err(|error| {
        tracing::warn!("webhook /webhooks/{forge} refused: {error}");

        ApiError::Unauthorized
    })?;

    tracing::info!(
        "webhook /webhooks/{forge} accepted (PR {:?}); polling the open PRs now",
        event.pr_number
    );
    flow::poll_once(&state).await;

    Ok(StatusCode::ACCEPTED)
}
