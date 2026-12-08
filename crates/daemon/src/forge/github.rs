//! The GitHub forge adapter (design 10): github.com, or GitHub Enterprise through `api`. The daemon pushes the
//! job's branch to the git remote itself ([`super::plain::push_branch`]) and does everything else over the REST API:
//! open the PR, read reviews and checks, read comments, merge.
//!
//! The token is a secret reference (`env://NAME` in v0) resolved from the daemon's own environment on every call; the
//! resolved value is sent only as the `Authorization` header and never stored or logged.

use std::fmt::{self, Debug};
use std::time::Duration;

use serde::Deserialize;

use super::{BoxFuture, Checks, Comment, Forge, ForgeError, MergeMethod, MergeOutcome, Pr, PrRequest, Review, ReviewState};
use crate::project::GitHubProject;
use crate::secrets::{self, EnvLookup};

/// How long one API call may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

const API_VERSION: &str = "2022-11-28";
const USER_AGENT: &str = "harness-useful-kanban";

/// The GitHub adapter.
pub struct GitHub {
    config: GitHubProject,
    client: reqwest::Client,
    /// Reads the daemon's environment, to resolve the token reference.
    env: EnvLookup,
}

impl Debug for GitHub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The token reference is not a secret; the resolved value never appears here.
        f.debug_struct("GitHub")
            .field("slug", &self.config.slug)
            .field("api", &self.config.api)
            .field("token", &self.config.token)
            .field("reviewers", &self.config.reviewers)
            .finish()
    }
}

/// What one boxed future owns: the config, the client and the environment, cloned up front so the future is
/// `'static`.
struct Call {
    slug: String,
    api: String,
    token_ref: String,
    client: reqwest::Client,
    env: EnvLookup,
}

impl Call {
    fn new(github: &GitHub) -> Self {
        Self {
            slug: github.config.slug.clone(),
            api: github.config.api.clone(),
            token_ref: github.config.token.clone(),
            client: github.client.clone(),
            env: github.env.clone(),
        }
    }

    /// The resolved token for this call.
    fn token(&self) -> Result<String, ForgeError> {
        secrets::resolve(&self.token_ref, &|name| (self.env)(name)).map_err(ForgeError)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.api)
    }

    fn request(&self, method: reqwest::Method, path: &str, token: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, self.url(path))
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", API_VERSION)
    }

    /// Sends the request and parses the body; a non-success status is a [`ForgeError`] naming status and body.
    async fn send<T: for<'de> Deserialize<'de>>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<(reqwest::StatusCode, T), ForgeError> {
        let token = self.token()?;
        let mut request = self.request(method, path, &token);

        if let Some(body) = body {
            request = request.json(body);
        }

        let response = request
            .send()
            .await
            .map_err(|error| ForgeError(format!("GitHub API {path} failed: {error}")))?;

        let status = response.status();
        let text = response.text().await.unwrap_or_default();

        if !status.is_success() {
            return Err(ForgeError(format!("GitHub API {path} answered {status}: {}", clip(&text))));
        }

        let parsed = serde_json::from_str(&text)
            .map_err(|error| ForgeError(format!("GitHub API {path} answered a body that is not JSON: {error}")))?;

        Ok((status, parsed))
    }

    async fn get<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, ForgeError> {
        self.send(reqwest::Method::GET, path, None).await.map(|(_, body)| body)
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
    sha: String,
}

#[derive(Deserialize)]
struct RawUser {
    login: String,
}

#[derive(Deserialize)]
struct RawReview {
    user: RawUser,
    state: String,
    commit_id: String,
}

#[derive(Deserialize)]
struct RawComment {
    user: RawUser,
    body: String,
}

#[derive(Deserialize)]
struct CheckRuns {
    check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
pub struct CheckRun {
    pub status: String,
    pub conclusion: Option<String>,
}

#[derive(Deserialize)]
struct CommitStatus {
    state: String,
}

#[derive(Deserialize)]
struct MergedBody {
    sha: String,
    merged: bool,
}

impl GitHub {
    pub fn new(config: GitHubProject, env: EnvLookup) -> Self {
        let client = reqwest::Client::builder()
            .timeout(CALL_TIMEOUT)
            .user_agent(USER_AGENT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self { config, client, env }
    }
}

impl Forge for GitHub {
    fn name(&self) -> &'static str {
        "github"
    }

    fn open_pr(&self, request: &PrRequest) -> BoxFuture<Result<Pr, ForgeError>> {
        let request = request.clone();
        let call = Call::new(self);

        Box::pin(async move {
            let body = serde_json::json!({
                "title": request.title,
                "head": request.head,
                "base": request.base,
                "body": request.body,
            });

            match call
                .send::<PrBody>(reqwest::Method::POST, &format!("/repos/{}/pulls", call.slug), Some(&body))
                .await
            {
                Ok((_, pr)) => Ok(pr_of(pr)),
                Err(error) if error.0.contains("422") => {
                    // A PR for this head branch is already open: reuse it.
                    let owner = call.slug.split('/').next().unwrap_or_default();
                    let list: Vec<PrBody> = call
                        .get(&format!(
                            "/repos/{}/pulls?state=open&head={owner}:{}",
                            call.slug, request.head
                        ))
                        .await?;

                    list.into_iter()
                        .next()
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
        let call = Call::new(self);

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
        let call = Call::new(self);

        Box::pin(async move {
            let raw: Vec<RawReview> = call
                .get(&format!("/repos/{}/pulls/{number}/reviews?per_page=100", call.slug))
                .await?;

            Ok(raw
                .into_iter()
                .map(|review| Review {
                    author: review.user.login,
                    state: match review.state.as_str() {
                        "APPROVED" => ReviewState::Approved,
                        "CHANGES_REQUESTED" => ReviewState::ChangesRequested,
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
        let call = Call::new(self);

        Box::pin(async move {
            // Check runs (the Checks API) and the legacy commit status, combined; a failed lookup of one of them
            // only means there are none of that kind.
            let runs: CheckRuns = call
                .get(&format!("/repos/{}/commits/{head_sha}/check-runs?per_page=100", call.slug))
                .await
                .unwrap_or(CheckRuns { check_runs: Vec::new() });
            let status: CommitStatus = call
                .get(&format!("/repos/{}/commits/{head_sha}/status", call.slug))
                .await
                .unwrap_or(CommitStatus {
                    state: "success".to_owned(),
                });

            Ok(aggregate_checks(&runs.check_runs, &status.state))
        })
    }

    fn comments(&self, number: i64) -> BoxFuture<Result<Vec<Comment>, ForgeError>> {
        let call = Call::new(self);

        Box::pin(async move {
            let raw: Vec<RawComment> = call
                .get(&format!("/repos/{}/issues/{number}/comments?per_page=100", call.slug))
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
        let call = Call::new(self);

        Box::pin(async move {
            let method = match method {
                MergeMethod::Merge => "merge",
                MergeMethod::Squash => "squash",
                MergeMethod::Rebase => "rebase",
            };

            let path = format!("/repos/{}/pulls/{number}/merge", call.slug);

            // The merge call is allowed to fail with a status: 405/409 mean "not mergeable now", which is an
            // outcome, not a broken call.
            let token = call.token()?;
            let response = call
                .request(reqwest::Method::PUT, &path, &token)
                .json(&serde_json::json!({ "merge_method": method }))
                .send()
                .await
                .map_err(|error| ForgeError(format!("GitHub API PUT {path} failed: {error}")))?;

            let status = response.status();
            let text = response.text().await.unwrap_or_default();

            if status.is_success() {
                let body: MergedBody = serde_json::from_str(&text).map_err(|error| {
                    ForgeError(format!("GitHub API PUT {path} answered a body that is not JSON: {error}"))
                })?;

                return Ok(if body.merged {
                    MergeOutcome::Merged { commit: body.sha }
                } else {
                    MergeOutcome::NotMergeable(clip(&text))
                });
            }

            Ok(MergeOutcome::NotMergeable(format!("{status}: {}", clip(&text))))
        })
    }

    fn bot_login(&self) -> BoxFuture<Result<String, ForgeError>> {
        let call = Call::new(self);

        Box::pin(async move {
            let user: RawUser = call.get("/user").await?;

            Ok(user.login)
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

/// The outcome of the reviews on the current head (design 10: an approval counts only from a configured reviewer,
/// never the bot, and only on the current head; a later push clears it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
    Pending,
}

/// Aggregates raw reviews into the decision: the latest review per author on `head_sha` wins; CHANGES_REQUESTED
/// beats APPROVED; an approval counts only from `reviewers` (empty: any author but `bot`).
pub fn aggregate_reviews(reviews: &[Review], head_sha: &str, reviewers: &[String], bot: &str) -> ReviewDecision {
    let mut latest: Vec<(&str, ReviewState)> = Vec::new();

    for review in reviews {
        if review.commit_id != head_sha {
            continue;
        }

        match latest.iter_mut().find(|(author, _)| *author == review.author) {
            Some(entry) => entry.1 = review.state,
            None => latest.push((review.author.as_str(), review.state)),
        }
    }

    if latest.iter().any(|(_, state)| *state == ReviewState::ChangesRequested) {
        return ReviewDecision::ChangesRequested;
    }

    let counts = |author: &str| {
        if reviewers.is_empty() {
            author != bot
        } else {
            reviewers.iter().any(|name| name == author) && author != bot
        }
    };

    if latest
        .iter()
        .any(|(author, state)| *state == ReviewState::Approved && counts(author))
    {
        return ReviewDecision::Approved;
    }

    ReviewDecision::Pending
}

/// Combines check runs and the legacy commit status into one state: any failure loses, any unfinished run waits,
/// otherwise (no checks at all) the PR is green.
pub fn aggregate_checks(check_runs: &[CheckRun], status_state: &str) -> Checks {
    const BAD: [&str; 6] = ["failure", "cancelled", "timed_out", "action_required", "neutral", "stale"];

    for run in check_runs {
        if run.status == "completed" && run.conclusion.as_deref().is_some_and(|c| BAD.contains(&c)) {
            return Checks::Failure;
        }
    }

    if matches!(status_state, "failure" | "error") {
        return Checks::Failure;
    }

    if check_runs.iter().any(|run| run.status != "completed") || status_state == "pending" {
        return Checks::Pending;
    }

    Checks::Success
}

/// The first 200 characters of a response body, for an error message.
fn clip(text: &str) -> String {
    text.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn review(author: &str, state: ReviewState, commit: &str) -> Review {
        Review {
            author: author.to_owned(),
            state,
            commit_id: commit.to_owned(),
        }
    }

    #[test]
    fn an_approval_from_a_configured_reviewer_on_the_head_counts() {
        let reviews = vec![
            review("alice", ReviewState::Approved, "abc"),
            review("bob", ReviewState::Pending, "abc"),
        ];

        assert_eq!(
            aggregate_reviews(&reviews, "abc", &["alice".to_owned()], "kanban-bot"),
            ReviewDecision::Approved
        );
    }

    #[test]
    fn an_approval_from_another_reviewer_does_not_count_when_reviewers_are_set() {
        let reviews = vec![review("mallory", ReviewState::Approved, "abc")];

        assert_eq!(
            aggregate_reviews(&reviews, "abc", &["alice".to_owned()], "kanban-bot"),
            ReviewDecision::Pending
        );
    }

    #[test]
    fn with_no_reviewers_listed_any_reviewer_but_the_bot_counts() {
        let reviews = vec![
            review("mallory", ReviewState::Approved, "abc"),
            review("kanban-bot", ReviewState::Approved, "abc"),
        ];

        assert_eq!(aggregate_reviews(&reviews, "abc", &[], "kanban-bot"), ReviewDecision::Approved);
        assert_eq!(
            aggregate_reviews(&[review("kanban-bot", ReviewState::Approved, "abc")], "abc", &[], "kanban-bot"),
            ReviewDecision::Pending,
            "the bot never approves"
        );
    }

    #[test]
    fn a_review_on_an_older_head_does_not_count_and_a_later_push_clears_it() {
        let reviews = vec![review("alice", ReviewState::Approved, "old")];

        assert_eq!(
            aggregate_reviews(&reviews, "new", &["alice".to_owned()], "bot"),
            ReviewDecision::Pending
        );
    }

    #[test]
    fn the_latest_review_per_author_wins_and_changes_requested_beats_approved() {
        let reviews = vec![
            review("alice", ReviewState::Approved, "abc"),
            review("alice", ReviewState::ChangesRequested, "abc"),
        ];

        assert_eq!(
            aggregate_reviews(&reviews, "abc", &["alice".to_owned()], "bot"),
            ReviewDecision::ChangesRequested
        );

        let reversed = vec![
            review("alice", ReviewState::ChangesRequested, "abc"),
            review("alice", ReviewState::Approved, "abc"),
        ];

        assert_eq!(
            aggregate_reviews(&reversed, "abc", &["alice".to_owned()], "bot"),
            ReviewDecision::Approved
        );
    }

    fn run(status: &str, conclusion: Option<&str>) -> CheckRun {
        CheckRun {
            status: status.to_owned(),
            conclusion: conclusion.map(str::to_owned),
        }
    }

    #[test]
    fn checks_aggregate_to_green_only_when_everything_finished_well() {
        assert_eq!(aggregate_checks(&[], "success"), Checks::Success);
        assert_eq!(aggregate_checks(&[], "pending"), Checks::Pending);
        assert_eq!(aggregate_checks(&[], "failure"), Checks::Failure);
        assert_eq!(
            aggregate_checks(&[run("completed", Some("success"))], "success"),
            Checks::Success
        );
        assert_eq!(
            aggregate_checks(&[run("in_progress", None)], "success"),
            Checks::Pending
        );
        assert_eq!(
            aggregate_checks(&[run("completed", Some("failure"))], "success"),
            Checks::Failure
        );
    }
}
