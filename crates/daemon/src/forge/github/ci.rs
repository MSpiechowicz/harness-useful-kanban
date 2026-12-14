//! Live GitHub checks for the exact pull request revision shown to the user.
use super::{Call, CheckRun, Checks, ForgeError, GitHub};
use serde::{Deserialize, Serialize};

#[derive(Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum State {
    Failed,
    Pending,
    Passed,
    None,
}

#[derive(Serialize)]
pub(crate) struct Status {
    pub head: String,
    pub state: State,
    pub failures: Vec<Failure>,
}

#[derive(Serialize)]
pub(crate) struct Failure {
    pub name: String,
    pub job: Option<u64>,
    #[serde(skip)]
    id: u64,
}

#[derive(Deserialize)]
struct Runs {
    total_count: usize,
    check_runs: Vec<Run>,
}
#[derive(Deserialize)]
struct Run {
    id: u64,
    name: String,
    #[serde(flatten)]
    check: CheckRun,
    app: Option<App>,
    details_url: Option<String>,
}
#[derive(Deserialize)]
struct App {
    slug: String,
}
#[derive(Deserialize)]
struct Legacy {
    state: String,
    total_count: usize,
}
#[derive(Deserialize)]
struct Pull {
    merged: Option<bool>,
    merge_commit_sha: Option<String>,
    state: String,
    head: Ref,
    base: Ref,
    draft: Option<bool>,
}
#[derive(Deserialize)]
struct Ref {
    sha: String,
    #[serde(rename = "ref")]
    branch: String,
}

impl GitHub {
    pub(crate) async fn external_merge(
        &self,
        number: i64,
        ticket: i64,
        base: &str,
    ) -> Result<Option<(String, String)>, ForgeError> {
        let call = self.call();
        let pr: Pull = call.get(&format!("/repos/{}/pulls/{number}", call.slug)).await?;
        if pr.state == "open" {
            return Ok(None);
        }
        if pr.merged == Some(true)
            && pr.state == "closed"
            && pr.head.branch == format!("kanban/{ticket}")
            && pr.base.branch == base
            && let Some(commit) = pr.merge_commit_sha
        {
            return Ok(Some((pr.head.sha, commit)));
        }
        Err(ForgeError(
            "PR closed without a confirmed merge into the project base".into(),
        ))
    }

    pub(crate) async fn ci(&self, number: i64, ticket: i64, base: &str) -> Result<Status, ForgeError> {
        let call = self.call();
        let repo = format!("/repos/{}", call.slug);
        let pr: Pull = call.get(&format!("{repo}/pulls/{number}")).await?;
        let head = pr.head.sha;
        if pr.state != "open"
            || pr.draft == Some(true)
            || pr.head.branch != format!("kanban/{ticket}")
            || pr.base.branch != base
            || head.len() != 40
            || !head.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(ForgeError(
                "Expected an open, ready PR on the ticket branch and project base".into(),
            ));
        }
        checks_for_commit(&call, head).await
    }

    pub(crate) async fn rerun(&self, job: u64) -> Result<(), ForgeError> {
        let call = self.call();
        let response = call
            .send_raw(
                reqwest::Method::POST,
                &format!("/repos/{}/actions/jobs/{job}/rerun", call.slug),
                None,
            )
            .await?;
        if !response.status().is_success() {
            return Err(ForgeError(format!(
                "GitHub refused the retry ({}). Check Actions write access.",
                response.status()
            )));
        }
        Ok(())
    }

    pub(crate) async fn diagnostics(&self, status: &Status) -> (String, bool) {
        let call = self.call();
        let mut text = String::new();
        let mut useful = false;
        for failure in status.failures.iter().take(5) {
            text.push_str(&format!("\n{}", failure.name));
            let per_check = 8000 / status.failures.len().clamp(1, 5);
            let log = match failure.job {
                Some(job) => job_log(&call, job).await,
                None => None,
            };
            let evidence = match log {
                Some(log) => log,
                None => annotations(&call, failure.id).await,
            };
            useful |= !evidence.is_empty();
            text.push('\n');
            text.extend(evidence.chars().take(per_check));
        }
        (text, useful)
    }
}

/// GitHub redirects the job log to a short-lived download. Never persist its URL
/// or the raw log. Keep a bounded tail, since failures usually end the job.
async fn job_log(call: &Call, job: u64) -> Option<String> {
    const LIMIT: usize = 2 * 1024 * 1024;
    let path = format!("/repos/{}/actions/jobs/{job}/logs", call.slug);
    let mut response = call.send_raw(reqwest::Method::GET, &path, None).await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut tail = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        tail.extend_from_slice(&chunk);
        if tail.len() > 2 * LIMIT {
            tail.drain(..tail.len() - LIMIT);
        }
    }
    let log = String::from_utf8_lossy(&tail[tail.len().saturating_sub(LIMIT)..]);
    let excerpt = error_excerpt(&log)?;
    let token = call.token().ok()?;
    Some(excerpt.replace(&token, "***"))
}

fn generic(message: &str) -> bool {
    message.contains("Process completed with exit code") || message.contains("Process exited with code")
}

async fn annotations(call: &Call, id: u64) -> String {
    #[derive(Deserialize)]
    struct Annotation {
        path: String,
        start_line: u64,
        message: String,
    }
    let mut text = String::new();
    if id != 0
        && let Ok(notes) = call
            .get::<Vec<Annotation>>(&format!("/repos/{}/check-runs/{id}/annotations?per_page=10", call.slug))
            .await
    {
        for note in notes {
            if !generic(&note.message) && !note.message.trim().is_empty() {
                text.push_str(&format!("{}:{} {}\n", note.path, note.start_line, note.message));
            }
        }
    }
    text
}

fn clean_line(line: &str) -> String {
    let line = match line.split_once(' ') {
        Some((timestamp, rest)) if timestamp.ends_with('Z') && timestamp.contains('T') => rest,
        _ => line,
    };
    let mut chars = line.chars().peekable();
    let mut text = String::new();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.next_if_eq(&'[').is_some() {
            chars.find(|c| ('@'..='~').contains(c));
        } else if !ch.is_control() {
            text.push(ch);
        }
    }
    text
}

fn error_excerpt(log: &str) -> Option<String> {
    let lines = log.lines().map(clean_line);
    let mut excerpt = String::new();
    let mut remaining = 0;
    for line in lines {
        let lower = line.to_ascii_lowercase();
        let lower = lower.trim_start();
        if generic(&line)
            || lower.starts_with("shell:")
            || lower == "env:"
            || lower.starts_with("##[") && !lower.starts_with("##[error]")
        {
            remaining = 0;
            continue;
        }
        if lower.starts_with("fail ")
            || [
                "error:",
                "error[",
                "##[error]",
                "failed",
                "panicked at",
                "exception:",
                "assertionerror",
                "error ts",
            ]
            .iter()
            .any(|marker| lower.contains(marker))
        {
            remaining = 14;
        }
        if remaining > 0 {
            remaining -= 1;
            if [
                "authorization:",
                "token=",
                "token:",
                "password",
                "secret",
                "api_key",
                "bearer ",
                "github_pat_",
                "ghp_",
                "sig=",
            ]
            .iter()
            .any(|key| lower.contains(key))
            {
                continue;
            }
            excerpt.extend(line.chars().take(500));
            excerpt.push('\n');
            if excerpt.len() >= 8000 {
                break;
            }
        }
    }
    (!excerpt.is_empty()).then_some(excerpt)
}

pub(super) async fn checks_for_commit(call: &Call, head: String) -> Result<Status, ForgeError> {
    let path = format!("/repos/{}/commits/{head}", call.slug);
    let mut runs = Vec::new();
    for page in 1..=10 {
        let batch: Runs = call.get(&format!("{path}/check-runs?per_page=100&page={page}")).await?;
        runs.extend(batch.check_runs);
        if runs.len() == batch.total_count {
            break;
        }
        if page == 10 || runs.len() > batch.total_count {
            return Err(ForgeError("Incomplete check results".into()));
        }
    }
    let legacy: Legacy = call.get(&format!("{path}/status")).await?;
    let mut pending = legacy.total_count > 0 && legacy.state != "success";
    let mut failures = Vec::new();
    let mut passed = legacy.total_count > 0 && legacy.state == "success";
    if matches!(legacy.state.as_str(), "failure" | "error") {
        failures.push(Failure {
            name: "Commit status".into(),
            job: None,
            id: 0,
        });
    }
    for run in runs {
        match run.check.outcome() {
            Checks::Pending => pending = true,
            Checks::Success => passed |= run.check.conclusion.as_deref() == Some("success"),
            Checks::Failure => {
                let job = run
                    .app
                    .is_some_and(|app| app.slug == "github-actions")
                    .then(|| run.details_url?.rsplit_once("/job/")?.1.parse().ok())
                    .flatten();
                failures.push(Failure {
                    name: run.name,
                    id: run.id,
                    job,
                });
            }
        }
    }
    let state = if !failures.is_empty() {
        State::Failed
    } else if pending {
        State::Pending
    } else if passed {
        State::Passed
    } else {
        State::None
    };
    Ok(Status { head, state, failures })
}
