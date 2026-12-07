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

## Connect an MCP client

The daemon serves MCP (Streamable HTTP, JSON responses, no sessions) at `http://127.0.0.1:4327/mcp`. It takes the same
token as the API, as a bearer header; a session cookie is refused. The tools are `board_list`, `ticket_get`,
`ticket_create`, `ticket_move` and `activity_list`. A ticket made or moved this way shows on the board at once and is
logged with the actor `mcp`.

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
