# Plan: v0 squad, seats and jobs

Status: approved and implemented, 2026-12-07. Third coding pass of v0 ([design.md](design.md) sections 4, 5, 6, 8, 12, 13, 15).
Branch: `feat/squad-jobs`.

## Decisions

Defaults picked without asking are marked (default).

| Question | Decision |
|---|---|
| Where the squad lives | (default) The config TOML, `[squad.<role>]` tables read at start. A missing role gets `seats = 1, harness = "claude"`, no model. Settings → Squad (DB-backed) is v1. Changes need a restart. |
| Roles | `pm`, `designer`, `developer`, `tester`, `reviewer`. `Role` lives in `crates/protocol` next to `Station` (`job.start` names it). |
| Seats | (default) `seats` must be 1 in v0; other values are a config error naming v0. Seat ids `<role>-1`. |
| Harness and model | `harness` ∈ `claude, codex, gemini, vibe, opencode`; `model` optional, 1–100 chars; `deny_unknown_fields`. A job copies its role's harness and model at dispatch. |
| Station → role | `spec→pm`, `design→designer`, `dev→developer`, `test→tester`, `review→reviewer` (`Role::for_station`). Dispatch at `backlog`, `awaiting_approval`, `merge`, `done` → 409. |
| Job states | `queued → running → done \| failed`; `queued \| running → cancelled`. `parked` is in the CHECK but unused. |
| Job key | **User decision:** 1-based rounds. `key` = `#<ticket>/<station>/r<ticket.round + 1>`, e.g. `#12/dev/r1`. A re-dispatch at the same ticket, station and round after `failed`/`cancelled` gets `attempt` 2, 3, … and the key `#12/dev/r1.2`. `JobKey` (Display/FromStr) lives in `crates/protocol`. The integer `id` is used in API paths. |
| One open job per ticket | Partial unique index on `jobs(ticket_id) WHERE state IN ('queued','running','parked')`. A second dispatch → 409. |
| Move with an open job | **User decision:** the move cancels the job in the same transaction (`job.cancelled`, then `ticket.moved`). A move to the current station changes nothing. |
| Events | Activity is reused for lifecycle transitions: `job.queued`, `job.started`, `job.done`, `job.failed`, `job.cancelled`; `data` is `{"job": Job}`; station and round are the job's. Runner stream events are not in activity (runner pass). |
| Card state | `TicketSummary` gains `job: JobBadge \| null`: the newest job at the ticket's current station, any state. A job transition bumps `tickets.updated_at`. |
| Scheduling without a runner | Dispatch only queues. `Store::claim_job(role)` takes the oldest queued job of that role when the seat is free and marks it running; `Store::finish_job(id, Done{summary} \| Failed{message})` ends a running job. Library-only (no HTTP route), covered by tests. FIFO by id. |
| Actor | `Actor::Runner` (`"runner"`) for claim and finish. Dispatch and cancel use `User` or `Mcp`; cancel-on-move uses the mover's actor. |
| Conflicts | `StoreError::Conflict(String)` → REST 409 `conflict`, MCP `isError`. |
| MCP | Add `job_dispatch` only. `board_list` shows each ticket's `job`. |
| UI | Card: state dot and role. Ticket detail: Jobs list, Dispatch (station has a role, no open job), Cancel. |

## Acceptance criteria

1. **Config.** `[squad.developer] seats = 1, harness = "codex", model = "gpt-5"` is read; missing roles get defaults. `seats = 2`, an unknown harness, role or key → `serve` exits 1 naming the field.
2. **Migration 3.** `user_version = 3`; a v2 database migrates. Two open jobs on one ticket are rejected by the database.
3. **Squad.** `GET /api/squad` lists the 5 roles in flow order with stations, harness, model, seats (`{id, job: Job|null}`, the running job) and `queued` count.
4. **Dispatch.** `POST /api/jobs {"ticket": 12}` on a ticket at `dev` → 201 `Job` (`queued`, `role: developer`, `seat: null`, `key: "#12/dev/r1"`, harness/model from config), `Location: /api/jobs/{id}`, one `job.queued` row (`actor: user`) on the hub. Missing ticket → 404. Station without a role → 409. Open job → 409.
5. **Read.** `GET /api/jobs/{id}` → `Job` or 404. `GET /api/jobs?ticket=&state=&before=&limit=` pages newest first, `{items, next_before}`, limit ≤ 200, default 50. Bad `state` → 400.
6. **Cancel.** `POST /api/jobs/{id}/cancel` on queued/running → 200 `cancelled`, one `job.cancelled` row, seat freed. Already cancelled → 200, no row. `done`/`failed` → 409.
7. **Move.** Moving a ticket with an open job cancels the job, then moves: two rows in that order.
8. **Seats (store tests).** `claim_job` → running on `developer-1`, `started_at` set, `job.started` with `actor: runner`. A second queued job is not claimed while the seat is busy. `finish_job(Done)` → `done`, seat free, next claim takes the second job. `finish_job` on a non-running job → Conflict. No queued job → `None`.
9. **Card data.** `GET /api/board`, `GET /api/tickets` and SSE carry `ticket.job` (`{id, key, role, seat, state}` or null). After a move the badge is null.
10. **MCP.** `tools/list` names exactly 6 tools. `job_dispatch {"ticket": n}` returns the `Job` with `actor: mcp`. Missing ticket, station without a role, open job → `isError`.
11. **Board.** Job events reach the board live; the card shows the dot and role; the detail lists jobs; Dispatch and Cancel work across two windows without refresh.
12. **CI green:** fmt, clippy `-D warnings`, nextest, doc tests, `cargo deny check`, `bun run check`, `bun run test`, `bun run build`.

**Non-goals:** running anything, runner connection, harness adapters, `job.start`, runner event stream / `job_events`, handoff packet content, `task_*`, `ticket_spec`/`ticket_route`, rework-loop automation and round caps, queue priority, parking/resume, PM automation, budgets, runner labels/`requires`, more than one seat per role, Settings → Squad, secrets, containers, per-job tokens, reconciling running jobs at daemon start.

## Contract

```sql
-- migration 003_jobs.sql
CREATE TABLE jobs (
  id INTEGER PRIMARY KEY,
  ticket_id INTEGER NOT NULL REFERENCES tickets(id),
  station TEXT NOT NULL CHECK (station IN ('spec','design','dev','test','review')),
  role TEXT NOT NULL CHECK (role IN ('pm','designer','developer','tester','reviewer')),
  round INTEGER NOT NULL, attempt INTEGER NOT NULL DEFAULT 1,
  seat TEXT, harness TEXT NOT NULL, model TEXT,
  state TEXT NOT NULL CHECK (state IN ('queued','running','parked','done','failed','cancelled')),
  result TEXT,
  created_at INTEGER NOT NULL, started_at INTEGER, finished_at INTEGER, updated_at INTEGER NOT NULL,
  UNIQUE (ticket_id, station, round, attempt)
);
CREATE UNIQUE INDEX jobs_one_open ON jobs(ticket_id) WHERE state IN ('queued','running','parked');
CREATE INDEX jobs_queue ON jobs(role, state, id);
CREATE INDEX jobs_ticket ON jobs(ticket_id, station, id);
```

- `Job` = `{id, key, ticket_id, station, role, round, attempt, seat|null, harness, model|null, state, result|null, created_at, started_at|null, finished_at|null, updated_at}` (`round` is the stored ticket round; the key shows it 1-based)
- `JobBadge` = `{id, key, role, seat, state}`
- Store: `dispatch_job(actor, ticket)`, `cancel_job(actor, id)`, `job(id)`, `jobs(JobQuery)`, `squad()`, `claim_job(role)`, `finish_job(id, JobOutcome)`
- `Store::open(path, hub, squad)`, `Store::new(conn, hub, squad)`

## Work packages

1. **WP1 backend (Sonnet).** Owns `crates/protocol/src/**`, `crates/daemon/**`, `README.md`. Protocol `Role` + `JobKey`; config `squad.rs`; migration 3; `store/jobs.rs`, Conflict, `Actor::Runner`, cancel-on-move, badge join (incl. `replay`), `updated_at` bump; REST `api/jobs.rs`, `api/squad.rs`; MCP `job_dispatch`; tests.
2. **WP2 board (Sonnet), in parallel.** Owns `web/**`. Types (`Job`, `JobBadge`, `Role`, `TicketSummary.job`, the 5 `job.*` kinds in `ACTIVITY_KINDS`), client calls, card badge, detail Jobs section with Dispatch/Cancel, fixtures, vitest.
3. **Integration and one combined correctness + security review.**

## Verification

The commands of criterion 12, then a curl smoke: create, move to `dev`, dispatch (201, SSE `job.queued`), dispatch again (409), backlog ticket (409), `GET /api/squad`, cancel, dispatch and move to `test` (`job.cancelled` then `ticket.moved`), MCP `job_dispatch` (`actor: mcp`), `serve` with `seats = 2` exits 1. Browser: badge and detail across two windows.

## Risks

- The badge join changes `TicketSummary` everywhere (REST, `board_list`, SSE); `replay` column offsets are easy to break (criterion 9).
- `tickets.updated_at` now means "anything on the card changed".
- Nothing reconciles `running` jobs after a restart (backlog).
- Config-only squad needs a restart; queued jobs keep their snapshot.
- Key format is frozen once runners and commit trailers use it.
- `claim_job`/`finish_job` have no daemon caller until the runner pass.
- Missing `job.*` in `ACTIVITY_KINDS` would drop live updates silently (WP2 test).
