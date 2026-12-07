# Plan: v0 MCP server in the daemon

Status: approved and implemented, 2026-12-07. Second coding pass of v0 ([design.md](design.md) sections 13 and 15).
Branch: `feat/mcp-server`.

## Decisions

Defaults picked without asking are marked (default).

| Question | Decision |
|---|---|
| Transport | MCP Streamable HTTP served by the daemon, **stateless** (no `Mcp-Session-Id`), JSON responses only (no SSE stream). `GET`/`DELETE /mcp` → 405. |
| Implementation | (default) **`rmcp`** (official SDK), with a hand-rolled JSON-RPC handler as the fallback. The SDK handles protocol version negotiation, notifications (202), the `MCP-Protocol-Version` header and later spec changes, and builds input schemas from types. `default-features = false` and only the server, macros and streamable-HTTP-server features. If stateless JSON mode, the licences or the MSRV fail the pre-coding check, stop and report; the contract below stays the same. |
| Path and auth | (default) `/mcp`, outside `/api`. **Bearer token only**: a session cookie is refused with 401 (MCP clients are not browsers). The Host check stays. |
| Origin | (default) `/mcp` refuses with 403 any `Origin` that is present but whose host is not loopback or the listen host (`Origin: null` included). A missing `Origin` (CLI clients) is fine. |
| Shared validation | (default) A new `crates/daemon/src/validate.rs` owns `MAX_TITLE_CHARS`, `MAX_DESCRIPTION_CHARS`, `ticket_title` (trimmed) and `ticket_description`. REST keeps its messages; MCP maps them to `isError`. |
| Activity actor | (default) A new `Actor` enum (`User` → `"user"`, `Mcp` → `"mcp"`) threaded through the store, replacing `const ACTOR`. Activity kinds and `data` shapes do not change, so the board's SSE updates work as they are. |
| Tool errors | (default) Bad input and a missing ticket → `CallToolResult` with `isError: true` and a one-line message. A store failure → JSON-RPC `-32603`, the cause only logged. Unknown tool, malformed JSON, schema-invalid arguments → whatever rmcp sends; the tests pin the observed form. |
| Tool output | (default) One text content block holding the same JSON the REST route returns. Annotations: `readOnlyHint` on reads, `idempotentHint` on `ticket_move`. |
| Client setup | A README section "Connect an MCP client" with a Claude Code example (syntax to be confirmed). |

## Acceptance criteria

1. **Route.** `POST /mcp` speaks MCP Streamable HTTP, stateless, answering in JSON. `GET` and `DELETE /mcp` → 405, never the board's index.html. `serverInfo.name` is `harness-useful-kanban`, its version `VERSION`.
2. **Auth.** No `Authorization` → 401 with `WWW-Authenticate: Bearer`. Wrong bearer → 401. A valid session cookie alone (with or without `X-Harness-Kanban: 1`) → 401. Foreign `Host` → 403. Valid bearer with a foreign `Origin` → 403. `/api` behaves exactly as before.
3. **Handshake.** `initialize` returns a supported `protocolVersion`, the `tools` capability and `serverInfo`. `notifications/initialized` → 202. `ping` works.
4. **Tools.** `tools/list` names exactly `board_list`, `ticket_get`, `ticket_create`, `ticket_move`, `activity_list`, each with an object `inputSchema`.
5. **Tool calls.** Each tool has a happy path; `ticket_get`/`ticket_move`/`activity_list` with a missing id → `isError`. `ticket_create` with an empty title, a 201-character title or a 20001-character description → `isError` with the REST messages. `ticket_move` to an unknown station → an error. Moving to the current station → the ticket, no activity row.
6. **Live board.** A ticket created or moved over MCP writes one activity row with `actor: "mcp"` and the existing kind, visible on `GET /api/activity` and on the hub. REST changes still log `actor: "user"`.
7. **Body limit.** A body over 64 KiB to `/mcp` → 413 (`DefaultBodyLimit` only covers extractors, so the nested service needs its own limit).
8. **CI green:** fmt, clippy `-D warnings`, nextest, doc tests, `cargo deny check`. Every new licence in `deny.toml` gets a comment naming its crate.

**Non-goals:** `ticket_spec`, `ticket_route`, `job_dispatch`, `task_*`, `secret_*`; per-job tokens; MCP sessions, resumable SSE, server-to-client messages; OAuth, resources, prompts; web changes; stdio transport.

## Tool contract

| Tool | Input | Result (text JSON) |
|---|---|---|
| `board_list` | `{}` | `Board`, as `GET /api/board` |
| `ticket_get` | `{"id": integer}` | `Ticket` |
| `ticket_create` | `{"title": string, "description"?: string}` | `Ticket` (backlog, round 0) |
| `ticket_move` | `{"id": integer, "station": one of the 9 station ids}` | `Ticket` |
| `activity_list` | `{"ticket"?: integer, "before"?: integer, "limit"?: 1–200, default 50}` | `ActivityPage` |

`activity_list` with a `ticket` that does not exist is an `isError`, like `GET /api/tickets/{id}/activity`; the
filtered `GET /api/activity?ticket=` answers an empty page instead.

## Work packages

1. **WP1 MCP server (backend).** Owns `crates/daemon/**`, root `Cargo.toml`, `Cargo.lock`, `deny.toml`, `README.md`.
   1. Pre-coding check: rmcp features, stateless + JSON config, axum mounting, GET/`Accept` behaviour, any own Host/Origin check, `cargo deny check`. Stop and report on failure.
   2. Refactor with no behaviour change: `validate.rs` and `Actor`.
   3. Auth changes and the `/mcp` route with the body limit.
   4. The tools.
   5. Tests (`crates/daemon/tests/api/mcp.rs`) and the README section.
2. **Reviews** in parallel: correctness, and security (`/mcp` auth, Origin/Host, body limit, error text).

## Verification

`cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo nextest run --locked`,
`cargo test --doc --locked`, `cargo deny check`, plus a curl smoke of `initialize`, `tools/list`, `ticket_create`,
401 without a token and 405 on GET.

## Risks

- rmcp API drift; the hand-rolled fallback is about 300 lines.
- New transitive crates may add licences or duplicate versions.
- Mounting rmcp without the body limit (criterion 7 catches it).
- Clients may try OAuth discovery after a 401; `/.well-known/` falls through to the board page today. Fixing it is a scope change.
- The client config stores the bearer token in plain text; the README says so.
- One token gives MCP callers full board rights; per-job tokens come later.
