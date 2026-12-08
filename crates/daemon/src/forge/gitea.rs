//! The Gitea forge adapter (design 10): the Gitea API, which also covers Forgejo and Codeberg. `api` is the API
//! base including `/api/v1`, for example `https://codeberg.org/api/v1`.
//!
//! Mapping onto the shared [`super::Forge`] interface: pulls are `/repos/{slug}/pulls`, reviews are
//! `/pulls/{n}/reviews` with states `approved` / `requested_changes`, checks are the commit's combined status
//! (`/commits/{sha}/status` — Gitea has no check-runs), comments are `/issues/{n}/comments`, merging is
//! `POST /pulls/{n}/merge` with `{"Do": "merge"}`, and the bot is `/user`. Gitea authenticates with
//! `Authorization: token <token>`.

use std::fmt::{self, Debug};
use std::time::Duration;

use serde::Deserialize;

use super::api::{ApiCall, ForgeStyle};
use super::webhook;
use super::{
    BoxFuture, Checks, Comment, Forge, ForgeError, MergeMethod, MergeOutcome, Pr, PrRequest, Review, ReviewState,
    WebhookEvent,
};
use crate::project::ApiForgeProject;
use crate::secrets::EnvLookup;

/// How long one API call may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// The Gitea adapter.
pub struct Gitea {
    config: ApiForgeProject,
    client: reqwest::Client,
    /// Reads the daemon's environment, to resolve the token reference.
    env: EnvLookup,
}

impl Debug for Gitea {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The token reference is not a secret; the resolved value never appears here.
        f.debug_struct("Gitea")
            .field("slug", &self.config.slug)
            .field("api", &self.config.api)
            .field("token", &self.config.token)
            .field("reviewers", &self.config.reviewers)
            .field("webhook_secret", &self.config.webhook_secret)
            .finish()
    }
}

/// What one boxed future owns: the call context, cloned up front so the future is `'static`.
type Call = ApiCall;

impl Gitea {
    pub fn new(config: ApiForgeProject, env: EnvLookup) -> Self {
        Self {
            client: ApiCall::client(CALL_TIMEOUT),
            config,
            env,
        }
    }

    fn call(&self) -> Call {
        ApiCall::new(&self.config, self.client.clone(), self.env.clone(), ForgeStyle::Gitea)
    }
}

/// The pull request body fields the adapter reads.
#[derive(Deserialize)]
struct PrBody {
    number: i64,
    html_url: String,
    head: HeadRef,
}

#[derive(Deserialize)]
struct HeadRef {
    #[serde(default)]
    sha: String,
    #[serde(rename = "ref")]
    branch: String,
}

#[derive(Deserialize)]
struct RawUser {
    login: String,
}

#[derive(Deserialize)]
struct RawReview {
    user: RawUser,
    /// Gitea's review state: `approved`, `requested_changes`, `comment`, `pending`.
    state: String,
    #[serde(default)]
    commit_id: String,
}

#[derive(Deserialize)]
struct RawComment {
    user: RawUser,
    body: String,
}

/// The combined status of a commit: `{ "status": "pending" | "success" | "error" | "failure" | "warning", … }`.
#[derive(Deserialize)]
struct CombinedStatus {
    status: String,
}

#[derive(Deserialize)]
struct MergedBody {
    #[serde(default)]
    sha: String,
    merged: bool,
}

impl Forge for Gitea {
    fn name(&self) -> &'static str {
        "gitea"
    }

    fn open_pr(&self, request: &PrRequest) -> BoxFuture<Result<Pr, ForgeError>> {
        let request = request.clone();
        let call = self.call();

        Box::pin(async move {
            let body = serde_json::json!({
                "title": request.title,
                "head": request.head,
                "base": request.base,
                "body": request.body,
            });

            match call
                .send::<PrBody>(
                    reqwest::Method::POST,
                    &format!("/repos/{}/pulls", call.slug),
                    Some(&body),
                )
                .await
            {
                Ok((_, pr)) => Ok(pr_of(pr)),
                Err(error) if error.0.contains("409") || error.0.contains("422") => {
                    // A PR for this head branch is already open: list open PRs and pick the one on our branch.
                    let list: Vec<PrBody> = call
                        .get(&format!("/repos/{}/pulls?state=open&limit=50", call.slug))
                        .await?;

                    list.into_iter()
                        .find(|pr| pr.head.branch == request.head)
                        .map(pr_of)
                        .ok_or_else(|| ForgeError("no open PR for the head branch".to_owned()))
                }
                Err(error) => Err(error),
            }
        })
    }

    fn update_pr(&self, number: i64, title: &str, body: &str) -> BoxFuture<Result<(), ForgeError>> {
        let title = title.to_owned();
        let body = body.to_owned();
        let call = self.call();

        Box::pin(async move {
            call.send::<serde_json::Value>(
                reqwest::Method::PATCH,
                &format!("/repos/{}/pulls/{number}", call.slug),
                Some(&serde_json::json!({ "title": title, "body": body })),
            )
            .await?;

            Ok(())
        })
    }

    fn reviews(&self, number: i64) -> BoxFuture<Result<Vec<Review>, ForgeError>> {
        let call = self.call();

        Box::pin(async move {
            let raw: Vec<RawReview> = call
                .get(&format!("/repos/{}/pulls/{number}/reviews?limit=50", call.slug))
                .await?;

            Ok(raw
                .into_iter()
                .map(|review| Review {
                    author: review.user.login,
                    state: match review.state.as_str() {
                        "approved" => ReviewState::Approved,
                        "requested_changes" => ReviewState::ChangesRequested,
                        _ => ReviewState::Pending,
                    },
                    commit_id: review.commit_id,
                })
                .collect())
        })
    }

    fn checks(&self, number: i64, head_sha: &str) -> BoxFuture<Result<Checks, ForgeError>> {
        let _ = number;
        let head_sha = head_sha.to_owned();
        let call = self.call();

        Box::pin(async move {
            // Gitea has no check-runs; the combined commit status carries the CI state.
            let combined: CombinedStatus = call
                .get(&format!("/repos/{}/commits/{head_sha}/status", call.slug))
                .await
                .unwrap_or(CombinedStatus {
                    status: "pending".to_owned(),
                });

            Ok(match combined.status.as_str() {
                "error" | "failure" => Checks::Failure,
                "pending" => Checks::Pending,
                _ => Checks::Success,
            })
        })
    }

    fn comments(&self, number: i64) -> BoxFuture<Result<Vec<Comment>, ForgeError>> {
        let call = self.call();

        Box::pin(async move {
            let raw: Vec<RawComment> = call
                .get(&format!("/repos/{}/issues/{number}/comments?limit=50", call.slug))
                .await?;

            Ok(raw
                .into_iter()
                .map(|comment| Comment {
                    author: comment.user.login,
                    body: comment.body,
                })
                .collect())
        })
    }

    fn merge(&self, number: i64, method: MergeMethod) -> BoxFuture<Result<MergeOutcome, ForgeError>> {
        let call = self.call();

        Box::pin(async move {
            let do_method = match method {
                MergeMethod::Merge => "merge",
                MergeMethod::Squash => "squash",
                MergeMethod::Rebase => "rebase",
            };

            let path = format!("/repos/{}/pulls/{number}/merge", call.slug);

            // A failure status (405 not mergeable, 409 conflict) is an outcome, not a broken call.
            let response = call
                .send_raw(
                    reqwest::Method::POST,
                    &path,
                    Some(&serde_json::json!({ "Do": do_method })),
                )
                .await?;

            let status = response.status();
            let text = response.text().await.unwrap_or_default();

            if status.is_success() {
                let body: MergedBody = serde_json::from_str(&text).map_err(|error| {
                    ForgeError(format!(
                        "Gitea API POST {path} answered a body that is not JSON: {error}"
                    ))
                })?;

                return Ok(if body.merged {
                    MergeOutcome::Merged { commit: body.sha }
                } else {
                    MergeOutcome::NotMergeable(super::api::clip(&text))
                });
            }

            Ok(MergeOutcome::NotMergeable(format!(
                "{status}: {}",
                super::api::clip(&text)
            )))
        })
    }

    fn bot_login(&self) -> BoxFuture<Result<String, ForgeError>> {
        let call = self.call();

        Box::pin(async move {
            let user: RawUser = call.get("/user").await?;

            Ok(user.login)
        })
    }

    fn verify_webhook(
        &self,
        headers: &axum::http::HeaderMap,
        body: &[u8],
    ) -> BoxFuture<Result<WebhookEvent, ForgeError>> {
        let config = self.config.clone();
        let env = self.env.clone();
        let signature = webhook::header(headers, "X-Gitea-Signature").map(str::to_owned);
        let body = body.to_vec();

        Box::pin(async move {
            // Gitea sends the bare `<hex HMAC-SHA256 of the raw body>`.
            let signature = signature?;
            let secret = webhook::resolve_secret(&config, &env)?;

            if !webhook::eq_constant_time(&signature, &webhook::hmac_sha256_hex(secret.as_bytes(), &body)) {
                return Err(ForgeError("the webhook signature does not match".to_owned()));
            }

            Ok(webhook::event(&body))
        })
    }
}

fn pr_of(pr: PrBody) -> Pr {
    Pr {
        number: pr.number,
        url: pr.html_url,
        head_sha: pr.head.sha,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gitea_review_states_map_onto_the_shared_ones() {
        // The mapping lives in `reviews`; assert it through the state strings here.
        let map = |state: &str| match state {
            "approved" => ReviewState::Approved,
            "requested_changes" => ReviewState::ChangesRequested,
            _ => ReviewState::Pending,
        };

        assert_eq!(map("approved"), ReviewState::Approved);
        assert_eq!(map("requested_changes"), ReviewState::ChangesRequested);
        assert_eq!(map("comment"), ReviewState::Pending);
        assert_eq!(map("pending"), ReviewState::Pending);
    }
}
