//! The forge flow (design 10): what a move to `awaiting_approval` or `merge` does on each forge, and the poller that
//! watches open PRs until a reviewer approves and the forge merges them. Both the board's REST moves and the PM's MCP
//! moves go through [`move_with_forge`].

use harness_useful_kanban_protocol::Station;
use serde_json::json;

use super::github::{ReviewDecision, aggregate_reviews};
use super::{MergeMethod, MergeOutcome, PrRequest};
use crate::model::Ticket;
use crate::project::ForgeKind;
use crate::state::AppState;
use crate::store::{Actor, StoreError};

/// How often the poller looks at open PRs.
const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(10);

/// Why a forge move failed. `Conflict` is the caller's to fix (409 on REST, `isError` on MCP); `Store` is not.
#[derive(Debug, thiserror::Error)]
pub enum FlowError {
    #[error("{0}")]
    Conflict(String),

    #[error(transparent)]
    Store(#[from] StoreError),
}

/// True when the project's forge has an API (github in v0; plain approves on the board).
pub fn has_api_forge(state: &AppState) -> bool {
    matches!(
        &state.project().forge,
        ForgeKind::GitHub(_) | ForgeKind::Gitea(_) | ForgeKind::GitLab(_)
    )
}

/// Moves a ticket, running the forge's part of the move: `awaiting_approval` opens the PR on an API forge, `merge`
/// approves (plain) or merges an approved PR (API forge). Anything else is a plain move.
pub async fn move_with_forge(state: &AppState, actor: Actor, id: i64, station: Station) -> Result<Ticket, FlowError> {
    if has_api_forge(state) && station == Station::AwaitingApproval {
        return open_pr_on_approval(state, actor, id).await;
    }

    if station == Station::Merge {
        if has_api_forge(state) {
            return merge_approved_pr(state, actor, id).await;
        }

        // The plain forge: move, then merge and push, then done — or back to dev on a conflict.
        state.store.move_ticket(actor, id, station).await?;

        return approve_plain_merge(state, actor, id).await;
    }

    Ok(state.store.move_ticket(actor, id, station).await?)
}

/// The plain-git forge's approval (design 10): merge the ticket's branch into the remote's base branch and push, then
/// `done` — or back to `dev` with a `forge.merge_failed` row when git refused.
async fn approve_plain_merge(state: &AppState, actor: Actor, id: i64) -> Result<Ticket, FlowError> {
    let Some((branch, head)) = state.store.mergeable_branch(id).await? else {
        return Err(FlowError::Conflict(format!(
            "#{id} has no finished job with a branch to merge"
        )));
    };

    let _guard = state.forge_lock.lock().await;
    let project = state.project();

    match super::plain::merge_and_push(&project, &branch).await {
        Ok(merged) => {
            state
                .store
                .log_forge(
                    id,
                    "forge.merged",
                    format!(
                        "Merged {} ({}) into {} on {} as {}",
                        merged.branch, merged.head, project.base_branch, project.remote, merged.commit
                    ),
                    json!({
                        "branch": merged.branch,
                        "head": merged.head,
                        "commit": merged.commit,
                        "remote": project.remote,
                        "base_branch": project.base_branch,
                    }),
                )
                .await?;

            Ok(state.store.move_ticket(actor, id, Station::Done).await?)
        }
        Err(reason) => {
            state
                .store
                .log_forge(
                    id,
                    "forge.merge_failed",
                    format!("Merging {branch} into {} failed: {reason}", project.base_branch),
                    json!({ "branch": branch, "head": head, "error": reason }),
                )
                .await?;

            Ok(state.store.move_ticket(actor, id, Station::Dev).await?)
        }
    }
}

/// Moving to `awaiting_approval` on an API forge: push the ticket's branch, open the PR, then move. A failure before
/// the move is a conflict and leaves the ticket where it was; the `prs` row and the `forge.pr_opened` row land with
/// the move.
async fn open_pr_on_approval(state: &AppState, actor: Actor, id: i64) -> Result<Ticket, FlowError> {
    state.store.ticket(id).await?;

    if state.project().repo.is_none() {
        return Err(FlowError::Conflict(
            "set [project] repo in the config to open a pull request".to_owned(),
        ));
    }

    let Some((branch, head)) = state.store.mergeable_branch(id).await? else {
        return Err(FlowError::Conflict(format!(
            "#{id} has no finished job with a branch to open a PR for"
        )));
    };

    let ticket = state.store.ticket(id).await?;
    let project = state.project();

    // Push the branch first, so the PR has a head on the forge.
    if let Err(reason) = super::plain::push_branch(&project, &branch).await {
        state
            .store
            .log_forge(
                id,
                "forge.pr_failed",
                format!("Pushing {branch} to {} failed: {reason}", project.remote),
                json!({ "branch": branch, "error": reason }),
            )
            .await?;

        return Err(FlowError::Conflict(format!(
            "pushing {branch} to {} failed: {reason}",
            project.remote
        )));
    }

    let body = pr_body(&ticket, &branch, head.as_deref());
    let request = PrRequest {
        head: branch.clone(),
        base: project.base_branch.clone(),
        title: format!("#{id} {}", ticket.summary.title),
        body,
    };

    let pr = match state.forge().open_pr(&request).await {
        Ok(pr) => pr,
        Err(error) => {
            state
                .store
                .log_forge(
                    id,
                    "forge.pr_failed",
                    format!("Opening a PR for {branch} failed: {error}"),
                    json!({ "branch": branch, "error": error.0 }),
                )
                .await?;

            return Err(FlowError::Conflict(format!(
                "opening a PR for {branch} failed: {error}"
            )));
        }
    };

    state.store.move_ticket(actor, id, Station::AwaitingApproval).await?;

    state.store.open_pr(id, pr.number, &pr.url, &pr.head_sha).await?;

    state
        .store
        .log_forge(
            id,
            "forge.pr_opened",
            format!("Opened PR #{} for {branch} ({})", pr.number, pr.url),
            json!({
                "pr": pr.number,
                "url": pr.url,
                "branch": branch,
                "head": pr.head_sha,
                "base": project.base_branch,
            }),
        )
        .await?;

    // Read the ticket back so the answer carries the PR badge.
    Ok(state.store.ticket(id).await?)
}

/// Moving to `merge` on an API forge: the PR must be open and approved on the current head with green checks — then
/// the forge merges it and the ticket lands in `done`. "Request changes" sends it back to `dev` with the reviewer's
/// comments as findings. Anything else is a conflict before the ticket moves.
async fn merge_approved_pr(state: &AppState, actor: Actor, id: i64) -> Result<Ticket, FlowError> {
    state.store.ticket(id).await?;

    let Some(pr) = state.store.pr(id).await? else {
        return Err(FlowError::Conflict(format!(
            "#{id} has no pull request; move it to awaiting_approval first to open one"
        )));
    };

    if pr.state != "open" {
        return Err(FlowError::Conflict(format!(
            "#{id}'s PR #{} is {} already",
            pr.number, pr.state
        )));
    }

    let decision = review_decision(state, &pr).await?;

    match decision {
        ReviewDecision::Pending => {
            let checks = state
                .forge()
                .checks(pr.number, &pr.head)
                .await
                .map_err(|e| FlowError::Conflict(e.0))?;

            Err(FlowError::Conflict(format!(
                "PR #{} is not approved yet (checks: {checks:?}); the poller merges it once a reviewer approves",
                pr.number
            )))
        }
        ReviewDecision::ChangesRequested => {
            state.store.move_ticket(actor, id, Station::Merge).await?;

            return request_changes(state, id, &pr, actor).await;
        }
        ReviewDecision::Approved => {
            let checks = state
                .forge()
                .checks(pr.number, &pr.head)
                .await
                .map_err(|e| FlowError::Conflict(e.0))?;

            if checks != super::Checks::Success {
                return Err(FlowError::Conflict(format!(
                    "PR #{} is approved but its checks are {checks:?}; waiting for them to go green",
                    pr.number
                )));
            }

            state.store.move_ticket(actor, id, Station::Merge).await?;

            return merge_pr(state, id, &pr).await;
        }
    }
}

/// The poller's one round: every open PR whose ticket waits at `awaiting_approval`. Public so tests can tick it
/// without waiting for the interval.
pub async fn poll_once(state: &AppState) {
    let rows = match state.store.prs_open_at(Station::AwaitingApproval).await {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!("poller: cannot list open PRs: {error}");

            return;
        }
    };

    for row in rows {
        if let Err(error) = poll_pr(state, &row).await {
            tracing::warn!("poller: PR #{} of ticket #{}: {error}", row.number, row.ticket_id);
        }
    }
}

/// Starts the poller; it stops when the shutdown signal fires.
pub fn spawn_poller(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(POLL_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut shutdown = state.shutdown.subscribe();

        loop {
            tokio::select! {
                // `changed` also ends when the sender is dropped.
                _ = shutdown.changed() => break,
                _ = interval.tick() => poll_once(&state).await,
            }
        }
    })
}

/// One open PR: read its reviews and checks, then act — merge on approval, bounce on request-changes.
async fn poll_pr(state: &AppState, row: &crate::store::PrRow) -> Result<(), FlowError> {
    let id = row.ticket_id;

    match review_decision(state, row).await? {
        ReviewDecision::Pending => Ok(()),
        ReviewDecision::ChangesRequested => {
            request_changes(state, id, row, Actor::Daemon).await?;

            Ok(())
        }
        ReviewDecision::Approved => {
            let checks = state
                .forge()
                .checks(row.number, &row.head)
                .await
                .map_err(|error| FlowError::Conflict(error.0))?;

            if checks != super::Checks::Success {
                return Ok(());
            }

            merge_pr(state, id, row).await?;

            Ok(())
        }
    }
}

/// The review decision on the PR's current head, with the bot's login excluded.
async fn review_decision(state: &AppState, row: &crate::store::PrRow) -> Result<ReviewDecision, FlowError> {
    let reviews = state
        .forge()
        .reviews(row.number)
        .await
        .map_err(|error| FlowError::Conflict(error.0))?;
    let bot = state
        .forge()
        .bot_login()
        .await
        .map_err(|error| FlowError::Conflict(error.0))?;

    let reviewers = match &state.project().forge {
        ForgeKind::GitHub(config) | ForgeKind::Gitea(config) | ForgeKind::GitLab(config) => config.reviewers.clone(),
        ForgeKind::Plain => Vec::new(),
    };

    Ok(aggregate_reviews(&reviews, &row.head, &reviewers, &bot))
}

/// "Request changes": the reviewer's comments become findings, and the ticket bounces back to `dev` in a new round.
async fn request_changes(
    state: &AppState,
    id: i64,
    row: &crate::store::PrRow,
    actor: Actor,
) -> Result<Ticket, FlowError> {
    let comments = state
        .forge()
        .comments(row.number)
        .await
        .map_err(|error| FlowError::Conflict(error.0))?;

    let findings: Vec<serde_json::Value> = comments
        .iter()
        .map(|comment| json!({ "author": comment.author, "body": comment.body }))
        .collect();

    state
        .store
        .log_forge(
            id,
            "forge.changes_requested",
            format!("PR #{} requested changes ({} comment(s))", row.number, findings.len()),
            json!({ "pr": row.number, "url": row.url, "findings": findings }),
        )
        .await?;

    Ok(state.store.move_ticket(actor, id, Station::Dev).await?)
}

/// Merges the PR through the forge API and lands the ticket in `done`; a forge-side conflict bounces it to `dev`.
async fn merge_pr(state: &AppState, id: i64, row: &crate::store::PrRow) -> Result<Ticket, FlowError> {
    match state.forge().merge(row.number, MergeMethod::Merge).await {
        Ok(MergeOutcome::Merged { commit }) => {
            state.store.set_pr_state(id, "merged").await?;

            state
                .store
                .log_forge(
                    id,
                    "forge.merged",
                    format!("Merged PR #{} ({}) as {commit}", row.number, row.url),
                    json!({ "pr": row.number, "url": row.url, "head": row.head, "commit": commit }),
                )
                .await?;

            Ok(state.store.move_ticket(Actor::Daemon, id, Station::Done).await?)
        }
        Ok(MergeOutcome::NotMergeable(reason)) => {
            state
                .store
                .log_forge(
                    id,
                    "forge.merge_failed",
                    format!("Merging PR #{} failed: {reason}", row.number),
                    json!({ "pr": row.number, "url": row.url, "head": row.head, "error": reason }),
                )
                .await?;

            Ok(state.store.move_ticket(Actor::Daemon, id, Station::Dev).await?)
        }
        Err(error) => Err(FlowError::Conflict(error.0)),
    }
}

/// The PR body: the PM's report — what the ticket is, its spec and acceptance, and where the work is.
fn pr_body(ticket: &Ticket, branch: &str, head: Option<&str>) -> String {
    let mut body = String::new();

    if !ticket.description.is_empty() {
        body.push_str(&ticket.description);
        body.push_str("\n\n");
    }

    if !ticket.spec.is_empty() {
        body.push_str("## Spec\n\n");
        body.push_str(&ticket.spec);
        body.push_str("\n\n");
    }

    if !ticket.acceptance.is_empty() {
        body.push_str("## Acceptance\n\n");
        body.push_str(&ticket.acceptance);
        body.push_str("\n\n");
    }

    body.push_str(&format!("Branch `{branch}`"));

    if let Some(head) = head {
        body.push_str(&format!(" at `{head}`"));
    }

    body
}
