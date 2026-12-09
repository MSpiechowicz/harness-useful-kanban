# harness-useful-kanban — design

Status: draft for review, 2026-12-06. Nothing is built yet.

## 1. Goal

The user writes a ticket (title + description) and waits. A fixed squad of AI agents, led by a PM agent, takes the
ticket from spec to an approved, merged pull request, with no human step except approving the PR on the repo's own
forge.

Principle that runs through the whole design: **nothing is tied to one vendor or host**. Where the daemon runs, where
work runs, which AI CLI does the work, where secrets live and which git forge holds the repo are all behind small
adapter interfaces.

## 2. Parts

```
 user ──► board (web UI served by the daemon / MCP)
             │
             ▼
 ┌─────────────────────── kanban daemon ───────────────────────┐
 │ board · squad · station flow · seat queues · job table      │
 │ event log · runner registry · forge adapters · MCP server   │
 └───────▲──────────────────▲──────────────────▲───────────────┘
         │ outbound          │ outbound          │ outbound
     runner (laptop)     runner (VM)        runner (Docker/k8s)
     native CLIs         native CLIs        native CLIs
         │
         └─► secret providers (resolved on the runner, never in the daemon)

 shared database: cards + jobs + events, next to Harness Memory notes and Harness Knowledge docs
```

| Part | Job |
|---|---|
| Daemon | Owns the board, the squad, the station flow, seat queues, jobs and the event log. Serves MCP, the web board and the API. Talks to forges. Never runs agent work itself. |
| Runner | Small binary on any machine. Connects out to the daemon, advertises what it can run, executes one job per seat slot in a clean environment, streams events back. |
| Native CLIs | Each vendor's own CLI runs headless on a runner (Claude Code, Codex, Gemini CLI, Mistral Vibe, OpenCode, Pi …). Subscriptions are only ever used in their vendor's CLI (section 8). |
| Secret providers | Helper programs that turn references into values, on the runner. |
| Forge adapters | Open PRs, read review state, merge, on whatever forge hosts the repo. |
| Shared DB | Same storage backends as Harness Memory and Knowledge, so a ticket links to the notes and docs it used and leaves notes behind. |

## 3. The daemon runs anywhere

One binary, also shipped as an OCI image. Same behaviour on a laptop, a home server, a VM, a container or a
Kubernetes pod.

- **Config:** one file plus environment overrides. No host-specific paths.
- **Storage:** SQLite by default (zero setup), or any team database backend Harness Memory supports, through the same
  backend layer.
- **Network:** listens on a configurable address. Every client and runner authenticates with a token, also on
  localhost. TLS whenever the address is not loopback.
- **Reachability is the only requirement:** runners and the board must reach the daemon's address. If the daemon sits
  behind NAT and runners are elsewhere, any tunnel or private network works (WireGuard, Tailscale, SSH tunnel,
  reverse proxy). The daemon does not care which.
- **Forge events:** webhooks when the forge can reach the daemon, polling when it cannot. Chosen per forge
  automatically, both keep the board live with no manual refresh.
- **Same-host shortcut:** the daemon can start a built-in local runner, so a single-machine setup needs no extra
  install.
- **Users:** single-user token by default. Multi-user sign-in goes through an identity adapter (forge OAuth or OIDC),
  again not tied to one provider.

## 4. The squad: seats, not spawned agents

Resources are limited, so the user defines a fixed squad. A seat is capacity: it runs at most one job at a time.

```yaml
squad:
  pm:                 { seats: 1, harness: claude,  model: claude-opus-5-5 }
  scout:              { seats: 1, harness: claude }                  # research only, reads the spec station
  planner:            { seats: 1, harness: claude,  model: claude-opus-5-5 }
  designer:           { seats: 1, harness: gemini,  model: gemini-4-neon }
  backend:            { seats: 1, harness: codex }
  frontend:           { seats: 1, harness: codex }
  tester:             { seats: 1, harness: claude,  model: claude-sonnet-5-5 }
  reviewer:           { seats: 1, harness: claude,  model: claude-opus-5-5 }
  security_reviewer:  { seats: 1, harness: claude,  model: claude-opus-5-5 }
```

The roles map onto the train: `scout` and `planner` serve Spec, `designer` serves Design, `backend` and `frontend`
serve Dev (one ticket has one open job, but either role may take it — the orchestrator can run backend and frontend
work on the same ticket in turn, or on different tickets), `tester` serves Test, `reviewer` serves Review and
`security_reviewer` serves Security review. The PM serves no station. On the board the stations that share a team
share a column: **Spec** (spec + design), **Development** (dev) and **Review** (review + security review).

A role can also require runner labels (`requires: [gemini-login]`, `requires: [gpu]`). The daemon matches each job to a
runner that has the CLI, the login and the labels.

## 5. The train: stations

```
Backlog → Spec (PM) → Design → Dev → Test → Review → Security review → Awaiting approval → Merge → Done
                               ▲           │       │       │                 │
                               └───────────┴───────┴───────┴─────────────────┘
                     findings, failed tests, requested changes and merge conflicts go back to Dev

any station ──► Cancelled (terminal)
```

- The PM pulls the next ticket from Backlog, writes the spec and acceptance criteria, and picks the route per ticket
  (`ticket_route`): the stations the ticket will pass through, starting at the one it is in — a backend-only fix can
  skip Design, and the Security review runs only when the task needs it. Stations left out are bypassed; later MCP
  moves follow the route, and moving back to Dev with findings consumes it.
- Test, Review or Security review failing sends the ticket back to Dev with the findings attached. At most 3 rounds
  per ticket, then the PM re-plans or escalates.
- An agent that finds a ticket already implemented or no longer relevant moves it to Cancelled, which is terminal.
- Tester, reviewer and security reviewer are separate seats from the backend and frontend. Nobody grades their own work.
- Awaiting approval is the only human step (section 10): the user reads the agents' reports (job results and the
  activity log on the ticket) and gives the green light, which moves it to Merge.

### Overlapping tickets

Several tickets are on the train at once, each seat on a different ticket. Each seat's queue is ordered:

1. resumed (parked) jobs
2. rework on tickets already in flight
3. new tickets

Finish what is started before starting something new.

### PM

The PM is never one long chat. It gets two kinds of short turns, each a fresh session:

- **Board turn:** one-line summary per ticket, decides what to pull next.
- **Ticket turn:** one event on one ticket (job done, question, failure), with that ticket's full state from the DB.

So the PM never holds two tickets' details in one context, and a restart loses nothing.

### Questions between agents

1. A worker calls `task_ask(question)` over MCP, gets "asked, end your turn" back, and stops. The job is **parked**.
2. The PM answers from the spec, the ticket's decisions log, memory and knowledge. If it needs another role, it sends
   a short consult job to that seat and relays the answer.
3. The parked job resumes in its own saved session (section 6).
4. Every answer is written to the ticket's decisions log, so later agents see it.

### Escalation to the user (the only cases)

- a missing secret or missing access
- the ticket's budget has run out
- requirements that contradict each other
- a destructive or irreversible action
- no progress after N events (stuck detection)

Everything else the PM decides and logs.

### Limits

- budget per ticket (tokens and wall-clock)
- the squad itself caps parallel work
- pause new jobs when a harness's usage window runs low; runners report usage per job

## 6. Session isolation

A seat is not a session. A session belongs to exactly one job: one ticket, one station, one round
(`#12/dev/r2`).

1. **New container, new working copy, new CLI session per job.** All destroyed when the job ends.
2. **Empty home folder per job.** The CLIs keep history, auto-memory and settings in the home folder, which would leak
   one ticket into the next. Only the login is mounted, read-only. CLI auto-memory is off or points at a throwaway
   folder.
3. **Rework is a new session.** Dev round 2 starts from the handoff packet plus findings, never from the round-1 chat.
4. **MCP access is scoped to the job.** Each job gets its own token. `task_*` tools only see that job's ticket.
5. **Parking:** a job that asks a question frees its seat. Its working copy and CLI session file are saved under the
   job id and restored into a fresh container when the answer arrives. The saved session only ever held that ticket.
6. **Memory is the intended shared channel.** Harness Memory and Knowledge are shared project knowledge. Notes are
   tagged with the ticket they came from.

## 7. Handoff packet

What one station passes to the next, stored in the DB, never in a chat:

- ticket: title, description, spec, acceptance criteria
- decisions log (question, answer, who answered, why)
- branch name and head commit
- previous station's result: summary, files touched, test results, findings with file:line
- round number and remaining budget
- links to memory notes and knowledge docs used

## 8. Runners

The runner connects out to the daemon (works through NAT, no inbound ports) and advertises:

- installed CLIs and versions
- which are logged in or have keys
- labels (`os=linux`, `gpu`, `gemini-login`, …)
- how many seat slots it offers

Isolation level is the runner owner's choice: container per job (default), VM, or plain process for trusted
single-user setups. An SSH runner, run from the daemon side, is the zero-install alternative using the same contract.

### Contract

```
job.start(job_id, ticket, role, harness, model, repo, base_ref, branch, env_refs, limits)
  → stream of events: progress | tool | message | usage | ask | done(branch, head, summary) | error
job.cancel(job_id)
job.park(job_id) / job.resume(job_id, answer)
```

### Protocol version

- Every runner connection starts with a handshake: the runner sends its protocol version, its own version and what it
  can run. The daemon accepts a stated range of protocol versions.
- A runner outside that range is refused with a clear message naming both versions and what to update, never left
  half working.
- Changes to the protocol are additive within a major protocol version. A breaking change raises it, and the daemon
  keeps accepting the previous one for at least one release.

The runner translates each CLI's headless output into this event format. Parsers for Claude Code, Codex and OpenCode
can move out of Harness Desktop into a shared crate (Desktop launches all agents through one seam today,
`ExecSpec` → `Spawner` in `business/src/process/mod.rs`). The kanban does not depend on Harness Desktop and is
never started from it.

Per-CLI headless details (output format flags, session resume, workspace trust) must be checked against each CLI's
current version before building that adapter.

### Supported CLIs

Every CLI below runs in a container. Commands and flags come from each vendor's docs and must be confirmed against
the current version (section 16).

| CLI | Login inside the container | Headless run | Terms |
|---|---|---|---|
| Claude Code | `CLAUDE_CODE_OAUTH_TOKEN` from `claude setup-token`, or `ANTHROPIC_API_KEY` | `claude -p … --output-format stream-json` | Subscription only inside `claude`, for the subscriber's own work. Team or product use: API key, Bedrock or Vertex. |
| Codex | `codex login --device-auth` (beta), a copied `~/.codex/auth.json`, or an API key | `codex exec --json …` | Whether a ChatGPT plan may run unattended is not settled. An API key is safe. |
| Gemini CLI | `GEMINI_API_KEY`, or a Google login inside Gemini CLI itself | `gemini -p … --output-format stream-json` | Subscription only inside Gemini CLI, never in OpenCode or other tools. |
| Mistral Vibe | `MISTRAL_API_KEY` | `vibe -p … --output streaming` | API key, no restriction. |
| OpenCode | provider API keys | `opencode run …` | API keys only, never another vendor's subscription login. |

Mistral Vibe notes: `--max-turns`, `--max-price`, `--max-tokens` and `--time-limit` map onto the ticket budget.
`--output-dir` writes `export.json` and the session log, useful for the handoff packet and for parking. Tool calls
are denied without `--auto-approve`. Docker also offers a Vibe sandbox kit (`sbx`) that keeps the key on the host
behind a proxy, a model for a stronger isolation mode.

### Subscription rule

- A subscription login is only ever used by its own vendor's CLI. The daemon never calls a model API with it.
- A subscription login only lives on a runner owned by that subscriber, for that person's own board.
- Anything shared by a team, or offered to others, runs on API keys (or Bedrock / Vertex).

### Images, repos and git access

**Image vs container.** The image is pulled once and updated when its pinned version changes. It holds only the CLIs
and the project's toolchain, **never repositories or credentials**, so one image serves any number of repos. A
container is created from the image per job and destroyed after it.

- the image comes from the repo's `devcontainer.json` if it has one, otherwise from the project config
- the tester can start the services the project config lists (compose file)
- dependency caches (`node_modules`, `~/.cargo`, …) can live in a shared volume on the runner, keyed by lockfile

**The runner fetches, not the agent.** On the host, outside the container:

1. The runner keeps a cached copy of each repo. A new repo is cloned once, on its first job. Before every later job
   the runner only runs `git fetch`.
2. It makes a clean working copy on the job's branch (`kanban/12-login-form`).
3. It mounts that copy into the container as `/work`.

The agent gets ready code and needs no git credentials to read.

**The runner pushes, not the agent.**

1. The agent only commits locally in `/work` and ends the job with `done`.
2. The runner checks the commits are on the job's own branch only, then pushes with its own token.
3. The agent never sees a push token, so it cannot push to `main`, force-push, or touch another repo.

A git credential helper inside the container that hands out short-lived tokens is the alternative. It gives the
agent more freedom and more risk, so it is not the default.

**Where the runner's git access comes from.** A secret provider reference in the project config (`git: …`), never a
value. Each forge's narrowest mechanism:

| Forge | Best option | Scope |
|---|---|---|
| GitHub | GitHub App | one-hour token, one repo, contents only |
| GitLab | project access token or deploy key | one project |
| Forgejo / Codeberg / Gitea | SSH deploy key with write, or a repo-scoped token | one repo |
| Plain git | SSH deploy key | one repo |

- **Branch protection on the forge:** the bot account cannot push to `main`. Only the daemon merges, through the
  forge API, after approval.
- **Read-only seats** (designer, reviewer) get the working copy and nothing is pushed for them.
- **Private submodules and package registries** (npm, cargo, …) use the same reference mechanism and are injected
  for the job only.

## 9. Secrets

Secret values never go through MCP: whatever reaches an agent through a tool ends up in its context and the model
vendor's logs. MCP carries names and requests only.

### References, not values

```yaml
env:
  backend:
    DATABASE_URL:  op://Dev/app-db/url                  # 1Password
  tester:
    STRIPE_KEY:    vault://kv/test/stripe#key           # Vault / OpenBao
    ADMIN_PASS:    dotenv://.env.test#ADMIN_PASS        # encrypted .env (sops/age)
git: forge-app://codeberg.org/me/app                    # short-lived, repo-scoped
```

### Providers

A provider is a small executable speaking JSON on stdin/stdout:

- `resolve(refs) → values` (required)
- `describe(refs) → exists / type`, never a value
- `lease` / `revoke` (optional, for short-lived credentials)

Bundled first: environment variables, encrypted `.env` (sops/age), OS keyring, forge app tokens. Then 1Password,
Doppler, Vault/OpenBao, Bitwarden Secrets Manager, AWS/GCP/Azure secret managers. Anyone can add one without touching
the daemon.

### Flow

- The runner resolves only the references for that job's seat, using its own provider access. The daemon stores
  references only.
- Values go in as environment variables or files on a memory-only folder (tmpfs). Git gets a credential helper backed
  by the same provider.
- The runner masks known values in everything it streams back.
- Leases are revoked when the job ends.
- Every resolve is recorded: job, seat, reference name, time.

### What each seat gets

| Seat | Gets |
|---|---|
| PM | the board only |
| Designer, Reviewer | read-only repo access |
| Backend / Frontend | commit on their own branch (the runner pushes it) + dev env set |
| Tester | test env set, test credentials, the services it needs |
| Daemon (not an agent) | merge rights |

### MCP side

- `secret_list`: names and which seat gets each, no values
- `secret_request(name, why)`: becomes a "missing secret" escalation to the user

### Accepted limit

An agent can read anything in its container and could print it into its conversation. Masking cannot undo that.
The protection is scope: only what the seat needs, test credentials never production, short-lived leases where
possible.

## 10. Forges and approval

### Adapters

| Adapter | Covers |
|---|---|
| GitHub | github.com, GitHub Enterprise |
| GitLab | gitlab.com, self-hosted |
| Gitea API | Forgejo, Codeberg, Gitea |
| Bitbucket, Azure DevOps | later, same interface |
| Plain git | no forge: approve on the board, the daemon merges and pushes |

Interface: `open_pr`, `update_pr`, `review_state(pr, head_sha)`, `comments(pr)`, `checks(pr)`, `merge(pr, method)`,
`verify_webhook`.

### Approval

1. The PR is opened on the repo's own forge by a bot account or app, with the PM's report: what was done, decisions,
   test results, cost.
2. The user reviews and approves there.
3. The daemon sees it by webhook or polling.
4. It counts only if it comes from a configured reviewer (never the bot) and is on the current head commit. A later
   push clears it.
5. "Request changes": the user's PR comments become findings, the ticket goes back to Dev, then Test and Review again.
6. Merge: rebase on the latest base, run the tests again, merge through the forge API respecting branch protection and
   required checks (using the forge's auto-merge or merge queue where it has one). One merge at a time. A conflict or
   red test sends the ticket back to Dev.

Agents never hold merge rights. The board mirrors PR state and links straight to the PR.

## 11. Board app: look and settings

### Look

- **Light and dark mode**, plus "follow the system". Switch in Settings → Appearance, remembered per user.
- All colours, spacing and motion come from design tokens, never values hard-coded in components, so both themes
  stay consistent and match the Harness family look.
- Modern and clear: quiet surfaces, one accent colour, plenty of space, nothing shown before its value is known.
- **Board:** columns group the stations that share a team (Spec = spec + design, Development = dev, Review = review +
  security review) and name the roles that work the column in its header. A card shows the title, the seat working on it, the round, a live state dot, the
  budget used and a link to the PR once there is one.
- **Ticket detail:** timeline of events, spec and acceptance criteria, decisions log, questions and answers, handoff
  packets, files and commits, test results, cost.
- Live everywhere: updates arrive by events, there is no Refresh button.
- Keyboard navigation and a layout that works from a laptop screen to a wide monitor.
- Drag-and-drop: a card dropped on a column moves the ticket to that column (on a card of a grouped column, to that
  card's station) — the same unchecked move the ticket page's Move control makes.

### Settings

| Page | What the user manages |
|---|---|
| **Squad** | Roles and seats. For each role: who does it (harness, model, runner labels), what it is responsible for (a plain description the PM reads when routing, e.g. "designer: UI and UX spec, no code"), which stations it serves, its budget, which env sets and repo rights it gets (read-only or commits). People: approvers per repo (forge usernames) and who receives escalations. |
| **MCP servers** | The MCP servers the squad can use. For each: how it runs (a command inside the job image, or a remote HTTP address), credentials as secret references, on or off, health. Per role: which servers attach (e.g. a design tool for the designer, a browser for the tester). Harness Memory, Knowledge and Code attach to every role by default. Agents cannot add or change MCP servers themselves. |
| **Runners** | Enrolled runners, their labels, the CLIs and logins they report, slots in use. Enroll with a one-time code, revoke at any time. |
| **Projects** | Repos, forge, base branch, image or `devcontainer.json`, build and test commands, compose services, env sets. |
| **Secrets** | Secret providers and the references each project uses. Names only, never values. |
| **Data** | Where the board, team memory and team knowledge are stored (section 12), retention, export. |
| **Appearance** | Light, dark or system. |

## 12. Data: where everything is stored

### Three stores

| Data | Owned by | Single user (default) | Team |
|---|---|---|---|
| Board: tickets, jobs, events, handoff packets, decisions, activity log | kanban daemon | SQLite next to the daemon | PostgreSQL, MongoDB / DocumentDB or libSQL |
| Team memory: notes, scripts | Harness Memory | SQLite on each machine | its team database (PostgreSQL, MongoDB, DocumentDB, libSQL) |
| Team knowledge: documents | Harness Knowledge | SQLite on each machine | its team database (PostgreSQL, MongoDB, libSQL) |

- **One database server, separate databases or schemas.** The goal "everything in one database" means one server
  for the team. Each product keeps its own schema and migrations, and the kanban never writes into memory's or
  knowledge's tables directly. It talks to them through their MCP tools and stores links by id.
- **Jobs reach the same team stores.** Each job container gets the Harness Memory and Knowledge MCP servers pointed
  at the team database, with a job-scoped credential from a secret provider. So a worker recalls what the team knows,
  and what it saves is shared.
- Settings → Data shows each store's location and whether it is reachable. Changing a location is the user's
  action, never an agent's.

### Tracking what was done, and where

Every step is written to an **append-only activity log** in the board database:

- what: ticket, station, round, summary of the result
- who: seat, harness, model, CLI version
- where: runner (machine), repo, branch, commits, files touched, PR
- cost: tokens, money, duration
- which secret references were resolved (names only), which memory notes and knowledge docs were used or saved
- people: approvals and merges, with who and on which commit

Views on top of it:

- **Ticket timeline:** the whole story of one ticket.
- **Activity:** a feed filterable by repo, runner, seat, person and date, paginated on the server so it scales to
  thousands of entries.
- **By repo:** tickets → PRs → commits. **By runner:** jobs it ran and what they cost.

Links go both ways:

- Commits carry trailers `Kanban-Ticket: #12` and `Kanban-Job: #12/dev/r2`, so `git log` leads back to the board.
- The PR description links the ticket. Memory notes saved during a job are tagged with the ticket.

Retention and export (JSON, CSV) are set in Settings → Data. Masked job transcripts are optional, with their own
retention.

## 13. MCP tools

| Tool | Who | Does |
|---|---|---|
| `board_list`, `ticket_get` | PM | read the board and one ticket |
| `ticket_spec`, `ticket_route` | PM | write spec and acceptance, set the route (the stations the ticket passes through) |
| `job_dispatch` | PM | queue a job on a seat; returns at once |
| `task_get` | worker | its own ticket's handoff packet |
| `task_update`, `task_done` | worker | progress, result |
| `task_ask` | worker | ask a question, then end the turn |
| `task_answer` | PM | answer a question |
| `secret_list`, `secret_request` | all | names only, request a missing one |

All tool calls return immediately. Nothing blocks on a long job.

## 14. CI and release

Same pipeline as the other Harness family repos (harness-useful-memory, harness-useful-knowledge, harness-useful-code). It is not a native
app: there is no Tauri bundle, and nothing is started from Harness Desktop. Users install binaries or pull images.

### What gets built

| Artifact | What it is |
|---|---|
| `harness-useful-kanban` | the daemon binary, with the web board built in |
| `harness-useful-runner` | the runner binary |
| `ghcr.io/…/harness-useful-kanban` | daemon image (linux/amd64, linux/arm64) |
| `ghcr.io/…/harness-useful-runner` | runner image |
| `ghcr.io/…/harness-useful-cli-<name>` | job images with one pinned CLI each (claude, codex, gemini, vibe, opencode) |

Repo layout: a Rust workspace (daemon, runner, shared crates for the event format and CLI parsers) with a pinned
`rust-toolchain.toml`, `rustfmt.toml` and `deny.toml`, and the web board in TypeScript built with bun and embedded into
the daemon binary.

### One repo for daemon and runner

`harness-useful-kanban` and `harness-useful-runner` live in this one repo and are released together with the same
version:

- the protocol still changes often, and a change to both sides is one pull request
- the event format and CLI parsers are shared crates in one workspace, not a published library
- the end-to-end CI test runs a daemon and a runner built from the same commit
- `harness-useful-kanban X.Y.Z` and `harness-useful-runner X.Y.Z` from one release always work together

Kept ready for a split:

- the runner never imports daemon code and the daemon never imports runner code. They share only the protocol crates.
- the protocol version handshake (section 8) already handles a daemon and a runner of different versions

The runner moves to its own repo (`harness-useful-runner`) when something other than the kanban uses it, when it needs
its own release pace, or when people install it independently of the daemon.

### CI (`ci.yml`)

On every push to `main` and every pull request. Concurrency cancels older runs of the same ref, default permissions
are read-only, every action is pinned by commit SHA.

| Job | Checks |
|---|---|
| Rust (ubuntu, macOS, Windows) | `cargo fmt --check`, `cargo clippy -D warnings`, `cargo nextest run`, doc tests, release build, `--version` smoke test of both binaries |
| Web board | install with the frozen lockfile, lint, type check, unit tests, build |
| Team backends | the store tests against real PostgreSQL, libSQL and MongoDB services pinned by digest. Tests are named `team_*` and skip when their URL variable is unset, the same convention as harness-useful-memory and harness-useful-knowledge |
| Containers | build the daemon, runner and CLI images without pushing, then an end-to-end smoke test: the daemon starts, a runner enrolls, one ticket goes through the stations with a fake CLI. No real model calls in CI |
| Dependency audit | `cargo deny`, the bun audit |
| Scripts | `shellcheck` on `install.sh`, parse `install.ps1`, `actionlint` on the workflows |

### Release (`release.yml`)

Runs after CI succeeds on a push to `main`, or by hand on `main`. One release at a time, never cancelled half way.

1. **Version:** semantic-release reads the Conventional Commits since the last tag. `fix:` → patch, `feat:` → minor,
   `feat!:` or a `BREAKING CHANGE:` footer → major, other types do not release. It bumps `Cargo.toml`, `Cargo.lock`
   and `package.json`, updates `CHANGELOG.md`, pushes `chore(release): X.Y.Z [skip ci]` and the `vX.Y.Z` tag, and
   creates a **draft** release.
2. **Build binaries** from exactly the release commit, read-only permissions and no build cache (a cache written by
   another run could poison a release binary). Four targets for both binaries: `x86_64-unknown-linux-gnu`,
   `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-pc-windows-msvc`. A release flag makes them report the
   plain version, other builds report `-dev`.
3. **Build images** the same way, read-only, exported as OCI archives and handed over as workflow artifacts. The build
   jobs never get a token that can write.
4. **Publish** (runs no build code): check it received exactly the expected set, write `checksums.txt`, attest build
   provenance for every binary and image, upload the binaries to the draft, push the images to ghcr.io by digest
   (tags `X.Y.Z` and `latest`), check the draft against `checksums.txt`, then publish the release as latest.

`install.sh` and `install.ps1` install nothing without a SHA-256 match against `checksums.txt`.

### CLI images

- Each CLI image pins its CLI version. A scheduled workflow opens a pull request when a CLI has a new version, so CI
  runs the smoke test before anything changes. No floating `latest` CLI inside an image.
- Projects with a `devcontainer.json` build their own job image from it on the runner, the CLI images are the
  fallback.
- The CLI images follow the CLIs' release pace, not the kanban's. They start in this repo and move to their own repo
  (`harness-useful-cli-images`) once version bumps crowd the kanban's history. A new CLI version never requires a
  kanban release.

### Running it

- `install.sh` / `install.ps1` → `harness-useful-kanban` and `harness-useful-runner` binaries.
- or `docker run ghcr.io/…/harness-useful-kanban`.
- The repo ships a compose example: daemon, one local runner and PostgreSQL, for a single-command team setup.

## 15. Build order

| Step | Delivers |
|---|---|
| v0 | Daemon with SQLite, board (web + MCP) with light and dark mode, tickets, activity log, plain-git forge, local process runner, one seat per role, no isolation. Proves the station flow end to end on one machine. |
| v1 | Container runner with per-job home folders, handoff packets, rework loop with round caps, PM board and ticket turns, Settings: Squad, MCP servers, Projects. |
| v2 | Runners that connect out from other machines, runner labels, parking and resume, secret providers (env, sops `.env`, keyring). |
| v3 | Forge adapters (GitHub, Gitea/Forgejo, GitLab), approval by PR review, merge queue, webhooks with polling fallback. |
| v4 | More secret providers, team database backends, multi-user sign-in. |

The first coding pass of v0 is planned in [plan-v0-walking-skeleton.md](plan-v0-walking-skeleton.md), the second in
[plan-v0-mcp-server.md](plan-v0-mcp-server.md), the third in [plan-v0-squad-jobs.md](plan-v0-squad-jobs.md), the fourth in
[plan-v0-local-runner.md](plan-v0-local-runner.md). Work a pass left out of scope is tracked in [backlog.md](backlog.md).

## 16. Open items

- Per-CLI headless checks: output format, session resume after parking, workspace trust prompts, how each CLI's
  auto-memory is turned off.
- Gemini: Google's terms forbid using Gemini subscription logins in third-party tools. The designer seat runs Gemini
  CLI itself, or uses an API key. Gemini CLI is being replaced by Antigravity CLI for some account tiers; check before
  building that adapter.
- Usage of consumer subscriptions in unattended runs: each vendor's usage terms and limits apply per seat.
- Claude Code: reports disagree on whether `claude -p` with a subscription token runs or fails with "Credit balance
  is too low". One report says the token did not refresh on a headless machine (401). Confirm the wording of
  Anthropic's legal and compliance page.
- Codex: whether OpenAI's terms allow a ChatGPT plan in unattended runs. `codex exec --json` and a copied `auth.json`
  inside a container are untested.
- Mistral Vibe: the session resume flag, and whether tool calls are auto-approved by default in headless mode.
- A smoke test per CLI (one container each, headless run, streamed output, resume) before building each adapter.
- Name and placement in the Harness family: own repo and own release (section 14), no Harness Desktop dependency.
