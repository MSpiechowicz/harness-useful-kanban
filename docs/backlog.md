# Backlog: deferred work

Everything a coding pass left out of its scope, so the next pass does not lose it. Each item names the plan that
deferred it. Remove an item when a pass delivers it; add new ones at the end of each pass.

Plans: [v0 walking skeleton](plan-v0-walking-skeleton.md) (WS), [v0 MCP server](plan-v0-mcp-server.md) (MCP),
[v0 squad, seats and jobs](plan-v0-squad-jobs.md) (JOBS).
Milestones follow [design.md](design.md) section 15.

## v0 (still open)

- [ ] Local process runner and the first CLI adapter: Claude Code, `claude -p … --output-format stream-json` (WS, design 8)
- [ ] Runner connection to the daemon with the protocol handshake (WS)
- [ ] Plain-git forge: approve on the board, the daemon merges and pushes (WS, design 10)
- [ ] MCP tools for the PM: `ticket_spec`, `ticket_route`, `task_answer` (MCP, design 13)
- [ ] MCP tools for workers: `task_get`, `task_update`, `task_done`, `task_ask` (MCP, design 13)
- [ ] MCP tools for secrets: `secret_list`, `secret_request` (MCP, design 13)
- [ ] `ticket_list` with filters over MCP (MCP)
- [ ] Validate PM-driven moves against the section-5 flow; manual moves to any station bypass it today (WS risks)

- [ ] Call `claim_job` / `finish_job` from the runner; they are library-only today (JOBS)
- [ ] Reconcile `running` jobs after a daemon restart: requeue or fail them (JOBS)
- [ ] Runner event stream (`progress | tool | message | usage | ask`) and a `job_events` table (JOBS)
- [ ] Queue priority from design 5 (parked, then rework, then new); the queue is FIFO today (JOBS)
- [ ] Rework loop: increment `ticket.round`, round caps, PM re-plan (JOBS, design 5)
- [ ] Parking and resume (`parked` is in the schema, unused) (JOBS)
- [ ] MCP `job_cancel` and `job_list` tools (JOBS)
- [ ] Card badge = newest job at the current station in any round; after a rework bounce the card shows the previous
      round's job until a new dispatch. Decide whether to filter by round once rounds increment (JOBS review)
- [ ] Tests: two truly concurrent dispatches (one 201, one 409) and a rollback of a failed cancel-on-move (JOBS review)
- [ ] Board: the Jobs list keeps the previous ticket's jobs until the new load returns; no "load more" past 50 jobs
      (JOBS review)

## v1 and later

- [ ] More than one seat per role; `seats > 1` is refused in v0 (JOBS)
- [ ] Settings → Squad backed by the DB, with a TOML import; the squad is config-only and needs a restart (JOBS)
- [ ] Runner labels and `requires` per role (JOBS, design 4)
- [ ] Budgets and limits per job (JOBS)

- [ ] Per-job, scoped tokens and job-scoped MCP access; today one token gives every MCP caller full board rights, and
      `actor: "mcp"` does not tell callers apart (MCP, design 6)
- [ ] Container runner, isolation, per-job home folders (WS, design 6, 8)
- [ ] Secrets (WS, design 9)
- [ ] Forge adapters: GitHub, Gitea/Forgejo, GitLab (WS, design 10)
- [ ] Team databases, multi-user sign-in (WS, design 12)
- [ ] CLI container images (WS, design 14)
- [ ] `release.yml`, `.releaserc.json`, `set-version.ts`, install scripts (WS, design 14)
- [ ] Settings pages other than Appearance: Squad, MCP servers, Projects, Data (WS, design 11)
- [ ] Drag-and-drop on the board (WS)

## Security and transport

- [ ] TLS, then allow non-loopback listen addresses (WS)
- [ ] `Secure` on the session cookie once TLS exists; today acceptable only because the daemon is loopback-only (WS risks)
- [ ] MCP over stdio (MCP)
- [ ] MCP sessions, resumable SSE, server-to-client requests and notifications (MCP)
- [ ] MCP OAuth, resources, prompts (MCP)
- [ ] `/.well-known/*` falls through to the board page (200 index.html); some MCP clients start OAuth discovery after
      a 401 and may get confused. Answer 404 there if the smoke shows it (MCP risks)
- [ ] MCP client configs (e.g. `~/.claude.json`) store the bearer token in plain text; look for env-var expansion
      or a token helper (MCP risks)
- [ ] Prompt injection: ticket text goes back to agents verbatim; handle with the PM and worker tools (MCP risks)

## MCP polish

- [ ] `ticket_create` and `ticket_move` carry no `destructiveHint: false`; the MCP default for a non-read-only tool
      is destructive, so clients may ask for confirmation more often than needed (MCP)
- [ ] Optional tool inputs are advertised as `"type": ["integer", "null"]` (schemars 1.x default); check stricter
      clients (MCP)
- [ ] The store-failure path (JSON-RPC `-32603`) has no test; it could not be triggered in tests or the smoke (MCP)
- [ ] Run a real Claude Code session against `/mcp` with the README snippet (MCP)
- [ ] rmcp answers 405/406/413/415 in plain text, not the `ApiError` JSON shape (MCP security review)
- [ ] Tests for a chunked body over the limit and for a cookie on `/mcp/` sub-paths; both verified by hand only (MCP
      security review)
- [ ] The `/mcp` Origin check accepts any port on localhost; consider requiring the listen port (MCP security review)
- [ ] README: `$(harness-useful-kanban token)` puts the token in `claude mcp add`'s argv for a moment; suggest
      env-var expansion in headers if Claude Code supports it (MCP security review)

## Data

- [ ] Retention (Settings → Data): needs a migration that relaxes the append-only triggers on `activity` (WS risks)
- [ ] Section-12 fields in activity (who, where, cost, secrets used, links) in `data` or later migrations (WS)

## Open checks

- [ ] Per-CLI headless checks and smoke tests before each adapter (design 16)
- [ ] Confirm the `claude mcp add --transport http … --header "Authorization: Bearer <token>"` syntax used in the
      README (MCP)
