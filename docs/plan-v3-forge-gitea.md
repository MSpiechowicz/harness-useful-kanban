# Plan: the Gitea forge adapter (Forgejo, Codeberg)

Status: approved and implemented, 2026-12-08. Second adapter of [design.md](design.md) section 10, after
[plan-v3-forge-github.md](plan-v3-forge-github.md); GitLab follows. Remaining items are in
[backlog.md](backlog.md). Branch: `feat/forge-gitea`.

## Decisions

| Question | Decision |
|---|---|
| Config | `[project] forge = "gitea"` with the same keys as github (`slug`, `token` reference, `reviewers`), plus a **required** `api` — the API base including `/api/v1`, e.g. `https://codeberg.org/api/v1`. There is no universal default. The github/gitea settings share one struct, `project::ApiForgeProject`. |
| Interface | The existing `forge::Forge` trait, unchanged: `forge/gitea.rs` implements it for the Gitea API, so `forge/flow.rs` (open at `awaiting_approval`, poller, merge on approval, changes-requested bounce, `prs` table, activity rows, card PR link) works as is. |
| API mapping | Pulls: `POST/GET/PATCH /repos/{slug}/pulls…` (open; an existing open pull for the head is found by listing `?state=open` and matching `head.ref`). Reviews: `/pulls/{n}/reviews` with states `approved` / `requested_changes` mapped onto the shared `ReviewState`. Checks: the combined commit status `/commits/{sha}/status` (`success`/`warning` → green, `pending` → wait, `error`/`failure` → fail) — Gitea has no check-runs. Comments: `/issues/{n}/comments`. Merge: `POST /pulls/{n}/merge` with `{"Do": "merge"}`; 405/409 are `NotMergeable`. Bot: `GET /user`. Auth: `Authorization: token <token>` (Gitea's scheme), resolved from the same `env://` reference rule. |
| Shared HTTP | `forge/api.rs` holds the common authenticated JSON call (client, timeout, scheme, Accept, extra headers), used by both adapters; github.rs was refactored onto it. |
| Tests | `tests/api/forge_gitea.rs` drives the flow against a mock Gitea API under `/api/v1` over real git repos: open + `token` auth header + PR badge + pushed branch; poller merge on `approved` + `success` with `{"Do":"merge"}`; `requested_changes` → dev round 1 with findings; pending status does not merge; 405 merge → `forge.merge_failed` → dev. Startup config tests cover `forge = "gitea"` resolution and the missing-`api` error. |

## Acceptance criteria

1. `forge = "gitea"` without `api` fails config with a message naming `project.api`; with it, `ForgeKind::Gitea` carries slug/token/api/reviewers.
2. The flow tests above pass; the github adapter's tests still pass unchanged (shared flow, shared `ApiCall`).
3. `GET /api/project` shows `forge: "gitea"` with the same fields; the Projects settings page renders Gitea like GitHub.
4. `cargo test --workspace`, clippy, web tests, `svelte-check` and build green.
