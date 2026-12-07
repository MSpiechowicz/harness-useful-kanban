# Plan: v0 walking skeleton

Status: approved and implemented (uncommitted), 2026-12-07. First coding pass of v0 from [design.md](design.md) section 15.
Branch: `feat/walking-skeleton`.

## Decisions

| Question | Decision |
|---|---|
| Scope of the first pass | Walking skeleton: workspace, daemon with SQLite + REST + SSE + auth, embedded board, CI. No agent execution. |
| First real CLI adapter (later pass) | Claude Code |
| MCP transport (later pass) | Streamable HTTP served by the daemon |
| Non-loopback listen address | Refused until TLS lands |
| Theme storage | Server (`/api/preferences`) plus a localStorage cache for the first paint |
| Manual ticket moves | To any station, every move logged |
| Board sign-in | Paste the token (`harness-useful-kanban token` prints it), then an HttpOnly cookie. No `?k=` link. |
| Defaults picked without asking | Port `4327`, protocol version `1.0`, crate version `0.0.0`, hash routing, hand-written TS types, cards oldest first, no unauthenticated health endpoint, `.releaserc.json` and `set-version.ts` wait for `release.yml` |

## Acceptance criteria

1. **Build and version.** `cargo build --release --locked` produces `harness-useful-kanban` and `harness-useful-runner`.
   `--version` prints `<name> 0.0.0-dev`. With `HARNESS_KANBAN_RELEASE=1` it prints the plain version, and that build
   fails if `web/dist` is missing.
2. **Runner stays separate.** The daemon and the runner never depend on each other. They share only `crates/protocol`:
   `ProtocolVersion`, handshake `RunnerHello` / `DaemonWelcome` / `Refusal`, and `Station`. `negotiate()` accepts the
   same major version and refuses another one with a message naming both versions and what to update.
3. **Daemon start.** `harness-useful-kanban serve` reads a TOML config, then env, then flags. It listens on
   `127.0.0.1:4327` by default, creates the SQLite DB and a 64-hex token file (0600 on unix) in the data dir, and exits
   1 with a message naming TLS when given a non-loopback address. `harness-useful-kanban token` prints the token.
4. **Auth on every `/api` route, also on localhost**, except `POST /api/session`. No or wrong token → 401. Bearer
   header or session cookie (HttpOnly, SameSite=Strict) → OK. Cookie-authenticated state change without
   `X-Harness-Kanban: 1` → 403.
5. **Tickets.** Create, get, list, board grouped by the 9 stations in train order, move to any station. Moving to the
   current station is a no-op. Each create and move writes one activity row in the same transaction.
6. **Append-only activity log.** The DB rejects UPDATE and DELETE on `activity`. `GET /api/activity` pages newest
   first, `limit` ≤ 200, with a `next_before` cursor.
7. **SSE.** `GET /api/events` streams each new activity row with the updated ticket summary. `Last-Event-ID` (or
   `?after=`) replays missed rows; a lagging client gets `resync`; keep-alive every 15 s.
8. **Embedded board.**
   - token sign-in
   - station columns with cards: `#id`, title, round only when > 0
   - new-ticket form
   - ticket detail with activity timeline and a "Move to" control
   - live updates across two windows with no refresh
   - Settings → Appearance: light, dark, system (default), surviving a reload and a daemon restart
   - keyboard: arrows between cards and columns, Enter opens, Esc closes, `n` new ticket
   - Desktop-style design tokens
9. **CI green:**
   - Rust on ubuntu, macOS and Windows: fmt, clippy `-D warnings`, nextest, doc tests, release build, `--version`
     check of both binaries; the board is built first
   - web: frozen install, svelte-check, vitest, build
   - `cargo deny`
   - `actionlint`

**Non-goals:** agent execution, runner connection, MCP, forges, squad, seats, jobs, secrets, TLS, team databases,
container images, `release.yml`, install scripts, drag-and-drop, and every settings page except Appearance.

## Stack and conventions

Copied from the sibling Harness repos unless marked new:

- **Rust:** toolchain `1.98.0` (clippy, rustfmt, minimal profile), edition 2024, `rust-version = "1.98"`,
  `max_width = 120`, GPL-3.0-or-later, `publish = false`.
- **Workspace:** the Desktop app's layout. `resolver = "3"`, `[workspace.package]`, `[workspace.dependencies]`, and
  lints `unsafe_code = "forbid"`, clippy `all = { level = "warn", priority = -1 }`. Release profile `opt-level = 3`,
  `strip = true`.
- **Crates:**

  | Crate | Package | Binary |
  |---|---|---|
  | `crates/protocol` | `harness_useful_kanban_protocol` | none |
  | `crates/daemon` | `harness_useful_kanban` | `harness-useful-kanban` |
  | `crates/runner` | `harness_useful_runner` | `harness-useful-runner` |

- **Version:** a `build.rs` per binary crate, copied from harness-useful-memory. It reads `HARNESS_KANBAN_RELEASE` and
  emits `HARNESS_KANBAN_VERSION`.
- **Command line:** argv parsed by hand, as in memory's `src/cli.rs`. Daemon: `serve` (the default)
  `[--config PATH] [--listen ADDR] [--data-dir DIR]`, `token`, `--version`, `--help`. Usage error exits 2, failure
  exits 1.
- **Storage:**
  - rusqlite (bundled), WAL, `foreign_keys=ON`, `synchronous=NORMAL`, busy timeout 5 s
  - migrations tracked by `PRAGMA user_version`; a database newer than the binary is refused
  - one `Arc<Mutex<Connection>>` used through `spawn_blocking`
  - times stored as unix ms, returned as RFC 3339 UTC strings
- **New for this repo:**
  - tokio and axum, with SSE through `tokio::sync::broadcast`
  - `include_dir` for `web/dist`, with rust-embed as the fallback
  - the daemon's `build.rs` writes a placeholder page when the board is not built
  - every crate version is confirmed on Context7 and crates.io before use
- **Config:**
  - one TOML file with `deny_unknown_fields`
  - precedence: flags > env > file > defaults
  - env: `HARNESS_KANBAN_CONFIG`, `HARNESS_KANBAN_LISTEN`, `HARNESS_KANBAN_DATA_DIR`, `HARNESS_KANBAN_TOKEN`
  - the default data dir is the platform data dir; the default config is `<data_dir>/config.toml`, and a missing file
    is fine
- **Auth:**
  - the token is 32 random bytes as hex, compared in constant time
  - the Host header must be loopback or the configured host
  - headers: `nosniff`, `Referrer-Policy: no-referrer`, `COOP: same-origin`, CSP
    `default-src 'self'; frame-ancestors 'none'`
  - request body limit 64 KiB
- **Web:**
  - one root `package.json`
  - Svelte ^5.57.3, Vite ^8.3.5, Tailwind 4 (CSS-first, `@theme inline`), TypeScript ^6.0.3, svelte-check, vitest
    with happy-dom, @lucide/svelte; no ESLint
  - tokens: a trimmed copy of the Desktop app's `tokens.css` (dark default, light under `:root[data-theme="light"]`,
    the store always writes the resolved theme)
  - hash routing
  - board files: `/assets/*` gets `immutable`, everything else `no-cache`; any other unknown GET returns `index.html`

## API contract

All routes are under `/api`, JSON, snake_case. Times are RFC 3339 UTC strings.

**Errors:** `{"error": "<code>", "message": "<human>"}`.

| Status | Code | When |
|---|---|---|
| 400 | `invalid_request` | bad JSON, unknown station, validation |
| 401 | `unauthorized` | missing or wrong token (sent with `WWW-Authenticate: Bearer`) |
| 403 | `forbidden` | cookie auth without the CSRF header, bad Host |
| 404 | `not_found` | |
| 413 | `payload_too_large` | |
| 415 | `unsupported_media_type` | a JSON body not sent as `application/json` (forces a CORS preflight on cross-site posts) |
| 500 | `internal` | |

**Types:**

- `TicketSummary` = `{id, title, station, round, updated_at}`
- `Ticket` = `TicketSummary` + `{description, created_at}`
- `Activity` = `{id, at, ticket_id|null, kind, actor, station|null, round|null, summary, data}`
- `kind`: `ticket.created` (`data` is `{}`), `ticket.moved` (`data` is `{"from": "backlog", "to": "dev"}`)
- `actor` is `"user"` for now
- station ids: `backlog, spec, design, dev, test, review, awaiting_approval, merge, done`

**Routes:**

| Method and path | Auth | Request | Response |
|---|---|---|---|
| `POST /session` | none | `{"token"}` | 204 + `Set-Cookie`, or 401 |
| `DELETE /session` | yes | | 204, clears the cookie |
| `GET /version` | yes | | `{"name", "version", "protocol": {"major", "minor"}}` |
| `GET /board` | yes | | `{"stations": [{"id", "label", "tickets": [TicketSummary]}] × 9, "cursor"}`; `cursor` is the max activity id, 0 when empty |
| `GET /tickets?station=` | yes | | `{"items": [TicketSummary]}` |
| `POST /tickets` | yes | `{"title": 1–200 chars trimmed, "description"?: ≤ 20000 chars}` | 201 `Ticket` + `Location`; starts in `backlog`, round 0 |
| `GET /tickets/{id}` | yes | | `Ticket`, or 404 |
| `POST /tickets/{id}/move` | yes | `{"station"}` | 200 `Ticket` |
| `GET /activity?before=&limit=&ticket=` | yes | | `{"items": [Activity], "next_before": int\|null}` |
| `GET /tickets/{id}/activity?before=&limit=` | yes | | the same shape |
| `GET /preferences` | yes | | `{"theme": "system"\|"light"\|"dark"}` |
| `PUT /preferences` | yes | the same body | 200, the same body |

**`GET /events`** (auth required) returns `text/event-stream`. The resume point is `Last-Event-ID` or `?after=`. The
server subscribes to the hub, then replays DB rows with `id > after` (more than 500 gives `resync`), then streams live
events, dropping ids already replayed.

```
id: 341
event: ticket.moved
data: {"activity": {…}, "ticket": {…}}
```

`event: resync` has `data: {}` and no id; the board then reloads `/board`. A `: keep-alive` comment is sent every 15 s.

**Board files:** `/`, `/index.html` and `/assets/*` need no token.

## Schema (migration 1, `user_version = 1`)

```sql
CREATE TABLE tickets (
  id          INTEGER PRIMARY KEY,
  title       TEXT    NOT NULL,
  description TEXT    NOT NULL DEFAULT '',
  station     TEXT    NOT NULL CHECK (station IN ('backlog','spec','design','dev','test','review','awaiting_approval','merge','done')),
  round       INTEGER NOT NULL DEFAULT 0,
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL
);
CREATE INDEX tickets_station ON tickets(station, id);

CREATE TABLE activity (
  id        INTEGER PRIMARY KEY AUTOINCREMENT,  -- never reused: the SSE cursor
  at        INTEGER NOT NULL,
  ticket_id INTEGER REFERENCES tickets(id),
  kind      TEXT    NOT NULL,
  actor     TEXT    NOT NULL,
  station   TEXT,
  round     INTEGER,
  summary   TEXT    NOT NULL,
  data      TEXT    NOT NULL DEFAULT '{}' CHECK (json_valid(data))
);
CREATE INDEX activity_ticket ON activity(ticket_id, id);
CREATE TRIGGER activity_no_update BEFORE UPDATE ON activity BEGIN SELECT RAISE(ABORT, 'activity log is append-only'); END;
CREATE TRIGGER activity_no_delete BEFORE DELETE ON activity BEGIN SELECT RAISE(ABORT, 'activity log is append-only'); END;

CREATE TABLE preferences (key TEXT PRIMARY KEY, value TEXT NOT NULL);
```

The section-12 fields (who, where, cost, secrets used, links) go in `data` or in later migrations.

Migration 2 (added after the security review) holds browser sessions. The cookie carries a random session id, never
the token, and only its SHA-256 hash is stored:

```sql
CREATE TABLE sessions (id_hash TEXT PRIMARY KEY, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);
CREATE INDEX sessions_expires ON sessions(expires_at);
```

## Work packages

Order: WP1 → (WP2 ∥ WP3) → WP4 → reviews.

1. **WP1 Scaffolding (general-purpose).**
   - root `Cargo.toml` with every daemon dependency
   - `rust-toolchain.toml`, `rustfmt.toml`, `deny.toml`, `.gitignore`
   - `crates/protocol` with tests
   - `crates/runner` stub
   - `crates/daemon` `build.rs` and a `main.rs` that only prints its version
   - `package.json` and `bun.lock`
   - minimal `web/` (`index.html`, `vite.config.ts` with a dev proxy to `127.0.0.1:4327`, `tsconfig.json`,
     `vitest.config.ts`, `src/main.ts`, `src/App.svelte`, `src/app.css`)
   - `.github/workflows/ci.yml` and the README
2. **WP2 Daemon (backend).** Owns `crates/daemon/src/**` and `crates/daemon/tests/**`.
   - Modules: `cli`, `config`, `auth`, `db` (open, migrations), `store`, `events` (`EventHub`), `api/*`, `web`,
     graceful shutdown.
   - Integration tests:
     - the 401/403 matrix and cookie attributes
     - create, get and move; validation and 404
     - append-only triggers
     - pagination (120 rows → 50/50/20)
     - SSE: live event, replay, resync
     - config precedence and refusing a non-loopback address
     - migrations: run twice safely; a newer DB is refused
     - token mode and reuse
     - cache headers on board files
3. **WP3 Board (frontend).** Owns `web/**`.
   - API client and SSE wrapper
   - stores: board (`applyEvent`), theme, preferences, session
   - design tokens
   - components: AppShell, TopBar, SignIn, Board, StationColumn, TicketCard, NewTicketForm, TicketDetail,
     ActivityTimeline, MoveControl, Appearance
   - vitest:
     - resolveTheme
     - applyEvent: duplicate and out-of-order events
     - 401 handling
     - 9 columns
     - empty title rejected
     - theme switch
     - keyboard focus
4. **WP4 Integration.** Full CI-equivalent run, manual smoke, README pass.
5. **Reviews.** Fresh correctness review; security review of auth, cookie, CSRF, Host check and board file path
   handling; release assessment.

## Verification

- **Commands:** `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`,
  `cargo nextest run --locked`, `cargo test --doc --locked`, `cargo build --release --locked`, `bun run check`,
  `bun run test`, `bun run build`, `cargo deny check`.
- **Release check:** `HARNESS_KANBAN_RELEASE=1 cargo build --release` prints the plain version, and fails when
  `web/dist` is removed.
- **Manual smoke:**

  ```sh
  D=$(mktemp -d); export HARNESS_KANBAN_DATA_DIR=$D
  target/release/harness-useful-kanban serve &
  T=$(target/release/harness-useful-kanban token)
  curl -i http://127.0.0.1:4327/api/board                                   # 401
  curl -i -H "Authorization: Bearer nope" http://127.0.0.1:4327/api/board   # 401
  curl -s -H "Authorization: Bearer $T" http://127.0.0.1:4327/api/board     # 9 stations, cursor 0
  curl -N -H "Authorization: Bearer $T" http://127.0.0.1:4327/api/events &  # live stream
  curl -s -H "Authorization: Bearer $T" -H 'Content-Type: application/json' \
    -d '{"title":"Login form"}' http://127.0.0.1:4327/api/tickets           # 201, stream shows ticket.created
  curl -s -H "Authorization: Bearer $T" -H 'Content-Type: application/json' \
    -d '{"station":"dev"}' http://127.0.0.1:4327/api/tickets/1/move         # stream shows ticket.moved
  target/release/harness-useful-kanban serve --listen 0.0.0.0:4328          # exits 1, names TLS
  ```

- **Browser:**
  - sign in by pasting the token
  - live updates across two windows
  - theme survives a reload and a daemon restart
  - keyboard-only pass
  - layout at 1280 px and 2560 px wide

## Risks

- axum and include_dir APIs may have changed. Check them before coding; rust-embed is the fallback.
- Open SSE connections can hold up shutdown. A shutdown `watch` channel ends them.
- The CSP may need `style-src 'unsafe-inline'` for Svelte or Tailwind output. Check in the browser.
- The raw token sits in the cookie without `Secure`. Acceptable only while the daemon is loopback-only.
- Retention (Settings → Data) will need a migration that relaxes the append-only triggers.
- The `deny.toml` licence list grows with the HTTP stack; each entry gets a comment naming its crate.
- `Station` in the protocol crate couples the board model to the runner protocol. It is needed for job ids
  (`#12/dev/r2`); say so in a doc comment.
- Manual moves bypass the section-5 flow. PM-driven moves will need validation later.
- The token file mode 0600 is unix only; Windows relies on the per-user profile folder's ACL.
