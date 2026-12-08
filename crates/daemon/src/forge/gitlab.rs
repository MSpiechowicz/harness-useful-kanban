//! The GitLab forge adapter (design 10): gitlab.com or self-hosted through `api` (`https://gitlab.com/api/v4` by
//! default). The project is addressed by its URL-encoded path, `group/project` → `group%2Fproject`.
//!
//! Mapping onto the shared [`super::Forge`] interface: merge requests are `/projects/{path}/merge_requests`,
//! approval is the MR's approvals (`approved` plus who approved), "requested changes" is an unresolved blocking
//! discussion (`blocking_discussions_resolved: false`), checks are the MR's latest pipeline, comments are the
//! MR's non-system notes, merging is `PUT /merge_requests/{iid}/merge`, and the bot is `/user`. GitLab
//! authenticates with `PRIVATE-TOKEN: <token>`.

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

/// The GitLab adapter.
pub struct GitLab {
    config: ApiForgeProject,
    client: reqwest::Client,
    /// Reads the daemon's environment, to resolve the token reference.
    env: EnvLookup,
}

impl Debug for GitLab {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The token reference is not a secret; the resolved value never appears here.
        f.debug_struct("GitLab")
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

impl GitLab {
    pub fn new(config: ApiForgeProject, env: EnvLookup) -> Self {
        Self {
            client: ApiCall::client(CALL_TIMEOUT),
            config,
            env,
        }
    }

    fn call(&self) -> Call {
        ApiCall::new(&self.config, self.client.clone(), self.env.clone(), ForgeStyle::GitLab)
    }

    /// The URL-encoded project path for API paths: `group/sub/project` → `group%2Fsub%2Fproject`.
    fn project_path(call: &Call) -> String {
        percent_encode(&call.slug)
    }
}

/// The merge request fields the adapter reads.
#[derive(Deserialize)]
struct MrBody {
    iid: i64,
    web_url: String,
    /// The head commit of the MR's source branch.
    #[serde(default)]
    sha: String,
    /// `false` when blocking discussions are unresolved: "requested changes".
    blocking_discussions_resolved: Option<bool>,
    /// The source branch, for matching an already-open MR.
    #[serde(default)]
    source_branch: String,
}

#[derive(Deserialize)]
struct RawUser {
    username: String,
}

#[derive(Deserialize)]
struct Approvals {
    approved: bool,
    approved_by: Vec<ApprovedBy>,
}

#[derive(Deserialize)]
struct ApprovedBy {
    user: RawUser,
}

#[derive(Deserialize)]
struct RawNote {
    user: RawUser,
    body: String,
    system: bool,
}

#[derive(Deserialize)]
struct Pipeline {
    status: String,
}

#[derive(Deserialize)]
struct MergedBody {
    state: String,
    #[serde(default)]
    merge_commit_sha: Option<String>,
}

impl Forge for GitLab {
    fn name(&self) -> &'static str {
        "gitlab"
    }

    fn open_pr(&self, request: &PrRequest) -> BoxFuture<Result<Pr, ForgeError>> {
        let request = request.clone();
        let call = self.call();

        Box::pin(async move {
            let project = GitLab::project_path(&call);
            let body = serde_json::json!({
                "title": request.title,
                "source_branch": request.head,
                "target_branch": request.base,
                "description": request.body,
            });

            match call
                .send::<MrBody>(
                    reqwest::Method::POST,
                    &format!("/projects/{project}/merge_requests"),
                    Some(&body),
                )
                .await
            {
                Ok((_, mr)) => Ok(mr_of(mr)),
                Err(error) if error.0.contains("409") => {
                    // An MR for this source branch is already open: list open MRs and pick it.
                    let list: Vec<MrBody> = call
                        .get(&format!(
                            "/projects/{project}/merge_requests?state=opened&source_branch={}",
                            percent_encode(&request.head)
                        ))
                        .await?;

                    list.into_iter()
                        .find(|mr| mr.source_branch == request.head)
                        .map(mr_of)
                        .ok_or_else(|| ForgeError("no open MR for the source branch".to_owned()))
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
            let project = GitLab::project_path(&call);

            call.send::<serde_json::Value>(
                reqwest::Method::PUT,
                &format!("/projects/{project}/merge_requests/{number}"),
                Some(&serde_json::json!({ "title": title, "description": body })),
            )
            .await?;

            Ok(())
        })
    }

    fn reviews(&self, number: i64) -> BoxFuture<Result<Vec<Review>, ForgeError>> {
        let call = self.call();

        Box::pin(async move {
            let project = GitLab::project_path(&call);

            // The MR itself carries the head sha and the blocking-discussions state.
            let mr: MrBody = call
                .get(&format!("/projects/{project}/merge_requests/{number}"))
                .await?;

            let mut reviews = Vec::new();

            // Unresolved blocking discussions are "requested changes"; they beat approvals in the aggregation.
            if mr.blocking_discussions_resolved == Some(false) {
                reviews.push(Review {
                    author: "discussions".to_owned(),
                    state: ReviewState::ChangesRequested,
                    commit_id: mr.sha.clone(),
                });
            }

            // Each approver is an APPROVED review on the current head.
            let approvals: Approvals = call
                .get(&format!("/projects/{project}/merge_requests/{number}/approvals"))
                .await
                .unwrap_or(Approvals {
                    approved: false,
                    approved_by: Vec::new(),
                });

            if approvals.approved {
                for approver in approvals.approved_by {
                    reviews.push(Review {
                        author: approver.user.username,
                        state: ReviewState::Approved,
                        commit_id: mr.sha.clone(),
                    });
                }
            }

            Ok(reviews)
        })
    }

    fn checks(&self, number: i64, _head_sha: &str) -> BoxFuture<Result<Checks, ForgeError>> {
        let call = self.call();

        Box::pin(async move {
            let project = GitLab::project_path(&call);

            // The MR's latest pipeline carries the CI state; no pipeline means no CI configured.
            let pipelines: Vec<Pipeline> = match call
                .get(&format!(
                    "/projects/{project}/merge_requests/{number}/pipelines?per_page=1"
                ))
                .await
            {
                Ok(list) => list,
                Err(_) => return Ok(Checks::Success),
            };

            let Some(latest) = pipelines.into_iter().next() else {
                return Ok(Checks::Success);
            };

            Ok(match latest.status.as_str() {
                "failed" | "canceled" => Checks::Failure,
                "success" | "skipped" | "manual" => Checks::Success,
                _ => Checks::Pending,
            })
        })
    }

    fn comments(&self, number: i64) -> BoxFuture<Result<Vec<Comment>, ForgeError>> {
        let call = self.call();

        Box::pin(async move {
            let project = GitLab::project_path(&call);

            let notes: Vec<RawNote> = call
                .get(&format!(
                    "/projects/{project}/merge_requests/{number}/notes?per_page=100&sort=asc"
                ))
                .await?;

            Ok(notes
                .into_iter()
                .filter(|note| !note.system)
                .map(|note| Comment {
                    author: note.user.username,
                    body: note.body,
                })
                .collect())
        })
    }

    fn merge(&self, number: i64, method: MergeMethod) -> BoxFuture<Result<MergeOutcome, ForgeError>> {
        let call = self.call();

        Box::pin(async move {
            let project = GitLab::project_path(&call);

            // GitLab merges with `merge_commit` (the default), `squash_commit` or `rebase`.
            let merge_commit = match method {
                MergeMethod::Merge => None,
                MergeMethod::Squash => Some("squash_commit"),
                MergeMethod::Rebase => Some("rebase"),
            };
            let mut body = serde_json::json!({});

            if let Some(commit) = merge_commit {
                body["merge_commit_message"] = commit.into();
            }

            let path = format!("/projects/{project}/merge_requests/{number}/merge");

            // A failure status (405/406/409: not mergeable, pipeline running, conflict) is an outcome.
            let response = call.send_raw(reqwest::Method::PUT, &path, Some(&body)).await?;

            let status = response.status();
            let text = response.text().await.unwrap_or_default();

            if status.is_success() {
                let merged: MergedBody = serde_json::from_str(&text).map_err(|error| {
                    ForgeError(format!(
                        "GitLab API PUT {path} answered a body that is not JSON: {error}"
                    ))
                })?;

                return Ok(if merged.state == "merged" {
                    MergeOutcome::Merged {
                        commit: merged.merge_commit_sha.unwrap_or_default(),
                    }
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

            Ok(user.username)
        })
    }

    fn verify_webhook(
        &self,
        headers: &axum::http::HeaderMap,
        body: &[u8],
    ) -> BoxFuture<Result<WebhookEvent, ForgeError>> {
        let config = self.config.clone();
        let env = self.env.clone();
        let token = webhook::header(headers, "X-Gitlab-Token").map(str::to_owned);
        let body = body.to_vec();

        Box::pin(async move {
            // GitLab sends the configured secret itself as the token header.
            let token = token?;
            let secret = webhook::resolve_secret(&config, &env)?;

            if !webhook::eq_constant_time(&token, &secret) {
                return Err(ForgeError("the webhook token does not match".to_owned()));
            }

            Ok(webhook::event(&body))
        })
    }
}

fn mr_of(mr: MrBody) -> Pr {
    Pr {
        number: mr.iid,
        url: mr.web_url,
        head_sha: mr.sha,
    }
}

/// Percent-encodes a project path for a GitLab API URL: everything but unreserved characters.
pub(super) fn percent_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());

    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }

    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_paths_are_percent_encoded() {
        assert_eq!(percent_encode("group/project"), "group%2Fproject");
        assert_eq!(percent_encode("group/sub-group/my.repo"), "group%2Fsub-group%2Fmy.repo");
        assert_eq!(percent_encode("a"), "a");
    }
}
