# Plan: the GitLab forge adapter

Status: approved and implemented, 2026-12-08. Third adapter of [design.md](design.md) section 10, after
[plan-v3-forge-github.md](plan-v3-forge-github.md) and [plan-v3-forge-gitea.md](plan-v3-forge-gitea.md). Remaining
items are in [backlog.md](backlog.md). Branch: `feat/forge-gitlab`.

## Decisions

| Question | Decision |
|---|---|
| Config | `[project] forge = "gitlab"` with `slug` (a project path, may nest: `group/sub/app`), `token` reference, `reviewers`, and `api` defaulting to `https://gitlab.com/api/v4` (self-hosted sets its own). Same `project::ApiForgeProject` as the other API forges. |
| Interface | The existing `forge::Forge` trait, unchanged: `forge/gitlab.rs` implements it, so the flow, poller, `prs` table, activity rows and card PR link work as for github/gitea. |
| API mapping | Project addressed by its **percent-encoded** path (`group%2Fproject`). MRs: `POST/GET/PUT /projects/{path}/merge_requests` (`iid`, `web_url`, head `sha`; an existing open MR is found by `?state=opened&source_branch=…`). Approval: `GET …/merge_requests/{iid}/approvals` — each approver becomes an APPROVED review bound to the MR's head `sha`. "Requested changes": an unresolved blocking discussion (`blocking_discussions_resolved: false` on the MR) becomes a synthetic CHANGES_REQUESTED review, which beats approvals in the shared aggregation. Checks: the MR's latest pipeline (`/merge_requests/{iid}/pipelines`, `success`/`skipped`/`manual` → green, `failed`/`canceled` → fail, else pending; no pipeline → green). Comments: non-system notes (`/merge_requests/{iid}/notes`). Merge: `PUT …/merge_requests/{iid}/merge` → `{state: "merged", merge_commit_sha}`; 405/406/409 are `NotMergeable`. Bot: `GET /user` (`username`). |
| Auth | GitLab personal tokens use the `PRIVATE-TOKEN: <token>` header, not `Authorization`. The shared `forge/api.rs` call helper now takes a `ForgeStyle` (GitHub/Gitea/GitLab) that decides the auth header, `Accept` and extra headers. |
| Slug validation | `is_slug` allows 2 parts for github/gitea, up to 5 for gitlab. |
| Tests | `tests/api/forge_gitlab.rs` against a mock GitLab API under `/api/v4` (one catch-all handler, so the `%2F` path survives axum matching): open MR with `PRIVATE-TOKEN` auth and encoded path; poller merge on approval + green pipeline; unresolved blocking discussions → dev round 1 with non-system notes as findings; failed pipeline does not merge, 405 merge → `forge.merge_failed` → dev. Config tests cover `forge = "gitlab"`, the gitlab.com default, and nested-slug validation. |

## Acceptance criteria

1. `forge = "gitlab"` resolves with the gitlab.com API default; a one-part slug is refused naming `project.slug`.
2. The four flow tests pass; github/gitea adapter tests still pass after the `ForgeStyle` refactor.
3. `GET /api/project` shows `forge: "gitlab"`; the Projects page renders GitLab like the others.
4. `cargo test --workspace`, clippy, web tests, `svelte-check` and build green.
