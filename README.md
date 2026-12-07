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

## Develop the board

Start a daemon, then run the dev server against it:

```sh
HARNESS_KANBAN_TOKEN=… bun run dev:web
```

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).
