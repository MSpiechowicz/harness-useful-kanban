# Plan: v0 local runner and the Claude Code adapter

Status: approved and implemented, 2026-12-07 (the user took every recommended option). Two security review rounds; their fixes are in, a third round was skipped by the user. Remaining items are in [backlog.md](backlog.md). Fourth coding pass of v0
([design.md](design.md) sections 3, 6, 7, 8, 12, 15, 16). Branch: `feat/local-runner`.

## Decisions

| Question | Decision |
|---|---|
| Config split (user requirement) | The runner's config is only the connection (daemon URL, token) and what it offers (`clis`, `runtimes`, slots). **What runs is chosen per role on the board side**: the squad role gets `effort` (optional) and `runtime` (`process` default, or `docker` with `image`). `job.start` carries harness, model, effort and runtime, so the runner holds no per-role knowledge. |
| Effort | `effort` ∈ `low, medium, high, xhigh, max` (Claude Code 2.1.337 `--effort`, confirmed). Copied to the job at dispatch. The Claude adapter passes `--effort`. |
| Runtime | `runtime = "process"` (default) or `"docker"` with a required `image` (validated: non-empty, no whitespace, ≤ 200 chars). Copied to the job at dispatch. **Docker execution is a non-goal here**: the v0 runner offers only `process`, and `claim_next` matches harness **and** runtime, so a docker job stays queued until a runner that offers docker exists. The contract does not change when Docker lands. |
| Refusal | A `start` the runner cannot run (harness or runtime it does not offer) is answered with `error{job_id, "this runner does not offer <x>"}`, so the job fails with a clear message (defence in depth; the daemon should not send it). |
| Transport | WebSocket `GET /runner` on the daemon (axum `ws`), JSON text frames; client `tokio-tungstenite` without TLS. |
| Runner auth | The daemon token as `Authorization: Bearer` on the upgrade. `/runner` gets its own guard branch like `/mcp`: Host check, bearer only (cookie never counts), **any** `Origin` → 403. The runner reads the token from `HARNESS_KANBAN_TOKEN`, else `--token-file`, else the daemon's default token path. |
| Loopback | The runner refuses a `--daemon` URL that is not `http://` on a loopback host (exit 2). |
| Handshake | First frame `hello` (`RunnerHello`, capabilities now include `runtimes`) within 10 s. `negotiate()` → `welcome`, or `refusal` then close; the runner prints it and exits 1 without retry. 401/403 → exit 1. Dropped connection → retry with backoff 1 s → 30 s. |
| Scheduling | One daemon task per runner connection fills free slots with `Store::claim_next(harnesses, runtimes)`: the oldest queued job (FIFO by id) whose harness and runtime the runner offers and whose role has a free seat. Replaces `claim_job(role)`. Wakes on hub `job.*` events and runner frames. |
| Where the job works | Daemon config `[project] repo = "/abs/path"` (must exist) and `base_ref = "HEAD"`, sent in `job.start`. The runner makes a git worktree per job under `--work-dir` (default `<data_local>/harness-useful-runner/work`) on branch `kanban/<ticket>` (created from `base_ref` if missing). No `[project] repo` → the job fails at claim with "set [project] repo in the config". |
| End of job | `head = git rev-parse HEAD` in the worktree, `done{branch, head, summary}`. A clean worktree is removed; a dirty one is kept and the summary says so. The branch is kept. No push. |
| Prompt | Built by the runner adapter, passed on stdin: role line, `#id: title`, job key, branch, role instruction (developer: implement and commit; tester: tests, commit tests; pm, designer, reviewer: read only, no commits, findings in the summary), description verbatim, rules (stay in this directory; commit trailers `Kanban-Ticket: #<id>` and `Kanban-Job: <key>`; never push; end with a short summary). |
| Agent MCP | No servers: `--strict-mcp-config --mcp-config '{"mcpServers":{}}'`, so the user's own MCP servers (possibly the kanban MCP holding the full token) are not loaded. |
| Claude command | `claude -p --output-format stream-json --verbose [--model M] [--effort E] --permission-mode acceptEdits --allowedTools <git allowlist> --strict-mcp-config --mcp-config …` for developer and tester; read-only roles get a non-editing mode (the worker picks it from `claude --help`: `manual` or `--restricted`) and no Bash allowlist. `bypassPermissions` is never a default and is refused unless the runner is started with `--allow-bypass`. Runner flags `--permission-mode`, `--allowed-tool` (repeatable), `--claude <path>`. Flags not shown by `claude --help` (stdin prompt with `-p`, `--verbose` with stream-json, allowlist syntax) are confirmed by the worker before coding. |
| Child env | `env_clear()` plus an allowlist (`PATH HOME USER LOGNAME LANG LC_* TMPDIR SHELL TERM`; Windows also `SYSTEMROOT USERPROFILE APPDATA LOCALAPPDATA PATHEXT COMSPEC TEMP TMP`), plus `ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN`, `CLAUDE_CONFIG_DIR` when set. `HARNESS_KANBAN_TOKEN` never reaches the child (tested). |
| Process | Unix: own process group; cancel/timeout → `killpg(SIGTERM)`, `SIGKILL` after 5 s. Windows: `taskkill /T /F /PID`, plus `kill_on_drop`. |
| Limits | Timeout 1800 s (daemon constant). Stdout lines capped at 1 MiB (longer skipped and counted); text fields 8 KiB, summary 4 KiB; last 8 KiB of stderr kept for errors. |
| Event translation | stream-json → `progress` (init), `message` (assistant text), `tool{name, detail ≤ 512 B}` (tool_use), tool results ignored, `result` → `usage` then `done` or `error`. Unknown types ignored. Exit without `result` → `error` with the stderr tail. `ask` never sent in v0. |
| Event storage | Migration 4: `job_events` table (not activity). ≤ 16 KiB per event, ≤ 5000 per job (then one "log truncated"). Events for a job this connection does not own as running are dropped. |
| Live events | A second broadcast channel; SSE `event: job.event` without an id; lag → `resync`. History via `GET /api/jobs/{id}/events?after=&limit=`. |
| Cancel | Store cancel, then the owning connection task sends `cancel`; the runner kills the tree. Late frames are dropped. |
| Disconnect and restart | Connection lost → the daemon fails that connection's running jobs ("runner disconnected"); the runner kills its children. At `serve` start, `fail_running_jobs("the daemon restarted")`. New `Actor::Daemon`. |
| Subscription rule | Satisfied: the vendor's own `claude` runs on the subscriber's machine for their own board; the daemon never sees the login. |
| Branch, credential | `kanban/<ticket>`; the daemon token is the runner credential (separate runner tokens with remote runners, v2). |

## Acceptance criteria

1. **Migration 4.** `user_version = 4`; a v3 DB migrates. `Job` gains `branch|null`, `head|null`, `effort|null`, `runtime` (`process`/`docker`), `image|null`.
2. **Squad config.** `effort` and `runtime`/`image` are read and validated (unknown effort, `docker` without `image`, `image` with `process` → exit 1 naming the field). `GET /api/squad` and `Job` show them.
3. **Auth.** `GET /runner`: no token → 401; cookie only → 401; any `Origin` → 403; foreign `Host` → 403; bearer → 101.
4. **Handshake.** Protocol 1.x → `welcome`; 2.0 → `refusal` naming both versions, then close; no `hello` within 10 s or another first frame → close.
5. **Claim and start.** A connected runner gets a dispatched `dev` job: `job.started` (`actor: runner`, seat `developer-1`, `branch: kanban/<id>`) and a `start` frame with ticket, role, harness, model, effort, runtime, repo, base_ref, branch, `env_refs: []`, limits. A `codex` job or a `docker` job is not sent to a claude/process-only runner.
6. **Events.** Each `event` frame stores one `job_events` row and reaches SSE as `job.event` (no `id:`). `GET /api/jobs/{id}/events` → `{items, next_after}`, oldest first, limit ≤ 500, default 200; missing job → 404. Caps hold.
7. **Done/failed.** `done` → `done`, `result` = summary, `head` set. `error` → `failed`.
8. **Cancel.** Cancelling a running job sends `cancel`; the runner kills the process group/tree within 6 s; no child left (fake CLI test).
9. **Disconnect/restart.** Closing the runner socket fails its running job ("runner disconnected", `actor: daemon`); reopening the store fails running jobs ("the daemon restarted").
10. **Runner.** `harness-useful-runner run` connects, handshakes, makes the worktree, runs the CLI with the prompt on stdin, translates, sends `done` with `head`, removes a clean worktree. Refusal/401 → exit 1. Non-loopback `--daemon` → exit 2. A `start` with an unoffered harness/runtime → `error`. The child env has no `HARNESS_KANBAN_TOKEN`.
11. **Adapter (unit).** Fixture lines → expected events; over-long line skipped; exit without `result` → error with stderr tail; read-only role gets no Bash allowlist; `--effort` passed when set; `bypassPermissions` without `--allow-bypass` refused.
12. **End to end (CI, no real Claude).** `crates/e2e` runs the daemon in-process, the runner lib in-process with `--claude` = a `fake-claude` bin and a temp git repo: ticket → dev → dispatch → live `job.event` → `done` → a commit with both trailers on `kanban/<id>`. A second run in `sleep` mode is cancelled and the process is gone.
13. **Board.** Each job row in the ticket detail has a log (open while running, `<details>` when finished): history plus live `job.event`s, last 500 lines, text only, `branch`/`head`/`effort`/`runtime` shown.
14. **CI green:** fmt, clippy `-D warnings`, nextest, doc tests, `cargo deny check`, `bun run check`, `bun run test`, `bun run build`.

**Non-goals:** executing Docker jobs, per-job home folders, auto-memory off, per-job tokens, kanban MCP / `task_*` for agents, handoff packet, `ask`, parking/resume, push/forge, session resume, more than one slot or seat, runner labels/`requires`, CLIs other than Claude Code, a built-in runner, remote runners and TLS, secrets/`env_refs`, budgets beyond the timeout, configurable timeout, branch slugs, enforcing read-only roles beyond the CLI mode, requeue on restart, job-event retention, `job_cancel`/`job_list` MCP tools.

## Contract

```sql
-- migration 004_runner.sql
ALTER TABLE jobs ADD COLUMN branch TEXT;
ALTER TABLE jobs ADD COLUMN head TEXT;
ALTER TABLE jobs ADD COLUMN effort TEXT;
ALTER TABLE jobs ADD COLUMN runtime TEXT NOT NULL DEFAULT 'process' CHECK (runtime IN ('process','docker'));
ALTER TABLE jobs ADD COLUMN image TEXT;
CREATE TABLE job_events (
  id INTEGER PRIMARY KEY,
  job_id INTEGER NOT NULL REFERENCES jobs(id),
  at INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('progress','tool','message','usage','ask')),
  data TEXT NOT NULL CHECK (json_valid(data))
);
CREATE INDEX job_events_job ON job_events(job_id, id);
```

- `crates/protocol/src/runner.rs` (`#[serde(tag = "type", rename_all = "snake_case")]`):
  - `RunnerMessage = Hello(RunnerHello) | Event{job_id, event: JobEvent} | Done{job_id, branch, head, summary} | Error{job_id, message}`
  - `DaemonMessage = Welcome(DaemonWelcome) | Refusal(Refusal) | Start(JobStart) | Cancel{job_id}`
  - `JobStart{job_id, key, ticket: TicketBrief{id, title, description}, role, harness, model?, effort?, runtime: Runtime, repo, base_ref, branch, env_refs: Vec<String>, limits: Limits{timeout_secs}}`
  - `Runtime = Process | Docker{image}` (tagged `{"kind": "process"}` / `{"kind": "docker", "image": "…"}`); `Harness` and `Effort` enums move to the protocol crate.
  - `Capabilities` gains `runtimes: Vec<RuntimeKind>` (additive; missing → `[process]`).
  - `JobEvent = Progress{text} | Tool{name, detail} | Message{text} | Usage{input_tokens, output_tokens, cost_usd?, turns?, duration_ms?} | Ask{question}`
  - `PROTOCOL_VERSION` stays 1.0.
- REST: `GET /api/jobs/{id}/events?after=&limit=` → `{items: [{id, job_id, at, kind, data}], next_after}`. SSE `job.event` data = that row + `ticket_id`.
- Store: `claim_next(harnesses, runtimes)`, `finish_job(id, Done{summary, head} | Failed{message})`, `append_job_event`, `job_events`, `fail_running_jobs`, `Actor::Daemon`.
- Config: `[project] repo`, `base_ref`; `[squad.<role>] effort`, `runtime`, `image`.
- Runner CLI: `harness-useful-runner run [--daemon URL] [--token-file P] [--claude P] [--work-dir P] [--permission-mode M] [--allowed-tool T]… [--allow-bypass]`; `HARNESS_KANBAN_URL` default `http://127.0.0.1:4327`.

## Work packages

0. **Protocol first (WP1, step 1).** `crates/protocol/src/runner.rs`, `Harness`/`Effort`/`Runtime` in the protocol crate, `Capabilities.runtimes`, every new workspace dependency for both packages, `Cargo.lock`. WP2 starts when this compiles.
1. **WP1 daemon + board (Sonnet backend).** Owns `crates/protocol/**`, `crates/daemon/**`, `web/**`, `README.md`. Migration 4, squad `effort`/`runtime`, store functions, `[project]`, `/runner` guard and module, SSE `job.event`, events route, `fail_running_jobs`, tests (1–9); web types, `jobEvents`, the job log in `TicketJobs.svelte`, vitest (13).
2. **WP2 runner + adapter (Sonnet backend), after step 0.** Owns `crates/runner/**` and new `crates/e2e/**` (`publish = false`; dev-deps on the daemon and runner libs; `[[bin]] fake-claude`). Pre-coding check against `claude --help`; lib + bin split; connection/backoff; worktree; Claude adapter (command, env, prompt, parser); process control; timeout; caps; tests (10–12).
3. **Integration and one combined correctness + security review** (parent).

## Verification

The commands of criterion 14. A smoke with the real `claude` uses the user's login and quota, so it runs only with the user's OK.

## Risks

- stream-json shapes can change quietly; unknown types are ignored and a real-transcript fixture should be added after the first real run.
- `acceptEdits` plus a git-only allowlist may be too narrow for useful dev work (no test runs).
- No isolation in v0: the agent runs as the user with the user's home and `CLAUDE.md`; ticket text goes in verbatim.
- The daemon token is the runner credential.
- Windows: `.cmd` shims unsupported; CI is the only Windows check.
- A kept dirty worktree fills the disk over time; `git worktree add` fails if `kanban/<id>` is checked out elsewhere.
- Job events go through the single SQLite mutex (fine without partial messages).
