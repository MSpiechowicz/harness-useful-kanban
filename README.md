# harness-useful-kanban

A kanban board that runs AI coding agents station by station. See [docs/design.md](docs/design.md).

## Status

Walking skeleton: see [docs/plan-v0-walking-skeleton.md](docs/plan-v0-walking-skeleton.md).

## Build

```sh
bun install && bun run build && cargo build --release
```

## Run

```sh
harness-useful-kanban serve
harness-useful-kanban token
```

## Configure the squad

Each role (`pm`, `designer`, `developer`, `tester`, `reviewer`) works one station: `spec`, `design`, `dev`, `test` and
`review`. A job queued for a ticket runs on its station's role, with the harness and model that role has. Set them
in the config file (`<data dir>/config.toml`, or `--config`); a role left out uses `claude` with no model. A change
needs a restart, and a job already queued keeps what it was queued with.

```toml
[squad.developer]
seats = 1            # v0 runs exactly one seat per role
harness = "codex"    # claude, codex, gemini, vibe or opencode
model = "gpt-5"      # optional, 1 to 100 characters
```

In this version a job only waits in the queue: nothing runs it yet. A ticket has one open job at a time, and moving
the ticket cancels its open job.

## Connect an MCP client

The daemon serves MCP (Streamable HTTP, JSON responses, no sessions) at `http://127.0.0.1:4327/mcp`. It takes the same
token as the API, as a bearer header; a session cookie is refused. The tools are `board_list`, `ticket_get`,
`ticket_create`, `ticket_move`, `activity_list` and `job_dispatch`. A ticket made or moved this way, or a job queued
this way, shows on the board at once and is logged with the actor `mcp`.

With Claude Code:

```sh
claude mcp add --transport http harness-kanban http://127.0.0.1:4327/mcp \
  --header "Authorization: Bearer $(harness-useful-kanban token)"
```

The client keeps the token in its config file in plain text, and anyone with the
token has full rights on the board. Keep that file private, and do not add the server with `--scope project`: that
writes the token into the repository's `.mcp.json`, where it can be committed.

## Develop the board

Start a daemon, then run the dev server against it:

```sh
HARNESS_KANBAN_TOKEN=… bun run dev:web
```

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).
