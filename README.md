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

## Shared board with Docker Compose

On the squad host, build the board and create an account per teammate. In Bash:

```bash
docker compose up -d --build
read -rsp 'Password for alice: ' password && echo
printf '%s\n' "$password" | docker compose exec -T board harness-useful-kanban user add alice
unset password
```

Open http://127.0.0.1:4327. The board runs as uid 10001. Compose keeps the SQLite database,
accounts, config and daemon token in the `board-data` volume at `/data`. Use `docker compose down`
to stop and remove the containers while keeping the volume. The relay publishes only on the host's
loopback interface. Keep it private because the board uses plain HTTP.

Teammates with SSH access can run the following on their own machines, leave the tunnel open
and sign in at http://127.0.0.1:4327 with their individual accounts:

```sh
ssh -N -L 127.0.0.1:4327:127.0.0.1:4327 user@squad-host
```

For agent jobs, run the matching runner on the squad host from this checkout with Rust installed.
Keep the daemon token private. The runner needs it to connect:

```sh
HARNESS_KANBAN_TOKEN="$(docker compose exec -T board harness-useful-kanban token)" \
  cargo run --release -p harness_useful_runner -- run
```

Use a [Codex](#the-codex-image) or [Claude Code](#the-claude-code-image) job image and configure the role and credentials as
described below. The runner uses the host's Docker installation. The board has no Docker socket
or host checkout mounted. A clone project lets the runner fetch the repository itself. For a local
project, bind-mount its checkout into the board at the same absolute path as on the runner and
ensure the board user has the Git permissions and credentials needed for merges and pushes.

## Sign in

The board signs in with the daemon token (`harness-useful-kanban token` prints it), or with a board user's
username and password. Add a user with the password on standard input (pipe it, so it stays out of the shell
history), list the users with:

```sh
printf '%s\n' 'the-password' | harness-useful-kanban user add alice
harness-useful-kanban user list
```

Passwords are stored as Argon2id hashes; only hashes are kept. Creating users over the API
(`POST /api/users`) needs the daemon token as a bearer header — a password session cannot add users. Password
sign-in crosses the wire only while the daemon is loopback-only; TLS is a separate item (docs/backlog.md).

## Team database (libSQL)

By default the board lives in a SQLite file in the data dir (`kanban.sqlite3`). To keep it on a remote libSQL
team database instead — so several daemons share one board — set a URL in the config file or the environment:

```toml
# <data dir>/config.toml
[database]
url = "libsql://your-db.turso.io"   # https:// works too; plain http:// only on loopback
token = "env://TURSO_TOKEN"          # a secret reference; the value never sits in the file
```

```sh
export HARNESS_KANBAN_DATABASE_URL="libsql://your-db.turso.io"
export HARNESS_KANBAN_DATABASE_TOKEN="…"   # the literal token; it wins over the file
```

PostgreSQL works the same way — a `postgres://` URL, with the password as the token (never in the URL; a bare
`user@` is allowed, a `user:password@` is refused):

```sh
export HARNESS_KANBAN_DATABASE_URL="postgres://kanban@db.example.com:5432/kanban?sslmode=require"
export HARNESS_KANBAN_DATABASE_TOKEN="…"
```

Off loopback the connection always uses TLS (`sslmode=disable` is refused; `prefer` is raised to `require`,
and the certificate chain and host name are verified — rustls with the platform's roots, or the PEM file
`sslrootcert` names); on loopback `sslmode` is followed. The URL never carries a password, and the schema is
migrated on the remote database like on the local file. `GET /api/data` (Settings → Data) shows the backend,
its redacted location and whether it answers right now. MongoDB / DocumentDB is a separate backlog item
(docs/backlog.md).

## Configure the squad

The squad has nine roles: `pm`, `scout`, `planner`, `designer`, `backend`, `frontend`, `tester`, `reviewer` and
`security_reviewer`. Each works a station: `scout` and `planner` work `spec`, `designer` works `design`, `backend` and
`frontend` work `dev` (one ticket has one open station job, but either role can take it), `tester` works `test`, `reviewer`
works `review` and `security_reviewer` works `security_review`; the `pm` serves no station. On the board the stations
that share a team share a column: Spec (spec + design), Development (dev) and Review (review + security review). A job
queued for a ticket runs on its station's default role (the planner for spec, the backend for dev), or on another role
that serves the station when the dispatcher picks one (`role` on `job_dispatch`). A job runs with what its role is set
to: the harness, model, effort and runtime. The squad lives in the daemon's database: the config file
(`<data dir>/config.toml`, or `--config`) is imported into it when the database is fresh, and `POST /api/squad/import`
re-imports it later. Change it without a restart with `PUT /api/squad` (the whole squad as JSON, validated like the
file, logged as `squad.updated`); a role left out uses `claude` with no model, no effort and the `process` runtime.
A job already queued keeps what it was queued with. On the board the same settings are editable under
**Settings → Squad** (roles, seats, limits, secret references, agent config) and **Settings → MCP servers** (the
per-role MCP servers). The project lives in the database like the squad: the config file's `[project]` table is
imported when the database is fresh, `POST /api/project/import` re-imports it later, and `PUT /api/project` (the
whole `[project]` table as flat JSON, validated like the file, logged as `project.updated`) changes it without a
restart — the forge is rebuilt and new jobs and merges use the new project. On the board it is editable under
**Settings → Projects**, and **Settings → Data** shows where the database, token file and config file live.

```toml
[squad.backend]
harness = "codex"    # claude, codex, gemini, vibe or opencode
model = "gpt-5"      # optional, 1 to 100 characters
effort = "high"      # optional: low, medium, high, xhigh or max
runtime = "process"  # process (default), or docker with an image
# image = "harness-useful-cli-codex:0.177.4"   # required for docker, not allowed with process; no whitespace, at most 200 characters
seats = 1            # 1 to 16 seats per role; a runner takes as many jobs at once as its --slots (default 1)
requires = []        # runner labels this role's jobs need, e.g. ["gpu"]; the daemon hands them only to
                     # runners started with --label gpu

[squad.backend.limits]        # what bounds the role's jobs; copied into each job when it is queued
timeout_secs = 1800           # wall-clock, the runner stops the agent at it (1 to 86400)
# max_cost_usd = 0.50         # optional cost budget; a job that reports more fails as over budget

[squad.backend.env]           # secret references the role's jobs get, as NAME = reference (design 9);
                              # copied into each job when it is queued. References only, never values:
DATABASE_URL = "env://DATABASE_URL"   # the runner resolves it with its own access; v1 supports
                                       # env://NAME (read from the runner's own environment)

[project]
repo = "/home/me/app"  # an existing folder: the git repository the jobs work in
base_ref = "HEAD"      # optional: the ref a job's branch starts from
remote = "origin"      # optional: the remote an approved ticket is pushed to
base_branch = "main"   # optional: the branch on the remote an approved ticket is merged into
```

### Autopilot

A PM agent orchestrates tickets while the board-wide **Settings → Squad → Autopilot** switch is on, which it is by
default (a board upgraded from an earlier build keeps a choice someone already made there). The daemon watches for events and queues short PM turns. The PM uses its own squad configuration and seats
(one by default), can run alongside a worker and never edits files.

- **Intake** starts on the oldest available backlog ticket when Spec is empty and no intake is queued, running or parked.
  The PM moves it to Spec, sets the spec, acceptance criteria and route, then dispatches the first role.
- **Review** follows a completed or failed squad job. The PM reads the report and any `pass` or `changes`
  verdict, decides whether to advance or send work back to Dev, and dispatches the next role.
- **Question** wakes the PM when a worker asks for help. The PM can answer directly or ask you. Reply under
  the parked PM job in the ticket’s Jobs section to resume it.
- **Escalation** flags a check at the round limit. An explicit `Outcome: blocked` in a PM report counts as a failure.
  The watcher retries a failed PM turn once. A second failure leaves a stop comment.
  Move the ticket, answer, comment or dispatch to take over or restart work.

Every finished or failed job posts a report. PM notes preserve decisions, reasons, risks and next steps for the
next turn. A PM turn reads the ticket history and its trigger in the prompt and can refresh it with `task_get`.
Only its scoped token can call `pm_move`, `pm_spec`, `pm_route`, `pm_dispatch`, `pm_answer` and `pm_note`,
all with its own job id. The PM uses `task_ask` to ask you. Approval stays human. A ticket awaiting approval
does not block intake.

### Agent configuration per role

Each role's agent can be configured on top of the safe defaults (`[squad.<role>.agent]`). Everything left out keeps
the default, and the whole config travels with the job in `job.start`, so a runner needs no per-role setup:

```toml
[squad.backend.agent]
permission_mode = "dontAsk"                  # optional; only the roles that write code (backend, frontend, tester) take one
allowed_tools = ["Bash(cargo test:*)"]      # optional; extra tools a writing role may use unasked
disallowed_tools = ["Bash(git push:*)"]      # optional; tools no role may use at all
claude_md = true                             # optional; append the repo's CLAUDE.md to the prompt (as prompt text, never as settings)
prompt = "Always run the tests first."      # optional; an extra role instruction appended to the role prompt

[squad.backend.agent.mcp_servers.memory]   # optional; the MCP servers the job loads, by name
type = "stdio"                               # stdio (a command) or http (a url)
command = "harness-memory"
args = ["mcp"]                               # optional
env = { DB = "team" }                        # optional; plain values in v0, secret references come with secrets

[squad.backend.agent.mcp_servers.docs]
type = "http"
url = "https://mcp.example.com/mcp"
```

The safe defaults every Claude job gets, which this config only narrows or extends: empty settings sources,
no MCP servers beyond the board and the role's own (`--strict-mcp-config`, so the user's own servers — which may
hold the board's token — stay unloaded), the git-only Bash allowlist for writing roles, and no Edit/Write tools for
the read-only roles (pm, scout, planner, designer, reviewer, security_reviewer). A read-only role cannot take a permission mode or an allowlist.

The runner keeps a hard safety floor of its own, set by the machine owner at start: `bypassPermissions` is refused
unless the runner runs with `--allow-bypass`, and a job asking for more than the floor (or for an unsafe value) is
refused, like a CLI the runner does not offer. The env allowlist and the process kill always apply.

A runner takes the queued job whose harness, runtime and labels it offers, in queue order (design 5): rework on a
ticket already in flight before a brand-new ticket, oldest first within each group. It takes as many jobs at once
as its slots (`--slots <n>`, 1 to 16, default 1), each on a free seat of the job's role (`<role>-1`, `<role>-2`,
…), so `seats > 1` splits a role's work over several runners or over one runner with several slots. A role with
`requires = ["gpu"]` only gets jobs from runners started with `--label gpu`. A `docker` job waits
until a runner that offers docker connects — the local runner offers it when `docker version` answers (`--docker
<path>` names the program, default `docker`). The runner never starts Docker itself, but it asks again every 30 s
(`--recheck <seconds>`, 5 to 3600, or 0 for never), so starting Docker after the runner is enough: the runner tells
the daemon (a daemon on protocol 1.0 learns it from a new hello once the runner is idle) and the waiting job starts.
The same re-check notices a claude or codex CLI that was installed or went away.

The board says why a queued job still waits: the ticket's job list shows the reason (no runner connected, no
connected runner offers the harness or docker, none has the role's labels, every seat of the role is busy, every
fitting runner is busy, or simply waiting its turn), and a board card shows a small hint while its job is blocked.
`GET /api/queue` lists every queued job with its reason, and `GET /api/jobs` adds `waiting` to queued jobs. The
daemon knows the connected runners from the `runners` table, so it works when several daemons share a team
database: each connection's row is refreshed every 30 s and ignored after 90 s without one.

A job fails when a runner takes it and the config has no
`[project] repo`. A runner that starts with `--id gpu-box` says so in its hello, and the daemon records it on the
jobs it takes (`runner` on the job, so the activity log's "where" names the machine).

A job's `[squad.<role>.env]` references are resolved by the runner when it takes the job, with the runner's own
access — v1 supports `env://NAME`, which reads `NAME` from the runner's environment (the agent itself never
inherits that environment). Resolved values join only that job's agent environment (also inside docker containers),
are masked out of everything the runner streams back, and a reference the runner cannot resolve fails the job
before the agent starts. Values never cross the daemon or MCP: `secret_list` shows the project's declared
references and which role gets which name from which reference, names only.

A `docker` job runs in one container of the role's image, named `harness-kanban-job-<job>-<pid>-<millis>`. On Unix
the job's git worktree, made on the host as usual, is mounted at its own host path and is the working folder; the
repository's git folder is mounted at its own path too, **read-only**, with only `objects/`, `refs/`, `logs/`
(`reftable/` when present) and the worktree's own `worktrees/<name>/` writable, and that folder's `commondir`,
`gitdir` and `config.worktree` read-only again. So the agent commits normally (as the repository's `user.name` /
`user.email`), but cannot change the config, hooks or anything else the runner's own git later trusts; a
`config.worktree` a container leaves behind is removed before the runner's git runs. Deleting branches, `gc` and
`pack-refs` fail in the container, and `git commit` may print `Unable to create '…/packed-refs.lock'` while still
succeeding. On Windows the worktree is mounted at `/work` with no git folder. An empty per-job home folder is mounted
at `/home/agent` and set as `HOME`, so nothing one job leaves in its home reaches the next. The container runs as the
runner's own user on Unix, with `--init`, `--cap-drop=ALL` and `no-new-privileges`; it gets only the allowlisted
environment, passed by name (`--env=NAME`, so no value shows up in the host's process list), without the host's
`PATH`, `SHELL`, `TMPDIR`, `USER`, `LOGNAME` or `CLAUDE_CONFIG_DIR`; and the image's own CLI runs by the file name of
`--claude` or `--codex`. The container is removed with `docker rm -f` when the job ends — including after a cancel or a timeout,
when the killed `docker run` client cannot remove it itself — and containers a crashed runner left behind are removed
when the next runner starts.

A container cannot reach the daemon on `127.0.0.1`, so the runner starts a **board relay** with its first docker job
and names it in the job's prompt as `http://harness-kanban-board:<port>/mcp` (`--add-host`). The relay passes on only
`POST /mcp` — any other method or path, a foreign `Host`, an `Origin` or a body over 4 MiB is refused without reaching
the daemon — and the daemon still checks the job's token. It listens on `127.0.0.1` with docker's `host-gateway` on
Docker Desktop (whose containers run in a VM), and on the docker bridge's gateway address (`172.17.0.1`, typically)
with a plain docker engine; a host firewall that drops traffic from `docker0` to the host must allow it.

### Rust tests in Docker

Both CLI images include the Rust 1.98.0 toolchain from `rust-toolchain.toml`, Cargo, Clippy,
rustfmt, build-essential, CMake, pkg-config and OpenSSL headers. Each job has a fresh Cargo
cache, so projects with external crates need registry access. Run `scripts/test-cli-rust.sh`
to compile, lint and test a standalone crate offline in both images.

### Browser testing in Docker

Both CLI images include Bun, Playwright and its matching Chromium and Firefox builds.
Run `bun`, `playwright`, `chromium` or `firefox` directly. Firefox is on PATH at `/usr/local/bin/firefox`.
Node scripts can use `import { chromium, firefox } from "playwright"` and launch either browser
without downloading it. Project dependencies take precedence,
so a different local Playwright version may require its own browser revision.

Run `scripts/test-cli-browser.sh` to check both local `:latest` images offline as a non-root user.
It opens a page, checks a checkbox and captures a screenshot.

### The Codex image

On the runner host, run `scripts/update-cli-images.sh` with npm and Docker installed.
It checks both npm latest tags, skips current images and verifies new builds before tagging them.
It updates the Dockerfile pins in your checkout and keeps older image tags available for rollback.
Use `:latest` in Squad to follow local updates or a version tag to stay pinned.

The runner probes the host programs with
`codex --version` and `claude --version` to advertise each installed CLI, even for Docker jobs.
Use `--codex <path>` or `--claude <path>` for nonstandard locations. Keep the executable names
the same as inside the images. Restart the runner after installing or upgrading it.

To rebuild from the checked-in pins without checking npm for upgrades:

```sh
scripts/build-cli-image.sh codex
scripts/build-cli-image.sh claude
```

For ChatGPT subscription access, sign in with Codex on the runner host and point the runner
at the file-backed login. For example, in Fish before starting the runner:

```fish
set -gx HARNESS_KANBAN_CODEX_AUTH_FILE "$HOME/.codex/auth.json"
```

In Bash use `export HARNESS_KANBAN_CODEX_AUTH_FILE="$HOME/.codex/auth.json"`. Adjust the path
for a custom Codex home. Keyring-only logins have no file to import. Leave `CODEX_API_KEY`
unset in both the runner and the role for subscription jobs. A role's explicit `CODEX_API_KEY`
secret reference takes precedence, followed by the runner's `CODEX_API_KEY`. Both use API billing.

Only enable this on a runner serving trusted projects and images. Each Codex Docker job can read
the session access and ID tokens in its private home. The runner reads the file anew per job,
omits the refresh token and host configuration, masks token values in reported output and
removes the job home on completion. If a session expires, refresh the host login and retry.
After an abrupt host shutdown, check the work folder's `.homes` for abandoned job data.
Process jobs continue to use their normal local Codex login when no API key is configured.

In **Settings → Squad**, set each role's harness, runtime and image together. For example:

```toml
[squad.backend]
harness = "codex"
runtime = "docker"
image = "harness-useful-cli-codex:latest"

[squad.reviewer]
harness = "claude"
runtime = "docker"
image = "harness-useful-cli-claude:latest"
```

Codex uses `codex exec --json` with the ticket on stdin and the scoped board MCP server.
It supports model, effort through `xhigh`, timeout and the role's extra prompt. Leave the other
agent settings and USD budget unset. Codex reports tokens without a dollar cost, so the runner
rejects jobs with a USD limit.

Process jobs use Codex's `workspace-write` or `read-only` sandbox. Inside Docker the runner uses
`--sandbox danger-full-access` because nested bubblewrap requires namespaces unavailable in
standard Docker. Docker enforces isolation. Read-only roles get read-only worktree and Git mounts.
Writing roles can execute commands and write to the mounts described above. Use trusted images
and scope credentials to the job.

### The Claude Code image

`images/cli-claude/` is the image a docker role runs: Claude Code at a pinned version (`ARG CLAUDE_CODE_VERSION`),
git, curl, jq, ripgrep and the usual shell tools, usable by any uid (an entrypoint gives an unknown uid a passwd
line). Build it and name the tag in the role:

```sh
scripts/build-cli-image.sh claude        # builds harness-useful-cli-claude:<version> and :latest
```

```toml
[squad.backend]
runtime = "docker"
image = "harness-useful-cli-claude:2.1.346"
```

The container has no Claude login of its own (its home is empty). Make a long-lived token once with
`claude setup-token` and export it in the shell that starts the runner — `export CLAUDE_CODE_OAUTH_TOKEN=…` (or
`ANTHROPIC_API_KEY` for API billing); the runner passes either to the container by name. Paths under a private
`/tmp` (some sandboxes) are invisible to the docker daemon, so keep the runner's work folder and the repository under
your home. A real-container test runs with
`HARNESS_KANBAN_DOCKER_TESTS=1 HARNESS_KANBAN_DOCKER_IMAGE=harness-useful-cli-claude:2.1.346 cargo nextest run -p harness_useful_runner --test docker`.

A ticket has one open job at a time, and moving the ticket cancels its open job.

### Approve on the board (plain-git forge)

With `forge = "plain"` (the default), approval happens on the board: moving a ticket to **Merge** makes the daemon
merge the ticket's newest finished job's branch (`kanban/<ticket>`) into the remote's `base_branch` and push it. The
merge runs in a temporary worktree, so your own checkout is never touched, and one merge runs at a time. The ticket
then lands in **Done** with a `forge.merged` row in its timeline; a conflict or a rejected push sends it back to
**Dev** with a `forge.merge_failed` row. The move is refused with 409 when no `[project] repo` is set, or when no job
of the ticket has finished with a branch.

### Projects: several repositories, cloned by the runner

The board holds several projects (**Settings → Projects**, `GET/POST /api/projects`, `GET/PUT/DELETE
/api/projects/{id}`); every ticket belongs to one, picked in the new-ticket form or with `project` on
`POST /api/tickets` and MCP `ticket_create` (`project_list` names them). The config file's `[project]` table seeds the
first project while the database has none, and `/api/project` still reads and writes that default project. A project
with `forge = "plain"` needs a local `repo`. A GitHub, Gitea or GitLab project may leave `repo` out: it is then a
**clone project** — the runner keeps its own bare clone per repository under `<work dir>/.repos/<host>/<slug>`,
fetches it before every job (one job at a time per repository), starts the ticket's branch from
`origin/<base_branch>` (or from `origin/kanban/<id>` on a rework, moved up to the remote's when someone pushed on top
of it), and when the job ends with a commit it pushes `kanban/<id>` to the forge itself — never forced, and a
refused push fails the job. The daemon then opens the PR from that branch without a local checkout of its own.

```toml
[project]
forge = "github"
slug = "me/app"
token = "env://GITHUB_TOKEN"   # read by the daemon (API calls) AND by each runner (fetch and push)
base_branch = "main"
```

The token reference is resolved by the daemon and by every runner from its own environment, so export
`GITHUB_TOKEN` (a fine-grained token with contents and pull requests read/write on the repositories) in both shells.
The runner hands it only to its own `git fetch` / `git push` (as an `http.<url>.extraHeader` in the environment,
never in argv or the clone's config) and masks it in everything it streams back; agents never get it.

### Approve on GitHub (the GitHub forge)

```toml
[project]
repo = "/home/me/app"          # the local clone the runners work in; `remote` points at GitHub
forge = "github"
slug = "me/app"                # owner/repo on the forge
token = "env://GITHUB_TOKEN"   # a secret reference, never a value; v0 resolves env://NAME from the daemon's environment
# api = "https://github.example.com/api/v3"   # GitHub Enterprise
# reviewers = ["alice"]        # whose PR review approves; empty means any reviewer but the bot itself
```

Moving a ticket to **Awaiting approval** (on the board or with the PM's `ticket_move` over MCP) pushes the ticket's
branch to `remote` and opens a pull request titled `#<id> <title>` with the description, spec and acceptance as its
body; the card links the PR. Every 10 s the daemon reads the PR's reviews and checks: an approval from a configured
reviewer on the current head commit with green checks merges the PR through the GitHub API (`forge.merged`, ticket to
**Done**); "request changes" sends the ticket back to **Dev** in a new round with the reviewer's comments as findings
(`forge.changes_requested`); a merge conflict is `forge.merge_failed` back to **Dev**. Moving to **Merge** by hand
merges only an already-approved PR and is a 409 otherwise. Webhooks (so approval is seen at once) come later; polling
is the fallback. The token's value never leaves the daemon: it is sent only as the API's `Authorization` header.

#### Solo approval and CI repair on GitHub

**Solo approval** is on by default for new and existing GitHub projects with an empty **Approvers** list.
Anyone with board write access can approve these projects. To turn it off, open **Settings → Projects**,
select the project and clear **Solo approval** under **Advanced**, or seed it with `solo_approval = false`.
Explicit opt-outs and configured approvers take precedence. With solo approval on, the board waits
for explicit confirmation instead of merging automatically from GitHub reviews. In **Awaiting approval**,
**Approve & merge** requires passing CI, no outstanding change requests and the same commit you reviewed.
GitHub still enforces repository rules. A successful merge moves the ticket to **Done**.

The card and ticket show checks for the current PR head. **Refresh** fetches a fresh result.
The GitHub token needs read access to checks and commit statuses. Missing results and unavailable
checks cannot be used for solo approval. Two actions are available for failed checks.

- **Retry** asks GitHub Actions to rerun that job and its dependents. It requires Actions write access.
- **Fix CI** reads failed GitHub Actions job logs (Actions read access), falling back to check annotations.
  It includes short error excerpts in the backend job prompt on the existing PR branch. If the only
  evidence is an exit code, supply the relevant error without secrets before queuing the repair. The job runs focused tests and publishes its commit to
  the branch. The ticket stays in **Awaiting approval**, without a new PM round. A new push can
  trigger the repository's usual GitHub workflows. Review the diff again before merging.

### Approve on Gitea, Forgejo or Codeberg (the Gitea forge)

The same flow as GitHub, over the Gitea API:

```toml
[project]
repo = "/home/me/app"
forge = "gitea"
slug = "me/app"
token = "env://GITEA_TOKEN"                  # secret reference, resolved from the daemon's environment
api = "https://codeberg.org/api/v1"           # required: the API base including /api/v1
# reviewers = ["alice"]
```

Pulls, reviews (`approved` / `requested_changes`), the combined commit status as checks, comments and merging all
map onto the same `Forge` interface as GitHub, so the board, the poller and the activity rows are identical; Gitea
authenticates with `Authorization: token <token>`.

### Approve on GitLab (the GitLab forge)

The same flow again, over the GitLab API:

```toml
[project]
repo = "/home/me/app"
forge = "gitlab"
slug = "group/app"                  # may nest: "group/sub/app"
token = "env://GITLAB_TOKEN"        # secret reference, resolved from the daemon's environment
# api = "https://gitlab.com/api/v4"  # the default; self-hosted sets its own
# reviewers = ["alice"]
```

Merge requests are addressed by the URL-encoded project path; approval comes from the MR's approvals, unresolved
blocking discussions count as "requested changes", the latest pipeline is the checks, and merging is
`PUT …/merge_requests/{iid}/merge`. GitLab authenticates with `PRIVATE-TOKEN: <token>`.

## Connect a runner

A runner connects to the daemon at `ws://127.0.0.1:4327/runner` and takes jobs. The protocol is JSON text frames:
`hello`, `welcome` or `refusal`, then `start`, `cancel`, `event`, `done`, `error` and, from protocol 1.1,
`capabilities` (what the runner now offers; see the `runner` module of
`harness_useful_kanban_protocol`). It takes the daemon token as a bearer header, never a cookie, and refuses any
`Origin`. A job shows its runner's events as a log in the ticket's detail. When the connection drops the daemon fails
the jobs the runner held ("runner disconnected"), and when the daemon starts it fails every job that was running
("the daemon restarted").

The runner's allowlist of Bash git commands is a convenience, not containment: with `runtime = "process"` an agent
runs as you, with your files; with `runtime = "docker"` it runs in a per-job container, which is the isolation. Every
Claude job uses `--setting-sources ""` and `--strict-mcp-config`. Jobs without MCP use `--safe-mode`.
Claude Code 2.1.346 also suppresses explicit MCP servers in safe mode, so jobs with MCP disable slash commands,
hooks and auto-memory separately and exclude CLAUDE.md discovery. The runner can still append a requested
CLAUDE.md as prompt text.
The built-in Co-Authored-By trailer is switched off (`--settings`), so a job's commits carry only the runner's Kanban
trailers. In
`acceptEdits` a job may also write files in its worktree with shell redirections; other programs are denied. A worktree that holds uncommitted changes or a nested git repository is kept,
not removed.

## Connect an MCP client

The daemon serves MCP (Streamable HTTP, JSON responses, no sessions) at `http://127.0.0.1:4327/mcp`. It takes the same
token as the API, as a bearer header; a session cookie is refused. The tools are `board_list`, `ticket_get`,
`ticket_list` (filter by station), `ticket_create`, `ticket_move`, `activity_list`, `job_dispatch`, `job_list` (page the
jobs, filter by ticket or state) and `job_cancel` (cancel a queued, running or parked job), plus the PM's `ticket_spec` (write the spec and
acceptance criteria, stored on the ticket), `ticket_route` (move the ticket to its next station) and `task_answer`
(answer a worker's question into the ticket's decisions log), and the worker's `task_get` (a job and its ticket —
the handoff packet), `task_update` (progress into the job's log), `task_ask` (ask, then end the turn) and `task_done`
(finish the job; the head commit is read from the project repository when not given), plus `secret_list` and
`secret_request` for secrets — names only, never values: the project declares its references as
`[project] secrets = ["op://Dev/app-db/url", …]` and `secret_request` records a missing one in the activity log as
`secret.requested` for you to provide out of band. A ticket made or moved this way, or a job queued or finished this
way, shows on the board at once and is logged with the actor `mcp`. MCP moves follow the train (design 5): forward
to any later station (the PM picks the stations per ticket, so `design` or `security_review` may be skipped), back
to dev from test, review, security_review, awaiting_approval or merge with findings, or to `cancelled` from any
station; backwards moves and anything out of `done`/`cancelled` are refused. Moves made by hand on the board are
not checked.

Jobs get their own scoped token (design 6): when a runner claims a job, the daemon mints a random token for it and
sends it in the `start` frame; the runner hands it to the agent as `HARNESS_KANBAN_JOB_TOKEN` (also inside docker
containers) and the prompt names the board's `/mcp` endpoint. With that token an agent may call only its own job's
`task_get`, `task_update`, `task_comment`, `task_ask` and `task_done` (passing its job id), `ticket_attachment` on
its ticket and, for a PM turn, the PM tools described above. The REST API
and the runner socket reject the token, and the token stops working when the job ends. Those calls are logged with
the actor `job#<id>`, so the activity log tells agents apart.

With Claude Code:

```sh
# The token stays out of the config file: Claude Code expands ${VAR} in header
# values when it makes the call (verified with Claude Code 2.1.337; the bare
# $VAR form is NOT expanded). Single quotes keep the shell from expanding it
# at `mcp add` time, so the file holds the literal ${KANBAN_TOKEN}.
export KANBAN_TOKEN="$(harness-useful-kanban token)"
claude mcp add --transport http harness-kanban http://127.0.0.1:4327/mcp \
  --header 'Authorization: Bearer ${KANBAN_TOKEN}'
```

The plain form also works — `--header "Authorization: Bearer $(harness-useful-kanban token)"` — but it writes the
token itself into the client's config file. Whichever form you use, keep that file private, and do not add the
server with `--scope project`: that writes it into the repository's `.mcp.json`, where it can be committed. (With
the `${KANBAN_TOKEN}` form the file holds no secret, but the agent's shell still needs the variable set.)

Or over stdio, with no token at all — the client spawns the command, so the caller is a local process of the same
user, and the daemon serves the same tools from the same database over stdin/stdout:

```sh
claude mcp add --transport stdio harness-kanban -- harness-useful-kanban mcp
```

Anyone with the token has full rights on the board, so keep the client's config file private — with the
`${KANBAN_TOKEN}` form it holds no secret at all; with the plain form it holds the token in plain text.

## Develop the board

One command gets the whole harness ready to work, showing each step with a spinner and then ✓, ⚠ (done with a
warning, startup goes on) or ✗:

1. dependencies, the web bundle and the daemon and runner builds;
2. the claude and codex job images, brought up to the CLIs' latest npm versions with `scripts/update-cli-images.sh`
   (it rebuilds an image only when a new version is out, and records the new pin in its Dockerfile); with docker or
   npm unreachable this is a warning and the images stay as they are;
3. the daemon on `127.0.0.1:4327` (one already listening there is reused — restart it to run a new build), and, after
   an image update, the squad roles that named the old tag moved to the new one;
4. a runner that takes the board's jobs, and the dev server, both signed with the daemon token.

```sh
bun dev                # everything
bun dev --no-runner    # without the runner, e.g. when it runs on another machine
bun dev --no-images    # leave the job images as they are
bun dev --slots 2      # any other argument goes to the runner (see `harness-useful-runner run --help`)
```

Then the services' logs follow, each line marked `[daemon]`, `[runner]` or `[web]`; Ctrl+C stops them all. A runner
that stops — another one already holds its work folder, say — leaves the board running. The runner on its own, in a
terminal of its own:

```sh
cargo run -p harness_useful_runner -- run
```

The manual equivalent of `bun dev`, when you want the two in separate terminals: start the daemon with
`cargo run -p harness_useful_kanban -- serve`, then the dev server with
`HARNESS_KANBAN_TOKEN="$(cargo run -p harness_useful_kanban -- token)" bun run dev:web` (without a daemon every
`/api` call fails with `ECONNREFUSED`).

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).
