//! The forge webhook endpoint (design 10): `POST /webhooks/<forge>`. The forge calls it when something happens on a
//! PR — a review, a check — so an approval is seen at once instead of on the next poll. The call carries no board
//! token; it is authenticated by the forge's signature over the raw body, which [`Forge::verify_webhook`] checks
//! against the configured `project.webhook_secret`. Each project has its own secret, so the call is checked against
//! every project on that forge kind and accepted when one of them verifies it. A verified event wakes the poller
//! immediately; an unverifiable one is refused and polling stays the fallback.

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

/// `POST /webhooks/{forge}`: verify the signature against the webhook secret of each project on that forge, then run
/// one poll round at once. `202` on a verified event, `404` for a forge no project is configured with, `401` when no
/// project's secret verifies the signature.
pub async fn receive(
    State(state): State<AppState>,
    Path(forge): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let adapters: Vec<_> = state
        .forges()
        .into_iter()
        .filter(|adapter| adapter.name() == forge)
        .collect();

    if adapters.is_empty() {
        return Err(ApiError::NotFound);
    }

    let mut accepted = None;

    for adapter in &adapters {
        match adapter.verify_webhook(&headers, &body).await {
            Ok(event) => {
                accepted = Some(event);

                break;
            }
            Err(error) => tracing::warn!("webhook /webhooks/{forge} not verified by a project: {error}"),
        }
    }

    let Some(event) = accepted else {
        tracing::warn!("webhook /webhooks/{forge} refused: no project's secret verifies it");

        return Err(ApiError::Unauthorized);
    };

    tracing::info!(
        "webhook /webhooks/{forge} accepted (PR {:?}); polling the open PRs now",
        event.pr_number
    );
    flow::poll_once(&state).await;

    Ok(StatusCode::ACCEPTED)
}
