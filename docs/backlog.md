# Backlog: deferred work

Everything a coding pass left out of its scope, so the next pass does not lose it. Each item names the plan that
deferred it. Remove an item when a pass delivers it; add new ones at the end of each pass.

Plans: [v0 walking skeleton](plan-v0-walking-skeleton.md) (WS), [v0 MCP server](plan-v0-mcp-server.md) (MCP),
[v0 squad, seats and jobs](plan-v0-squad-jobs.md) (JOBS),
[v0 local runner](plan-v0-local-runner.md) (RUNNER).
Milestones follow [design.md](design.md) section 15.

## v0 (still open)

- [x] The train gained `security_review` (between review and awaiting_approval; the PM picks the stations per ticket
      and may skip it when the task does not need it) and `cancelled` (terminal; an agent that finds a ticket already
      implemented or no longer relevant moves it there). Delivered 2026-12-07: protocol enum + migration 007
      (tickets table rebuilt for the new CHECK), `security_review` runs the reviewer role, the MCP flow rule allows
      forward picks, back-to-dev from test/review/security_review/awaiting_approval/merge, and to `cancelled` from
      any station; `done` and `cancelled` are terminal over MCP. Board moves by hand stay unchecked.

- [x] Plain-git forge: approve on the board, the daemon merges and pushes (WS, design 10). Delivered 2026-12-07:
      moving a ticket to `merge` merges its newest finished branch into `[project] remote`/`base_branch` (defaults
      `origin`/`main`) in a temporary worktree and pushes; the ticket lands in `done` (`forge.merged`) or back in
      `dev` on a conflict or rejected push (`forge.merge_failed`); the move is a 409 when no `repo` is set or no job
      finished with a branch.
- [x] MCP servers for the agent, configured per role and traveling in `job.start` (later our `task_*`). Delivered
      2026-12-07 with the rest of "Agent configuration per role" (`[squad.<role>.agent]`: permission mode, allowed /
      disallowed tools, `claude_md`, extra prompt; the runner floor is `--allow-bypass`); and 2026-12-07 again with
      the MCP servers themselves: `[squad.<role>.agent.mcp_servers.<name>]` (stdio `command`/`args`/`env`, or http
      `url`) travels in `job.start` as `agent.mcp_servers` and the runner passes it as `--mcp-config` under
      `--strict-mcp-config`; with none configured the job still gets `{"mcpServers":{}}`. (RUNNER follow-up)
- [x] MCP tools for the PM: `ticket_spec`, `ticket_route`, `task_answer` (MCP, design 13). Delivered 2026-12-07:
      `ticket_spec` writes the ticket's `spec`/`acceptance` (migration 006) and logs `ticket.spec` with the fields that
      changed; `ticket_route` moves the ticket as actor `mcp`; `task_answer` logs `task.answered` with the question
      (given, or the newest `ask` event of the ticket's jobs) and the answer.
- [x] MCP tools for workers: `task_get`, `task_update`, `task_done`, `task_ask` (MCP, design 13). Delivered
      2026-12-07: `task_get` returns the job and its ticket (the handoff packet); `task_update`/`task_ask` append
      progress/ask events to a running job's log (refused when the job is not running); `task_done` finishes a running
      job as done, logged as actor `mcp`, with `head` given or read from the project repository's branch
      (`forge::branch_head`). Scoping the calls to the caller's own job waits for per-job tokens.
- [x] MCP tools for secrets: `secret_list`, `secret_request` (MCP, design 13). Delivered 2026-12-07, names only
      (design 9: values never cross MCP): `[project] secrets` declares the reference names, `secret_list` returns
      them, and `secret_request` logs a `secret.requested` activity row (actor `mcp`, ticket optional) for the user
      to provide out of band. Providers and per-job resolution are the v1 "Secrets" item.
- [x] `ticket_list` with filters over MCP (MCP). Delivered 2026-12-07: `ticket_list` returns the same
      `{"items": […]}` as REST `GET /api/tickets`, oldest first, with an optional `station` filter (enum in the
      schema, unknown stations refused listing the nine).
- [x] Validate PM-driven moves against the section-5 flow; manual moves to any station bypass it today (WS risks).
      Delivered 2026-12-07: `Station::allows_flow_to` (protocol) allows one step forward along the train or back to
      `dev` from test/review/awaiting_approval/merge; `ticket_move` and `ticket_route` over MCP check it and refuse
      with a message naming both stations. REST moves on the board stay unchecked, as before.

- [x] Queue priority from design 5 (parked, then rework, then new); the queue is FIFO today (JOBS). Delivered
      2026-12-07: `claim_next` orders queued jobs by "ticket already has another job" (in flight, i.e. rework)
      first, then oldest first within each group. Parked jobs are still not in the queue — they resume through
      their own session once parking lands.

- [x] Nine roles mapped onto the train, and a per-ticket route (JOBS, design 4/5). Delivered 2026-12-07: the squad
      roles are `pm`, `scout`, `planner`, `designer`, `backend`, `frontend`, `tester`, `reviewer`,
      `security_reviewer` — scout and planner serve `spec`, designer serves `design`, backend and frontend serve
      `dev`, tester serves `test`, reviewer serves `review`, security_reviewer serves `security_review`; migration
      009 rebuilds the jobs table for the new role/station lists (legacy `developer` jobs become `backend`).
      `job_dispatch` takes an optional `role` and refuses a role that does not serve the station. The PM sets the
      ticket's route with `ticket_route { stations }` (migration 008): it must start at the current station and
      follow the train order, is logged as `ticket.routed`, and later MCP moves must stay on it (back to dev with
      findings, or to cancelled, still allowed; a rework move consumes it; empty clears it). On the board the
      stations that share a team share a column — Spec (spec + design, scout/planner/designer), Development (dev,
      backend + frontend), Review (review + security_review, reviewer + security_reviewer) — with the roles named
      in the column header and a station tag on cards in multi-station columns.
- [x] Rework loop: increment `ticket.round`, round caps, PM re-plan (JOBS, design 5). Delivered 2026-12-08:
      `Station::is_rework` (protocol) names the bounce — back to `dev` from test/review/security_review/
      awaiting_approval/merge — and `MAX_ROUNDS = 3`; `move_to` starts a new round on a rework move (stored
      `round + 1`, shown as `r<round + 1>` in job keys) and logs it on the `ticket.moved` row (`round` column,
      `data.round`, summary "(round rN)"); past the cap the move is a 409 / MCP `isError` ("round 3 of at most 3;
      the PM re-plans or escalates") refused before any open job is cancelled, so a dispatch in the new round gets
      `#N/dev/r<round+1>` automatically. Board moves raise the round too; the flow-order check stays MCP-only.
- [x] Parking and resume (`parked` is in the schema, unused) (JOBS). Delivered 2026-12-08: `task_ask` on a running
      job appends the `ask` event and parks the job in one transaction (`running → parked`, seat freed,
      `job.parked` row; the reply is "asked, end your turn"); `task_answer` logs `task.answered` and resumes the
      ticket's parked job in the same transaction (`parked → running` on a free seat of its role, `job.resumed`),
      refused with nothing logged when no seat is free. Parked jobs still hold their ticket (no second dispatch)
      are not in the claim queue, and cancel like queued/running ones; the board listens for `job.parked` /
      `job.resumed`. The runner-side session save/restore behind resume is v2 (design 15); in v0 a resumed job
      simply runs again on its seat.
- [x] MCP `job_cancel` and `job_list` tools (JOBS). Delivered 2026-12-08: `job_list {ticket?, state?, before?, limit?}`
      returns the same paged `{"items", "next_before"}` as REST `GET /api/jobs` (newest first, `state` enum in the
      schema, limit ≤ 200, default 50) and `job_cancel {job}` cancels a queued/running/parked job as actor `mcp`
      (already-cancelled is a no-op, done/failed refused) — 18 tools now. Still unscoped: one token gives every
      caller full board rights (the per-job tokens item).
- [x] Card badge = newest job at the current station in any round; after a rework bounce the card shows the previous
      round's job until a new dispatch. Decided 2026-12-08 once rounds incremented: filter by round. The badge join is
      now `station = t.station AND round = t.round`, so a bounced card shows no badge until the new round is
      dispatched (the badge is the seat working on the card now, design 11); the previous round's job stays visible
      in the ticket's Jobs list.
- [x] Tests: two truly concurrent dispatches (one 201, one 409) and a rollback of a failed cancel-on-move (JOBS review).
      Delivered 2026-12-08: `two_concurrent_dispatches_on_one_ticket_yield_one_201_and_one_409` fires two
      `POST /api/jobs` together (one 201, one 409, exactly one `job.queued` row and one hub event), and
      `a_refused_move_rolls_back_the_cancel_of_the_open_job` moves a ticket with a running job past the round cap:
      the 409 leaves the job running on its seat, the ticket unmoved and the log unchanged — the cancel and the
      move commit in one transaction.
- [x] Board: the Jobs list keeps the previous ticket's jobs until the new load returns; no "load more" past 50 jobs
      (JOBS review). Delivered 2026-12-08: `TicketJobs` drops the list (and its paging cursor) as soon as `ticketId`
      changes, before the new load returns, and gains a "Load more" button that pages with `before=next_before`;
      a refresh merges the fresh first page with the pages already loaded (jobs are append-only, so ids dedup).


- [x] The daemon token file is readable by the agent (same user, `HOME` passed); real fix is isolation (RUNNER
      review). Delivered-by-docker 2026-12-08: a docker job mounts an empty home at `/home/agent`, so the real
      `HOME` — and with it the token file — is never inside the container; a `process` job still runs as the
      runner's user, as documented
- [x] SIGKILL/OOM of the runner leaves the agent running until the next runner start sweeps it (RUNNER review).
      Delivered-by-docker 2026-12-08: the next runner start removes leftover `harness-kanban-job-*` containers
      (`docker::sweep`); a process job's agent is swept by `pids::sweep` at the next start
- [x] The Bash git allowlist is convenience, not containment: the agent's own `git add`/`git commit` still run the
      repo's filters and hooks, and Edit/Write/Bash limits are Claude's permission checks, not a sandbox. Real
      containment is `runtime = "docker"`, delivered 2026-12-08 (per-job container, worktree mounted at `/work`,
      empty home per job); a process job still runs as the runner's user
- [x] Two runners sharing one work-dir can race on `.pids`, `release_branch` and `worktree prune`; lock the work-dir
      per runner (RUNNER review). Delivered 2026-12-08: the runner takes an exclusive non-blocking `flock` on
      `<work-dir>/.lock` at start (`lock::acquire`, held in `Shared` for the process's life, so SIGKILL releases it);
      a second runner on the same folder exits with `RunError::WorkDir` naming the holder's pid from the file. Off
      Unix there is no `flock` and the folder is not locked. (nix gained the `fs` feature.)
- [x] Aborted jobs leave their worktree until the same branch runs again; at runner start, after `pids::sweep`,
      remove clean `job-*` worktrees this runner does not hold (RUNNER review). Delivered 2026-12-08:
      `git::sweep_worktrees` runs at runner start after `pids::sweep` (the work-dir lock guarantees this is the only
      runner): every `job-*` folder directly in the work folder whose repo is found through its `.git`/`commondir` is
      removed when `why_kept` says it is clean, and kept otherwise (uncommitted changes, nested repo, unreadable) —
      same rule as `Worktree::finish`.
- [x] Repos with real submodules never get job worktrees auto-removed (kept with the nested-repo reason) (RUNNER review).
      Kept by design, delivered 2026-12-08: `why_kept` refuses any worktree whose index holds a gitlink (a nested
      repository) or that has uncommitted changes, and the start sweep (`sweep_worktrees`) applies the same rule;
      covered by the nested-repository and dirty-worktree tests.
- [x] `pids::read_record` TOCTOU: a file swapped for a FIFO between the check and `open` blocks; needs `O_NONBLOCK`
      (nix `fs` feature) (RUNNER review). Delivered 2026-12-08: on Unix the record is opened `O_RDONLY|O_NONBLOCK`
      and judged through `fstat` on the open file (regular, ≤ 256 bytes), never through the path, so a swapped FIFO
      is refused at once instead of blocking the open; reads of regular files are unaffected. Non-Unix keeps the
      old check-then-open.
- [x] The runner's git timeout kills git but not grandchildren it spawned (e.g. a filter program) (RUNNER review).
      Delivered 2026-12-08: every git the runner starts now leads its own process group
      (`process_group(0)`); `Git::run_within` waits on git itself and then sweeps the group
      (`process::sweep_group`), and on timeout kills the whole group (`process::kill_tree`, SIGKILL on Unix,
      `taskkill /T` on Windows) — so a filter program git started dies with it and cannot hold the pipes open.
      `process::kill`/`sweep` are now `pub(crate) kill_tree`/`sweep_group`.
- [x] Read-only roles have no Bash allowlist and rely on Claude's `manual` classification for `git log --output`.
      Verified in a real run 2026-12-08 (Claude Code 2.1.337, haiku, `manual` + `--permission-prompts none`): the
      command is classified as requiring approval and is denied with no approval surface, so
      `git log --output=<path>` never writes the file (RUNNER review)
- [x] Real run 2026-12-07 (Claude Code 2.1.337, haiku, effort low): a dev job made `HELLO.md`, committed on
      `kanban/1` with both trailers, ended `done` in ~10 s for $0.006; cancel killed the agent and removed the clean
      worktree. Stream-json shapes match the parser. Delivered 2026-12-08: the sanitized raw transcript is saved as
      `crates/runner/tests/fixtures/claude-stream-json.txt` and parsed line by line in a `stream` test (RUNNER smoke)
- [x] Jobs run with `--setting-sources ""` and `--safe-mode`: the repository's own CLAUDE.md is not loaded either
      (verified in a real run 2026-12-08, Claude Code 2.1.337: a repo CLAUDE.md instruction did not reach the
      agent's reply); a role that needs it sets `squad.<role>.agent.claude_md = true`, which appends it via
      `--append-system-prompt-file`. The built-in Co-Authored-By trailer is now switched off: every job also gets
      `--settings {"attribution":{"commit":"","pr":""}}`, verified 2026-12-08 to apply even with
      `--setting-sources ""` and to leave the commit message without the trailer, so commits carry only the
      runner's Kanban trailers (RUNNER smoke)
- [x] Execute `runtime = "docker"` jobs (contract is in place; the v0 runner offered only `process`) (RUNNER).
      Delivered 2026-12-08: the runner offers `docker` when `docker version` answers (`--docker <path>`, default
      `docker`). A docker job's worktree is still made on the host by the runner's safe git and mounted at `/work`;
      an empty per-job home folder is mounted at `/home/agent` as `HOME`; the container runs as the runner's user on
      Unix, gets only the allowlisted env (`-e NAME=VALUE`, `HOME` overridden), and runs the image's CLI named after
      `--claude`'s file name. The container is named `harness-kanban-job-<job>-<pid>-<millis>` (the pid keeps two
      runners on one daemon from colliding) and is removed with `docker rm -f` when the job ends, including after a
      cancel or timeout; leftover job containers are swept at runner start. Paths on the agent's command line name
      the container's view (`/work`), while files are checked on the host (`claude::args_in`).

## v1 and later

- [x] More than one seat per role; `seats > 1` was refused in v0 (JOBS). Delivered 2026-12-08: `squad.<role>.seats`
      takes 1 to 16 (`MAX_SEATS`, default 1); the claim and resume paths already picked a free seat of the role, and
      the runner gained `--slots <n>` (1 to 16, default 1) so one runner can work several seats at once — the daemon
      hands a runner jobs while `owned < slots`, so `seats > 1` splits a role's work over several runners or over
      one runner with several slots
- [x] Settings → Squad backed by the DB, with a TOML import (JOBS). Delivered 2026-12-08: migration 010 adds the
      `squad` table; `Store::open` seeds it from the config file's `[squad]` tables only while the table is empty,
      and every claim/dispatch/status call reads it per transaction, so the database is the source of truth.
      `PUT /api/squad` replaces the squad (validated like the file; logged as `squad.updated`) and applies to jobs
      queued from then on — no restart; `POST /api/squad/import` re-imports the `[squad]` tables from the config file
      (`--config` / `HARNESS_KANBAN_CONFIG` / `<data dir>/config.toml`). A job already queued still keeps what it
      was queued with
- [x] Runner labels and `requires` per role (JOBS, design 4). Delivered 2026-12-08: the runner takes repeatable
      `--label <name>` flags (validated: 1 to 64 chars of letters, digits and `- _ .`, not starting with `-`) and
      advertises them in the hello's `capabilities.labels`; a role's `[squad.<role>] requires = [...]` is stored in
      the squad table (migration 011), validated the same way, settable via `PUT /api/squad`, shown in
      `GET /api/squad`, and `claim_next` hands a job only to a runner whose labels cover every entry of the role's
      `requires`
- [x] Budgets and limits per job (JOBS). Delivered 2026-12-08: `Limits` gained an optional `max_cost_usd`
      (additive over the wire, serde-defaulted, so an older peer still speaks); each role's
      `[squad.<role>.limits] timeout_secs / max_cost_usd` is stored in the squad table (migration 012) and copied
      into the job row at dispatch, so a queued job keeps the limits it was queued with; `job.start` carries them
      instead of the hardcoded 1800 s. The runner enforces the wall-clock timeout as before and now also stops the
      agent and fails the job ("cost budget is spent: $X of $Y") when the reported cumulative cost reaches the
      budget. Validated: timeout 1..=86400 s, cost 0 < x <= 1e6 USD; settable via `PUT /api/squad`, shown in
      `GET /api/squad` and on the job

- [x] Per-job, scoped tokens and job-scoped MCP access; today one token gives every MCP caller full board rights, and
      `actor: "mcp"` does not tell callers apart (MCP, design 6). Delivered 2026-12-08: each claim mints a random
      job token (migration 013 stores only its SHA-256 hash) and sends it in `job.start`; the runner passes it to the
      agent as `HARNESS_KANBAN_JOB_TOKEN` (also inside docker jobs) and names the board's `/mcp` in the prompt. On
      `/mcp` the token unlocks only that job's `task_get`/`task_update`/`task_ask`/`task_done` (with `job` = its own
      id) and those calls are logged as `job#<id>`; every other tool is refused, the REST API and `/runner` reject
      the token outright, and the token dies with the job (the lookup joins on the open states) — no cleanup
- [x] Container runner, isolation, per-job home folders (WS, design 6, 8). Delivered-by-docker 2026-12-08:
      `runtime = "docker"` jobs run in a per-job container (worktree mounted at `/work`, empty per-job home at
      `/home/agent`, `--user uid:gid`, allowlisted env via `-e`), named `harness-kanban-job-<job>-…` and removed
      with `docker rm -f` when the job ends; `docker::sweep` at runner start clears leftovers. A `process` job still
      runs as the runner's user, as documented
- [x] Secrets (WS, design 9). Delivered 2026-12-08: `[squad.<role>.env]` maps environment variable names to
      secret references (migration 014 stores the map on the squad and, copied at dispatch, on the job; settable
      via `PUT /api/squad`, shown in `GET /api/squad` and `secret_list`). References only ever travel — `job.start`
      carries them and the runner resolves them with its own access; the first bundled provider is `env://NAME`
      (the runner's own environment, which the agent never inherits). Resolved values join only that job's agent
      environment (docker included), are masked (`***`) out of every event, summary and error the runner streams
      back, and an unresolvable reference fails the job before the agent starts. `secret_request` still logs the
      name only. Accepted limit, per the design: an agent can read its own container, so the protection is scope
- [x] Forge adapter: GitHub (WS, design 10). Delivered 2026-12-08: `[project] forge = "github"` with `slug`,
      `token` (a secret reference, `env://NAME` only on the daemon in v0), `api` (GH Enterprise) and `reviewers`;
      migration 015 adds the `prs` table and the card links the PR. Moving a ticket to `awaiting_approval` pushes its
      branch and opens the PR (REST and MCP moves both); a poller (10 s) merges it through the API once a configured
      reviewer approves on the current head with green checks (`forge.merged`, ticket to `done`), and "request
      changes" bounces it to `dev` in a new round with the reviewer's comments as findings (`forge.changes_requested`);
      a forge-side conflict is `forge.merge_failed` back to `dev`. Moving to `merge` by hand merges only an approved
      PR, else 409. Plan: [plan-v3-forge-github.md](plan-v3-forge-github.md). Webhooks are the fallback's counterpart
      below.
- [x] Forge adapter: Gitea (the Gitea API — Forgejo and Codeberg, WS, design 10). Delivered 2026-12-08:
      `forge = "gitea"` with `slug`, `token` reference, a required `api` base (`https://codeberg.org/api/v1`) and
      `reviewers`; `forge/gitea.rs` implements the shared `forge::Forge` trait (pulls, reviews `approved` /
      `requested_changes`, combined commit status as checks, comments, `POST …/merge` with `{"Do": "merge"}`,
      `Authorization: token …`), so the flow, poller, `prs` table and activity rows are the github ones. Plan:
      [plan-v3-forge-gitea.md](plan-v3-forge-gitea.md).
- [x] Forge adapter: GitLab (WS, design 10). Delivered 2026-12-08: `forge = "gitlab"` with `slug` (may nest,
      `group/sub/app`), `token` reference, `api` defaulting to `https://gitlab.com/api/v4` and `reviewers`;
      `forge/gitlab.rs` implements the shared `forge::Forge` trait — merge requests addressed by the percent-encoded
      project path, approvals as APPROVED reviews on the head sha, unresolved blocking discussions as "requested
      changes", the latest pipeline as checks, non-system notes as comments, `PUT …/merge` with `PRIVATE-TOKEN` auth.
      The shared authenticated call helper is now `forge/api.rs` with a per-forge `ForgeStyle`. Plan:
      [plan-v3-forge-gitlab.md](plan-v3-forge-gitlab.md).
- [x] Forge webhooks: `verify_webhook` plus a `/webhooks/<forge>` endpoint with signature verification, so approval
      is seen at once instead of on the next poll (WS, design 10). Delivered 2026-12-08: `project.webhook_secret`
      (a secret reference, `env://…`) configures the endpoint; `POST /webhooks/<forge>` takes no board token — the
      forge's signature over the raw body is the credential (GitHub `X-Hub-Signature-256: sha256=…`, Gitea
      `X-Gitea-Signature`, GitLab `X-Gitlab-Token`, HMAC-SHA256 computed in `forge/webhook.rs` with constant-time
      comparison) — and a verified event wakes the poller immediately. A foreign `Origin` is refused; without a
      configured secret the endpoint answers 401 and the 10 s poll stays the only way. Polling still runs as the
      fallback, since a webhook can be lost. Tests: `tests/api/webhooks.rs`, `forge/webhook.rs` unit tests, config
      parse cases.
- [x] Multi-user sign-in (WS, design 12). Delivered 2026-12-09: migration 021 adds the `users` table (username
      unique, Argon2id PHC hash, never returned) and `sessions.user_id`; `POST /api/session` takes `{"token": …}`
      as before or `{"username": …, "password": …}` — a password session belongs to the user, a token session to
      no one, and a wrong password and an unknown username answer the same 401; `GET /api/session` returns who the
      session is. `GET /api/users` lists names for any sign-in; `POST /api/users` creates one with the bearer token
      only (a cookie session gets 403; taken username 409, invalid username or empty password 400). CLI:
      `harness-useful-kanban user add NAME` (password from stdin) and `user list`. The board's sign-in page has a
      Token/Password switch. Passwords cross only while the daemon is loopback-only — TLS below. Tests:
      `tests/api/users.rs`, `tests/startup/db.rs` migration twenty-one, `tests/startup/binary.rs` user commands,
      `web` SignIn tests, `password.rs` unit tests. Still open: activity rows do not name the user yet, and there
      is no Users settings page.
- [ ] Team databases: the board store on MongoDB / DocumentDB instead of SQLite (WS, design 12).
      The libSQL and PostgreSQL slices are delivered — see the checked items below.
- [x] Team databases, the PostgreSQL slice: the board store on a remote PostgreSQL database (`postgres://`
      / `postgresql://`) instead of the local SQLite file (WS, design 12). Delivered 2026-12-09: `db::Backend`
      gains `Postgres { endpoint, password }`, a third driver behind the unified `db::Connection`
      (`db/pg.rs`: `?N`→`$N` translation, `lastval()` for the rowid, an advisory lock for `BEGIN IMMEDIATE`,
      the schema version in a `_schema` table); the 21 migrations have a PostgreSQL dialect under
      `migrations/pg/` (identity columns, `IS JSON` checks, plpgsql append-only triggers, constraint swaps
      instead of table rebuilds). TLS is required off loopback (`sslmode=disable` refused; `prefer` raised to
      `require`), rustls with the platform roots or the `sslrootcert` PEM; on loopback `sslmode` is followed.
      The password never travels in the URL — it is the `[database] token` / `HARNESS_KANBAN_DATABASE_TOKEN`
      secret. Tests: `tests/team/postgres.rs` against a real PostgreSQL when
      `HARNESS_KANBAN_TEAM_POSTGRES_URL` is set (the `team-backends` CI job starts one, pinned by digest),
      endpoint rules and config resolution in `tests/startup`, the `db::pg` unit tests.
- [x] Team databases, the libSQL slice: the board store on a remote libSQL database (`libsql://` / `https://`,
      plain `http://` on loopback only) instead of the local SQLite file (WS, design 12). Delivered 2026-12-09:
      `db::Backend` picks the local file (the default, unchanged) or a remote libSQL URL from `[database] url` /
      `HARNESS_KANBAN_DATABASE_URL`, with the token from `HARNESS_KANBAN_DATABASE_TOKEN` or an `env://NAME`
      reference in the file; one rusqlite-shaped `db::Connection` API serves both drivers, so the whole store runs
      on either. `GET /api/data` reports `database_kind`, the redacted location and `database_reachable`.
      Tests: `tests/team/main.rs` against a real libSQL server when `HARNESS_KANBAN_TEAM_LIBSQL_URL` is set (the
      `team-backends` CI job starts one), endpoint rules and config resolution in `tests/startup`, the
      `db::endpoint` unit tests.
- [x] CLI container images, the local Claude Code image (WS, design 14). Delivered 2026-12-13: `images/cli-claude/`
      (node 24 trixie-slim pinned by digest, Claude Code pinned by `ARG CLAUDE_CODE_VERSION`, git/curl/jq/ripgrep,
      any-uid entrypoint), built by `scripts/build-cli-image.sh claude` as `harness-useful-cli-claude:<version>`.
      With it, docker jobs work against a real docker daemon: the repository's git folder is mounted at its own path
      read-only with `objects/`, `refs/`, `logs/` and the job's `worktrees/<name>/` writable (`commondir`, `gitdir`,
      `config.worktree` read-only), so agents commit but cannot plant config the runner's host git runs; the host
      git sets `GIT_COMMON_DIR` and removes a new `config.worktree`; env goes by name (`--env=NAME`, no secrets in
      argv) without the host's PATH/SHELL/TMPDIR/USER/LOGNAME/CLAUDE_CONFIG_DIR; `--init`, `--cap-drop=ALL`,
      `no-new-privileges`; git identity from the repository. A runner relay (`runner::relay`, hyper) gives
      containers `http://harness-kanban-board:<port>/mcp`, POST `/mcp` only, on loopback + `host-gateway` under
      Docker Desktop or on the bridge gateway with a plain engine. Tests: `docker.rs`/`git.rs`/`relay.rs` unit tests
      (marker tests for the commondir and config.worktree escapes), e2e with the fake docker, and the opt-in real
      container test `crates/runner/tests/docker.rs` (`HARNESS_KANBAN_DOCKER_TESTS=1`)
- [x] Several projects, one per ticket, and forge repositories the runner clones (WS, design 10/11). Delivered
      2026-12-13: migration 022 turns the single `project` row into a `projects` table (the old row becomes project
      1, existing tickets move into it) and adds `tickets.project_id`; `/api/projects` CRUD (`project.created/
      updated/deleted` activity), `project` on tickets (REST, MCP `ticket_create`, new MCP `project_list`), a forge
      per project in the daemon (PRs, polling, webhooks by any matching project secret). An API-forge project without
      `repo` is a clone project: `job.start` carries `clone {url, key, base_branch, token, token_user, push}`, the
      runner keeps a bare clone per key under `.repos/`, fetches under a per-key lock, starts from
      `origin/<base_branch>` or the remote's `kanban/<id>` (fast-forwarding its own copy when the remote is ahead),
      and pushes the branch itself without force; the token travels only in the env of its fetch/push. Settings →
      Projects lists and edits projects; the new-ticket form and cards show the project with 2+ projects. Tests:
      `tests/api/projects.rs`, runner `git::clone` tests (offline `file://` remotes behind
      `HARNESS_KANBAN_ALLOW_FILE_REMOTES=1`), migration-22 tests (SQLite; the PostgreSQL dialect checked by hand on
      PostgreSQL 17 with a populated schema), web tests
- [ ] Projects: a clone-project end-to-end test through the daemon (the daemon derives https URLs only, so the e2e
      crate cannot point it at a local remote yet); a runner on protocol 1.0 ignores `clone` and fails the job on the
      empty `repo` — refuse clone jobs to old runners at claim time
- [ ] Projects: `[[projects]]` in the config file (only the default `[project]` is seeded today); plain-forge
      projects still need a checkout on the daemon's machine (merge happens there)
- [ ] CLI images: publish to ghcr, images for the other CLIs, the scheduled CLI-bump workflow, a CI job that builds
      the image and runs the real-container test (design 14)
- [ ] Docker jobs: the agent reaches the board's MCP only by `curl` (the board is named in the prompt, not in
      `--mcp-config`); add the board as an http MCP server of the job (header `Authorization: Bearer
      ${HARNESS_KANBAN_JOB_TOKEN}`) so `task_*` tools work without a Bash allowance
- [ ] Docker jobs: rw `objects/` and `refs/` let a job move any local branch; audit refs before/after the job and
      fail on changes outside `refs/heads/<branch>`
- [ ] Docker jobs: rootless docker (subuid ownership, `DOCKER_HOST` not passed to the docker client) is untested;
      Windows hosts get no git mounts, so container git does not work there
- [ ] Runner: `sweep_worktrees` trusts the agent-writable `.git` file and the `commondir` it names for a leftover
      worktree (process jobs today); record each job's repository in a runner-owned file instead
- [ ] `release.yml`, `.releaserc.json`, `set-version.ts`, install scripts (WS, design 14)
- [x] Settings pages other than Appearance: Squad, MCP servers, Projects, Data (WS, design 11). Delivered
      2026-12-08: the settings area has a nav and five pages — Squad (every role's harness, model, effort, runtime
      and image, seats, required runner labels, timeout and cost budget, secret-reference env entries and the agent
      config; saved with `PUT /api/squad`, re-imported with `POST /api/squad/import`), MCP servers (the per-role
      `mcp_servers` editor, saved through the same `PUT`), Projects (`GET /api/project`, read-only in v0) and Data
      (`GET /api/data`: data dir, database, token file, config file), next to Appearance.
- [x] Drag-and-drop on the board (WS). Delivered 2026-12-09: cards are draggable (`dragDrop.ts` carries the ticket
      id in the dataTransfer); a column accepts the drop — highlighted with the accent border and wash — and moves
      the ticket through the same `POST /api/tickets/<id>/move` as the ticket page's Move control, unchecked on the
      board. Dropping on a card of a multi-station column (Spec, Review) moves to that card's station, dropping on
      the column body to the column's first station; dropping a card where it already sits sends no request. A
      refused move shows the daemon's message above the board. Tests: `web/src/lib/components/Board.test.ts`,
      "drag and drop"
- [x] `[project]` editable at runtime: DB-backed like the squad (WS, design 11). Delivered 2026-12-09: migration
      017 adds the `project` table (one row); `Store::open` seeds it from the config file's `[project]` table while
      the table is empty, and `server::serve` reads it back at start, so the database is the source of truth.
      `PUT /api/project` replaces the project (the flat `[project]` payload, validated by the same
      `ProjectPayload::resolve` the file gets; a 400 changes nothing) and is logged as `project.updated` with the
      changed fields; `POST /api/project/import` re-imports the config file. The daemon keeps the running copy in
      `AppState` behind a lock and swaps it with the forge under `project_lock` in the same call, so new jobs,
      merges, the poller and `/webhooks/<forge>` use the new project without a restart (`job.start` is built at
      claim time, so even a queued job gets the new repo and base ref). On the board Settings → Projects is
      an editable form with Save / Discard and Import from config file. Tests: `tests/api/project.rs`,
      `tests/api/runner.rs` (a PUT changes what a new `job.start` gets), `tests/startup/db.rs` (migration 017).

## Security and transport

- [ ] TLS, then allow non-loopback listen addresses (WS)
- [ ] `Secure` on the session cookie once TLS exists; today acceptable only because the daemon is loopback-only (WS risks)
- [x] MCP over stdio (MCP). Delivered 2026-12-09: a `mcp` command on the binary (`harness-useful-kanban mcp
      [--config …] [--data-dir …]`) opens the same database the daemon uses (seeded from the config file when fresh,
      jobs in flight left alone — the process owns no runner) and serves the board's tools over stdio with master
      scope (`mcp::serve_stdio`, rmcp `transport-io`; no HTTP, so no token/Host/Origin check — the caller spawned the
      process). Test: `tests/startup/binary.rs::the_mcp_command_serves_the_tools_over_stdio` drives the real binary
      over NDJSON — initialize, tools/list, and a `ticket_create` that lands in the shared database. README shows
      the `claude mcp add --transport stdio … -- harness-useful-kanban mcp` form
- [ ] MCP sessions, resumable SSE, server-to-client requests and notifications (MCP)
- [ ] MCP OAuth, resources, prompts (MCP)
- [x] `/.well-known/*` falls through to the board page (200 index.html); some MCP clients start OAuth discovery after
      a 401 and may get confused. Delivered 2026-12-09: the fallback answers a JSON 404 for `/.well-known` and
      `/.well-known/*` (reserved by RFC 8615, never a board route), like unknown `/api` and `/mcp` paths; board routes
      such as `/tickets/.well-known` still load the page. Test: `tests/api/web.rs::well_known_paths_are_a_json_404_not_the_board_page`
      (MCP risks)
- [x] MCP client configs (e.g. `~/.claude.json`) store the bearer token in plain text; look for env-var expansion
      or a token helper (MCP risks). Checked 2026-12-09 against Claude Code 2.1.337 in a live session: `--header`
      values are expanded per call in the `${VAR}` form (a stored `Authorization: Bearer ${KANBAN_TOKEN}` header
      authenticated and `board_list` answered 11 stations) but not in the bare `$VAR` form (401). The README now
      shows the single-quoted `--header 'Authorization: Bearer ${KANBAN_TOKEN}'` form, so the config file holds no
      token; the plain `$(… token)` form is kept as the alternative with the warning it writes the token in plain
      text. No token helper exists in the CLI
- [ ] Prompt injection: ticket text goes back to agents verbatim; handle with the PM and worker tools (MCP risks)

## MCP polish

- [x] `ticket_create` and `ticket_move` carry no `destructiveHint: false`; the MCP default for a non-read-only tool
      is destructive, so clients may ask for confirmation more often than needed (MCP). Delivered 2026-12-09: both
      tools now declare `annotations(destructive_hint = false)` (rmcp `#[tool]` macro), so `tools/list` advertises
      `destructiveHint: false`; the other changing tools keep the default. Test: `tests/api/mcp.rs` tools/list
      assertions
- [ ] Optional tool inputs are advertised as `"type": ["integer", "null"]` (schemars 1.x default); check stricter
      clients (MCP)
- [x] The store-failure path (JSON-RPC `-32603`) has no test; it could not be triggered in tests or the smoke (MCP).
      Delivered 2026-12-09: `tests/api/mcp.rs::a_store_failure_is_a_json_rpc_internal_error` drops the `tickets`
      table through a second connection to the daemon's database file, then calls `ticket_list`: the store's SQL
      error maps to `Failure::Broken` and the reply is a JSON-RPC `-32603` "something went wrong in the daemon"
      (the cause is only logged)
- [x] Run a real Claude Code session against `/mcp` with the README snippet (MCP). Delivered 2026-12-09: daemon on
      127.0.0.1 with a temp data dir, `claude mcp add --transport http harness-kanban http://127.0.0.1:4399/mcp
      --header "Authorization: Bearer <token>"` (the README snippet, project scope in a scratch dir), then a
      headless `claude -p` (Claude Code 2.1.337, haiku, effort low, `--allowedTools mcp__harness-kanban__*`): the
      session called `board_list` (11 stations) and `ticket_create` ("MCP smoke ticket" → id 1); the ticket showed in
      `GET /api/tickets` and the activity row read `ticket.created`, actor `mcp`
- [x] rmcp answers 405/406/413/415 in plain text, not the `ApiError` JSON shape (MCP security review). Delivered
      2026-12-09: `mcp::entry` maps the MCP service's 405/406/413/415 answers to the daemon's JSON error shape
      (`ApiError` gained `MethodNotAllowed` and `NotAcceptable`; the 405 keeps its `Allow: POST` header), and a
      service-level failure is now `ApiError::Internal` instead of a bare 500. Tests: `tests/api/mcp.rs` — 405 with
      `Allow` and JSON body, 406, 413, and a new 415 (a body not declared `application/json`) all assert the
      `{"error", "message"}` shape
- [x] Tests for a chunked body over the limit and for a cookie on `/mcp/` sub-paths; both verified by hand only (MCP
      security review). Delivered 2026-12-09: `tests/api/mcp.rs` gained
      `a_chunked_body_over_the_limit_is_refused_and_a_small_chunked_one_is_answered` (100 KiB in 1 KiB chunks with no
      content-length → 413 `payload_too_large` in the API's JSON shape; a small chunked ping → 200) and
      `a_session_cookie_is_refused_on_mcp_sub_paths_too` (a session cookie on `POST`/`GET /mcp/deeper`, with or without
      the CSRF header → 401 `unauthorized`; the bearer alone on a sub-path → 404 `not_found`, never the board)
- [x] The `/mcp` Origin check accepts any port on localhost; consider requiring the listen port (MCP security
      review). Delivered 2026-12-09: `Auth::mcp_origin_allowed` — a present `Origin` on `/mcp` must name a loopback
      host or the listen address on the port the daemon listens on (an origin without a port counts as the scheme's
      default port, 80/443, so it is refused unless the daemon listens there); no `Origin` at all still passes (a
      command-line client), `Origin: null` and non-http schemes still fail. The webhook endpoint keeps the
      host-only rule — a forge's server sends no `Origin`, and the signature is the credential. Tests:
      `tests/api/mcp.rs` (foreign and wrong-port origins refused, listen-port origins and no origin accepted)
- [ ] README: `$(harness-useful-kanban token)` puts the token in `claude mcp add`'s argv for a moment; suggest
      env-var expansion in headers if Claude Code supports it (MCP security review)

## Data

- [x] Retention (Settings → Data): needs a migration that relaxes the append-only triggers on `activity` (WS risks).
      Delivered 2026-12-09: migration 020 drops the `activity_no_delete` trigger (the update one stays), the setting
      lives in the `preferences` table (`retention_days`, null = keep forever) and is shown and changed on Settings →
      Data (`GET`/`PUT /api/data`, 1..=36500 days or null, a 400 changes nothing); `PUT` prunes at once and the daemon
      prunes at start and hourly (`retention::spawn_pruner`), both logged as `retention.pruned` with the count and
      cutoff when rows went, and the change itself as `retention.updated`. Tests: `tests/startup/db.rs` migration
      twenty, `tests/api/data.rs`, the Data settings tests. Export stays open below.
- [x] Export the activity log (JSON, CSV) from Settings → Data (WS, design 12). Delivered 2026-12-09:
      `GET /api/activity/export?format=json|csv` returns the whole log oldest first as a file download
      (`Content-Disposition: attachment`, `activity-<utc>.json`/`.csv`; unknown format is a 400; token required).
      CSV is RFC 4180 (header row, cells with comma/quote/line break quoted with doubled quotes); JSON is
      `{"items": […]}` like the paged feed. Settings → Data has an Export group with JSON/CSV links. Tests:
      `tests/api/activity.rs` export cases, `csv_cell`/`render_csv` unit tests, the Data settings tests.
- [x] Section-12 fields in activity (who, where, cost, secrets used, links) in `data` or later migrations (WS).
      Delivered 2026-12-09 for cost, the one field that was missing: the runner now sends the run's final `usage`
      (input/output tokens, cost_usd, turns, duration_ms) with the `done` frame (protocol `Usage`, additive — an
      older runner sends none), migration 018 adds a `usage` JSON column to `jobs`, and `job.done`/`job.failed`
      rows carry it inside the embedded job in `data`. Who (seat, harness, model — on the job), where (branch,
      head, PR url in the forge rows), secrets used (the job's `env` references) and links were already in
      `data.job`. Tests: protocol round-trip, `tests/api/runner.rs::the_done_frames_usage_lands_on_the_job_and_in_the_activity_log`,
      `tests/startup/db.rs::migration_eighteen_adds_the_usage_column_to_jobs`.
- [x] Runner identity on jobs and activity (section 12 "where: runner (machine)"). Delivered 2026-12-09: the runner
      takes `--id <name>` (validated like a label) and sends it in the hello (`RunnerHello.id`, additive — an older
      runner sends none and an invalid id is refused at the socket); migration 019 adds a `runner` column to
      `jobs`, set at claim time, so the job row and the `job.started`/`job.done` activity rows' embedded job name
      the machine. Tests: protocol hello round-trip, `tests/api/runner.rs::the_runners_id_is_recorded_on_the_jobs_it_takes`
      and `::a_hello_with_an_invalid_id_is_refused`, `tests/startup/db.rs::migration_nineteen_adds_the_runner_column_to_jobs`
- [x] Screenshots on tickets. Delivered 2026-12-13 (backend): migration 023 adds `attachments` (type, size, bytes; no
      ticket column, so an image can be uploaded before its ticket exists, in both dialects). `POST /api/attachments`
      takes the raw image as the body with its `Content-Type` (png, jpeg, gif or webp; another type is a 415, bytes
      that do not start like the declared type or an empty body a 400, more than 10 MiB a 413 — the route has its own
      body limit, the other routes keep 64 KiB) and answers 201 `{id, url, content_type, size}`; `GET
      /api/attachments/{id}` serves it with `nosniff`, `Content-Disposition: inline` and `Cache-Control: private,
      max-age=31536000, immutable` (cookie sign-in works, as for any GET). The ticket's Markdown links it as
      `![alt](/api/attachments/<id>)`. MCP `ticket_attachment {ticket, attachment}` returns an MCP image content item
      plus a text line, and only when the ticket's description, spec or acceptance criteria contains that link; a job's
      token may read only its own ticket's images. Tests: `tests/api/attachments.rs`, `tests/api/mcp.rs`,
      `tests/startup/db.rs::migration_twenty_three_…`, the team-database round trips (skipped without a server).
      The runner gives a job with a token the board as a real MCP server (HTTP at `<board_url>/mcp`, the token sent as
      `Bearer ${HARNESS_KANBAN_JOB_TOKEN}`, expanded by the CLI from the agent's environment, never on the command
      line) and allows its tools — `claude::add_board` — so an image result reaches the model as an image rather than
      base64 through `curl`; the prompt names `ticket_attachment`. Every CLI adapter must do the same (the Codex
      adapter: an `mcp_servers` HTTP entry with the bearer token taken from that variable).

## Open checks

- [ ] Per-CLI headless checks and smoke tests before each adapter (design 16)
- [x] The `claude mcp add --transport http … --header "Authorization: Bearer <token>"` syntax used in the README:
      confirmed 2026-12-08 against Claude Code 2.1.337 `--help` (the exact `--transport http … --header
      "Authorization: Bearer ..."` example is in it) (MCP)
