# Plan: the GitHub forge adapter

Status: approved and implemented, 2026-12-08. First forge adapter of [design.md](design.md) section 10 (milestone v3);
Gitea/Forgejo and GitLab follow the same interface. Webhooks land later — polling is the fallback the design asks
for. Remaining items are in [backlog.md](backlog.md). Branch: `feat/forge-github`.

## Decisions

| Question | Decision |
|---|---|
| Config | `[project]` gains `forge = "plain" \| "github"` (default `plain`), and for github: `slug = "owner/repo"`, `token = "env://GITHUB_TOKEN"` (a secret **reference**, never a value — design 9; the daemon resolves only `env://NAME` in this pass), `api = "https://api.github.com"` (optional, GitHub Enterprise), `reviewers = ["alice"]` (optional; empty means any reviewer counts, but never the bot account itself). `repo`, `remote` and `base_branch` stay: the local clone is still where runners work, and `remote` is where the daemon pushes the job branch before opening the PR. |
| Interface | `forge::Forge` trait (design 10): `open_pr`, `update_pr`, `review_state(pr, head_sha)`, `checks(pr, head_sha)`, `comments(pr)`, `merge(pr, method)`. Boxed futures, `Arc<dyn Forge>` in `AppState`. `PlainForge` answers the API methods with "no forge API" — its approval stays the board merge. `verify_webhook` is the webhook pass, not this one. |
| Where the flow lives | `forge/flow.rs`: opening a PR, merging on approval, the poller. REST moves and MCP moves both go through `move_with_forge`, so the PM's `ticket_move` opens a PR too. |
| Opening a PR | Moving a ticket to `awaiting_approval` with `forge = "github"`: pre-checks (repo set, a finished branch) → `git push <remote> kanban/<id>` → `open_pr(head=kanban/<id>, base=base_branch, title="#<id> <title>", body=description + spec + acceptance + last job summary)` → move → store the `prs` row → log `forge.pr_opened`. Any failure is a 409 **before** the ticket moves. An already-open PR for the branch is reused (422 → GET open PR). |
| Approval | The poller (every 10 s, started in `serve`, stopped by the shutdown signal) looks at tickets in `awaiting_approval` with an open `prs` row: `review_state` = latest review per reviewer on the current head; APPROVED from a configured reviewer (or any non-bot reviewer when `reviewers` is empty, the bot found via `GET /user`) → with `checks` green → `merge` via the API (`merge_method = "merge"`) → `prs.state = 'merged'`, log `forge.merged` (number, url, commit), ticket → `done`. CHANGES_REQUESTED → `comments` become findings in a `forge.changes_requested` row and the ticket bounces to `dev` (new round, design 5). Merge conflict (409) → `forge.merge_failed`, ticket → `dev`. Network/API errors skip the round silently (tracing::warn), no log spam. |
| Move to `merge` by hand | With github: needs an open PR (409 otherwise); checks review+checks now — approved and green → merge → `done`; changes requested → findings → `dev`; otherwise 409 "not approved yet" before the ticket moves. With plain: unchanged (local merge+push). |
| Data | Migration 015: `prs(ticket_id PK, number, url, head, state CHECK open/merged/closed, created_at, updated_at)`. `TicketSummary` gains `pr: {number, url} | null` via a LEFT JOIN, so the board card links the PR (design 11). `GET /api/project` shows the forge fields, the token as the reference only. |
| HTTP | `reqwest` with `rustls-tls-webpki-roots` + `json` (no native-tls). GitHub API version header `X-GitHub-Api-Version: 2022-11-28`, `Accept: application/vnd.github+json`, `User-Agent: harness-useful-kanban`. Timeouts: 30 s per call. |
| Token on the wire | `Authorization: Bearer <resolved>`; the resolved value never enters logs, activity or `Debug` (the forge's Debug prints the reference only). Daemon startup validates the reference resolves, so a typo fails fast. |
| Board/MCP | Card shows `PR #n` linking to the PR. No new MCP tools. MCP `ticket_move`/`ticket_route` to `awaiting_approval`/`merge` run the same forge flow as the board. |

## Acceptance criteria

1. **Config.** `[project] forge = "github"` without `slug`/`token` exits with a message naming the field; `token` must be a reference the daemon can resolve (`env://` only); `api` must be an http(s) URL. Plain stays the default and behaves exactly as before (existing forge tests untouched and green).
2. **Migration 015.** `user_version = 15`; a v14 DB migrates. `TicketSummary.pr` is set from the `prs` row.
3. **Open.** Move to `awaiting_approval` pushes `kanban/<id>` to `remote` and opens the PR (mock API in tests): `forge.pr_opened` row with number/url/branch/head, `prs` row open, card shows the PR link. No branch → 409, ticket unmoved.
4. **Approve.** Poller tick with an APPROVED review from a configured reviewer on the head + checks success → PUT merge called, `forge.merged`, ticket `done`, `prs` merged. Approval from a non-configured reviewer or from the bot does not count.
5. **Changes.** CHANGES_REQUESTED + comments → `forge.changes_requested` with the findings, ticket back in `dev` at round+1.
6. **Merge by hand.** Move to `merge`: no PR → 409; unapproved → 409; approved → merged → `done`. Conflict on merge → `forge.merge_failed` → `dev`.
7. **MCP.** `ticket_move` to `awaiting_approval` opens the PR the same way; to `merge` follows the same rules.
8. **Tests.** Unit tests for review/check aggregation; integration tests against a mock GitHub API (axum on an ephemeral port) over real git repos in temp dirs. `cargo test --workspace`, clippy, web tests and `svelte-check` green.
