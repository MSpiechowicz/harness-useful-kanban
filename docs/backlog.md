# Backlog: deferred work

Everything a coding pass left out of its scope, so the next pass does not lose it. Each item names the plan that
deferred it. Remove an item when a pass delivers it; add new ones at the end of each pass.

Plans: [v0 walking skeleton](plan-v0-walking-skeleton.md) (WS), [v0 MCP server](plan-v0-mcp-server.md) (MCP),
[v0 squad, seats and jobs](plan-v0-squad-jobs.md) (JOBS),
[v0 local runner](plan-v0-local-runner.md) (RUNNER).
Milestones follow [design.md](design.md) section 15.

## v0 (still open)

- [ ] Plain-git forge: approve on the board, the daemon merges and pushes (WS, design 10)
- [ ] MCP tools for the PM: `ticket_spec`, `ticket_route`, `task_answer` (MCP, design 13)
- [ ] MCP tools for workers: `task_get`, `task_update`, `task_done`, `task_ask` (MCP, design 13)
- [ ] MCP tools for secrets: `secret_list`, `secret_request` (MCP, design 13)
- [ ] `ticket_list` with filters over MCP (MCP)
- [ ] Validate PM-driven moves against the section-5 flow; manual moves to any station bypass it today (WS risks)

- [ ] Queue priority from design 5 (parked, then rework, then new); the queue is FIFO today (JOBS)
- [ ] Rework loop: increment `ticket.round`, round caps, PM re-plan (JOBS, design 5)
- [ ] Parking and resume (`parked` is in the schema, unused) (JOBS)
- [ ] MCP `job_cancel` and `job_list` tools (JOBS)
- [ ] Card badge = newest job at the current station in any round; after a rework bounce the card shows the previous
      round's job until a new dispatch. Decide whether to filter by round once rounds increment (JOBS review)
- [ ] Tests: two truly concurrent dispatches (one 201, one 409) and a rollback of a failed cancel-on-move (JOBS review)
- [ ] Board: the Jobs list keeps the previous ticket's jobs until the new load returns; no "load more" past 50 jobs
      (JOBS review)

- [ ] Runner config holds only the connection (daemon URL, credential) and what the runner offers (CLIs, Docker,
      labels, slots). What runs is chosen per role on the board side: agent/harness CLI, model, effort, and runtime
      (local process or a Docker image with that CLI), sent in `job.start`. User requirement, 2026-12-07.

- [ ] Real Claude Code run (uses the user's login and quota): confirm stream-json shapes, whether `--verbose` is
      required, `manual` + `--permission-prompts none` for read-only roles, and save a sanitized transcript as a
      parser fixture (RUNNER, design 16)
- [ ] Read-only roles still load user/project/local Claude settings (allow rules, hooks), including a
      `.claude/settings.json` committed by an earlier job; consider `--setting-sources user` or `--restricted` (RUNNER review)
- [ ] The daemon token file is readable by the agent (same user, `HOME` passed); real fix is isolation (RUNNER review)
- [ ] SIGKILL/OOM of the runner leaves the agent running until the next runner start sweeps it (RUNNER review)
- [ ] The Bash git allowlist is convenience, not containment: the agent's own `git add`/`git commit` still run the
      repo's filters and hooks, and Edit/Write/Bash limits are Claude's permission checks, not a sandbox. Real
      containment needs the docker/sandbox runtime (RUNNER review)
- [ ] Two runners sharing one work-dir can race on `.pids`, `release_branch` and `worktree prune`; lock the work-dir
      per runner (RUNNER review)
- [ ] Aborted jobs leave their worktree until the same branch runs again; at runner start, after `pids::sweep`,
      remove clean `job-*` worktrees this runner does not hold (RUNNER review)
- [ ] Repos with real submodules never get job worktrees auto-removed (kept with the nested-repo reason) (RUNNER review)
- [ ] `pids::read_record` TOCTOU: a file swapped for a FIFO between the check and `open` blocks; needs `O_NONBLOCK`
      (nix `fs` feature) (RUNNER review)
- [ ] The runner's git timeout kills git but not grandchildren it spawned (e.g. a filter program) (RUNNER review)
- [ ] Read-only roles have no Bash allowlist and rely on Claude's `manual` classification for `git log --output`;
      verify in the real run (RUNNER review)
- [ ] Execute `runtime = "docker"` jobs (contract is in place; the v0 runner offers only `process`) (RUNNER)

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
