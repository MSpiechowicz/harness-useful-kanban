//! The forges (design 10): where an approved ticket goes. [`plain`] has no forge API — approving on the board makes
//! the daemon merge and push itself. [`github`] talks to the GitHub API: the daemon pushes the job's branch, opens
//! a PR, watches its reviews and checks, and merges it through the API once a configured reviewer approves.
//! [`flow`] wires the forge into the train: opening a PR at `awaiting_approval`, merging on approval.

mod api;
pub mod flow;
pub mod gitea;
pub mod github;
pub mod gitlab;
pub mod plain;
mod webhook;

use std::fmt::{self, Debug};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::project::{ForgeKind, Project};
use crate::secrets::EnvLookup;

pub use plain::{Merged, branch_head, merge_and_push, push_branch};

/// A boxed future, so the trait stays dyn-compatible.
pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// A pull request on the forge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pr {
    pub number: i64,
    /// The page a human opens: `https://github.com/owner/repo/pull/7`.
    pub url: String,
    /// The commit the PR's head points at when it was opened or last seen.
    pub head_sha: String,
}

/// What opening or updating a PR takes.
#[derive(Debug, Clone)]
pub struct PrRequest {
    /// The branch with the ticket's work, like `kanban/12`; the PR's head.
    pub head: String,
    /// The branch the PR merges into; the project's `base_branch`.
    pub base: String,
    pub title: String,
    /// The PM's report: what was done, decisions, test results, cost.
    pub body: String,
}

/// A review on a PR: who reviewed, what they decided, and on which commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub author: String,
    pub state: ReviewState,
    /// The commit the review was on.
    pub commit_id: String,
}

/// What a reviewer decided (GitHub's review states that matter here).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewState {
    Approved,
    ChangesRequested,
    /// Commented, or any other state: not a decision.
    Pending,
}

/// The state of the checks on a head commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checks {
    Success,
    Failure,
    /// Still running, or not started.
    Pending,
}

/// A comment on the PR, from a reviewer asking for changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub author: String,
    pub body: String,
}

/// How the forge merges a PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

/// The outcome of a merge call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    Merged {
        commit: String,
    },
    /// The PR cannot be merged now (conflict, branch protection, …); the ticket goes back to dev.
    NotMergeable(String),
}

/// What a verified webhook event says: which PR it is about, when the payload names one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookEvent {
    pub pr_number: Option<i64>,
}

/// Why a forge call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgeError(pub String);

impl fmt::Display for ForgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ForgeError {}

/// A forge adapter (design 10): `open_pr`, `update_pr`, `review_state`, `comments`, `checks`, `merge`, and
/// `verify_webhook` for the `/webhooks/<forge>` endpoint. The plain forge answers the API methods with an error —
/// its approval is the board merge in [`plain`] — and takes no webhooks either.
pub trait Forge: Debug + Send + Sync {
    /// The adapter's name, for logs: `plain`, `github`.
    fn name(&self) -> &'static str;

    fn github(&self) -> Option<&github::GitHub> {
        None
    }

    /// Opens a PR, or returns the already-open one for the same head branch.
    fn open_pr(&self, request: &PrRequest) -> BoxFuture<Result<Pr, ForgeError>>;

    /// Rewrites the PR's title and body (the PM's report).
    fn update_pr(&self, number: i64, title: &str, body: &str) -> BoxFuture<Result<(), ForgeError>>;

    /// The reviews on the PR, newest last; the flow aggregates them per reviewer on `head_sha`.
    fn reviews(&self, number: i64) -> BoxFuture<Result<Vec<Review>, ForgeError>>;

    /// The checks on the head commit.
    fn checks(&self, number: i64, head_sha: &str) -> BoxFuture<Result<Checks, ForgeError>>;

    /// The comments on the PR, oldest first — a "request changes" turns these into findings.
    fn comments(&self, number: i64) -> BoxFuture<Result<Vec<Comment>, ForgeError>>;

    /// Merges the PR through the forge API.
    fn merge(&self, number: i64, method: MergeMethod) -> BoxFuture<Result<MergeOutcome, ForgeError>>;

    /// The bot account's own login, so its reviews never approve (design 10: never the bot).
    fn bot_login(&self) -> BoxFuture<Result<String, ForgeError>> {
        Box::pin(async { Err(ForgeError("this forge has no bot account".to_owned())) })
    }

    /// Verifies a webhook call from this forge: the signature headers against the configured `webhook_secret` and
    /// the raw body. `Ok` means the forge really sent it; the event says which PR it concerns when it names one.
    /// Without a configured secret this refuses — polling stays the fallback.
    fn verify_webhook(
        &self,
        _headers: &axum::http::HeaderMap,
        _body: &[u8],
    ) -> BoxFuture<Result<WebhookEvent, ForgeError>> {
        Box::pin(async { Err(ForgeError("this forge takes no webhooks".to_owned())) })
    }
}

/// The forge the project is configured with, ready to call. `env` reads the daemon's environment to resolve the
/// forge token's reference (design 9); the resolved value lives only inside the adapter.
pub fn build(project: &Project, env: EnvLookup) -> Arc<dyn Forge> {
    match &project.forge {
        ForgeKind::Plain => Arc::new(PlainForge),
        ForgeKind::GitHub(config) => Arc::new(github::GitHub::new(config.clone(), env)),
        ForgeKind::Gitea(config) => Arc::new(gitea::Gitea::new(config.clone(), env)),
        ForgeKind::GitLab(config) => Arc::new(gitlab::GitLab::new(config.clone(), env)),
    }
}

/// The plain forge: no API. Every API method says so; its approval is [`plain::merge_and_push`].
struct PlainForge;

impl Debug for PlainForge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PlainForge")
    }
}

impl Forge for PlainForge {
    fn name(&self) -> &'static str {
        "plain"
    }

    fn open_pr(&self, _request: &PrRequest) -> BoxFuture<Result<Pr, ForgeError>> {
        Box::pin(async { Err(no_api()) })
    }

    fn update_pr(&self, _number: i64, _title: &str, _body: &str) -> BoxFuture<Result<(), ForgeError>> {
        Box::pin(async { Err(no_api()) })
    }

    fn reviews(&self, _number: i64) -> BoxFuture<Result<Vec<Review>, ForgeError>> {
        Box::pin(async { Err(no_api()) })
    }

    fn checks(&self, _number: i64, _head_sha: &str) -> BoxFuture<Result<Checks, ForgeError>> {
        Box::pin(async { Err(no_api()) })
    }

    fn comments(&self, _number: i64) -> BoxFuture<Result<Vec<Comment>, ForgeError>> {
        Box::pin(async { Err(no_api()) })
    }

    fn merge(&self, _number: i64, _method: MergeMethod) -> BoxFuture<Result<MergeOutcome, ForgeError>> {
        Box::pin(async { Err(no_api()) })
    }
}

fn no_api() -> ForgeError {
    ForgeError("the plain forge has no API; approval is the board merge".to_owned())
}
