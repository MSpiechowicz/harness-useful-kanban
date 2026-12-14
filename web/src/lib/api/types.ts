/** Hand-written types for the daemon's JSON API (snake_case, as on the wire). */

export const STATION_IDS = [
  'backlog',
  'spec',
  'design',
  'dev',
  'test',
  'review',
  'security_review',
  'awaiting_approval',
  'merge',
  'done',
  'cancelled',
] as const;

export type StationId = (typeof STATION_IDS)[number];

export type ThemePref = 'system' | 'light' | 'dark';

/** How the board is drawn: the classic columns, or a HUD view. */
export type BoardView = 'classic' | 'reactor';

export const BOARD_VIEWS: readonly BoardView[] = ['classic', 'reactor'];

export type Role =
  | 'pm'
  | 'scout'
  | 'planner'
  | 'designer'
  | 'backend'
  | 'frontend'
  | 'tester'
  | 'reviewer'
  | 'security_reviewer';

export type Effort = 'low' | 'medium' | 'high' | 'xhigh' | 'max';

export type RuntimeKind = 'process' | 'docker';

export type Harness = 'claude' | 'codex' | 'gemini' | 'vibe' | 'opencode';

export type JobState = 'queued' | 'running' | 'parked' | 'done' | 'failed' | 'cancelled';

/** One MCP server a role's agent gets; the shape the CLIs' `--mcp-config` expects inside `mcpServers`. */
export type McpServer =
  | { type: 'stdio'; command: string; args?: string[]; env?: Record<string, string> }
  | { type: 'http'; url: string };

/**
 * What a role's agent may do and is asked to do, beyond the harness's safe defaults. Empty fields mean the defaults
 * apply. Set per role on the daemon's board side (`[squad.<role>.agent]` in the config file for now).
 */
export interface AgentConfig {
  /** The permission mode of the roles that write code; the read-only roles always run non-editing. */
  permission_mode: string | null;
  /** Extra tools a writing role's agent may use unasked, on top of the adapter's git allowlist. */
  allowed_tools: string[];
  /** Tools the agent may not use at all, on top of the adapter's defaults. */
  disallowed_tools: string[];
  /** Load the repository's CLAUDE.md into the agent's prompt (as prompt text, never as settings). */
  claude_md: boolean;
  /** An extra instruction for the role, appended to the role prompt. */
  prompt: string | null;
  /** The MCP servers the role's agent gets, by name; the job loads exactly these (`--strict-mcp-config`). */
  mcp_servers: Record<string, McpServer>;
}

/** One unit of work a role's seat does on a ticket. Times are RFC 3339 strings, like the rest of the API. */
export interface Job {
  id: number;
  /** For example `#12/dev/r1`; a re-dispatch in the same round adds the attempt (`#12/dev/r1.2`). */
  key: string;
  ticket_id: number;
  /** The station at dispatch time. A PM turn can start at any nonterminal station. */
  station: StationId;
  role: Role;
  round: number;
  attempt: number;
  seat: string | null;
  harness: string;
  model: string | null;
  /** How hard the model thinks, as its role chose when the job was queued. */
  effort: Effort | null;
  runtime: RuntimeKind;
  /** The container image of a `docker` job. */
  image: string | null;
  /** What the job's agent may do and is asked to do; copied from the role when the job was queued. */
  agent: AgentConfig;
  state: JobState;
  result: string | null;
  trigger?: 'intake' | 'review' | 'question' | 'escalation';
  subject?: number;
  verdict?: 'pass' | 'changes';
  /** The git branch the job works on; set when a runner takes it. */
  branch: string | null;
  /** The commit the branch pointed at when the job finished as `done`. */
  head: string | null;
  created_at: string;
  started_at: string | null;
  finished_at: string | null;
  updated_at: string;
  /** Why a queued job still waits; only a queued job carries it. */
  waiting?: WaitingReason;
}

/** Why a queued job has not started. `message` is written by the daemon and is the full text to show. */
export type WaitingReason = { message: string } & (
  | { kind: 'no_runner' }
  | { kind: 'no_harness'; harness: string }
  | { kind: 'no_runtime'; runtime: RuntimeKind }
  | { kind: 'no_labels'; labels: string[] }
  | { kind: 'seats_busy'; role: Role; seats: number }
  | { kind: 'slots_full' }
  | { kind: 'in_queue' }
);

/** A queued job and the reason it waits, as `GET /api/queue` lists it. */
export interface WaitingJob {
  job_id: number;
  ticket_id: number;
  reason: WaitingReason;
}

/** Every queued job with its reason, in queue order. */
export interface QueueStatus {
  waiting: WaitingJob[];
}

/** What a card shows of the newest job at the ticket's station. */
export interface JobBadge {
  id: number;
  key: string;
  role: Role;
  seat: string | null;
  state: JobState;
}

export interface JobPage {
  items: Job[];
  next_before: number | null;
}

export interface TicketSummary {
  id: number;
  title: string;
  station: StationId;
  round: number;
  updated_at: string;
  job: JobBadge | null;
  /** The id of the project the ticket belongs to; null for a ticket from before projects. */
  project: number | null;
  /** The ticket's pull request on a forge, once one is open (design 10); the card links it. */
  pr?: { number: number; url: string } | null;
}

export interface Ticket extends TicketSummary {
  description: string;
  /** The PM's route: the stations the ticket will pass through; empty means the full train. */
  route: StationId[];
  /** The PM's spec of the ticket; empty until written with `ticket_spec`. */
  spec: string;
  /** The acceptance criteria; empty until the PM writes them. */
  acceptance: string;
  created_at: string;
}

export interface Activity {
  id: number;
  at: string;
  ticket_id: number | null;
  kind: string;
  actor: string;
  station: StationId | null;
  round: number | null;
  summary: string;
  data: Record<string, unknown>;
}

export interface ActivityPage {
  items: Activity[];
  next_before: number | null;
}

export interface BoardStation {
  id: StationId;
  label: string;
  tickets: TicketSummary[];
}

export interface BoardSnapshot {
  stations: BoardStation[];
  cursor: number;
}

/** The icon and colour a column is drawn with; the allowlists live in `$lib/columnStyle` (and mirror the daemon's). */
export interface ColumnStyle {
  icon: string;
  color: string;
}

/** A board user (multi-user sign-in): the username only, never a password hash. */
export interface User {
  id: number;
  username: string;
  created_at: string;
}

/** `GET /api/session`: who the current session belongs to; `user` is null for a token session. */
export interface SessionInfo {
  user: User | null;
}

/** The `POST /api/session` body: the daemon token, or a username and password. */
export type SignInBody = { token: string } | { username: string; password: string };

/** `GET /api/preferences`: the theme and the per-column overrides (only columns the user changed are present). */
export interface Preferences {
  theme: ThemePref;
  /** Absent from a daemon older than the view switch: read as classic. */
  board_view?: BoardView;
  columns: Record<string, ColumnStyle>;
}

/** The `PUT /api/preferences` body: `columns` left out keeps the stored ones, present replaces the whole map. */
export interface PreferencesUpdate {
  theme?: ThemePref;
  board_view?: BoardView;
  columns?: Record<string, ColumnStyle>;
}

/** An uploaded image: `url` is where the daemon serves it (`/api/attachments/<id>`). */
export interface Attachment {
  id: number;
  url: string;
  content_type: string;
  size: number;
}

/** One comment on a ticket. `actor` is `user`, `autopilot`, `mcp` or `job#<id>`; `job_id` is set for the latter. */
export interface Comment {
  kind?: 'comment' | 'pm_note' | 'report';
  id: number;
  ticket_id: number;
  at: string;
  actor: string;
  job_id: number | null;
  /** Markdown. */
  body: string;
}

/** Comments oldest first; `next_after` is the id to ask `after` with for the next page, null on the last. */
export interface CommentPage {
  items: Comment[];
  next_after: number | null;
}

/** What bounds a role's jobs: wall-clock timeout, optionally a cost budget in USD. */
export interface Limits {
  timeout_secs: number;
  max_cost_usd?: number;
}

/** A seat of a role and the job running on it, if any. */
export interface SeatStatus {
  id: string;
  job: Job | null;
}

/** One role as `GET /api/squad` reports it: what it runs on, its seats and how many jobs wait for it. */
export interface RoleStatus {
  role: Role;
  /** The stations the role works; empty for the pm. */
  stations: StationId[];
  harness: Harness;
  model: string | null;
  effort: Effort | null;
  runtime: RuntimeKind;
  /** The container image of a `docker` role; null for `process`. */
  image: string | null;
  agent: AgentConfig;
  /** Runner labels this role's jobs need. */
  requires: string[];
  limits: Limits;
  /** Secret references the role's jobs get, as environment variable name to reference (never values). Omitted on the wire when there are none. */
  env?: Record<string, string>;
  seats: SeatStatus[];
  /** Jobs of this role waiting in the queue. */
  queued: number;
}

export interface SquadStatus {
  roles: RoleStatus[];
}

/** The wire shape of one role in a `PUT /api/squad` body: `{"kind": "process"}` or `{"kind": "docker", "image": …}`. */
export type RuntimePayload = { kind: 'process' } | { kind: 'docker'; image: string };

/** One role of the `PUT /api/squad` body. The daemon fills what is left out with the defaults. */
export interface RolePayload {
  harness: Harness;
  model: string | null;
  effort: Effort | null;
  runtime: RuntimePayload;
  agent: AgentConfig;
  seats: number;
  requires: string[];
  limits: { timeout_secs: number; max_cost_usd?: number };
  env: Record<string, string>;
}

/** The `PUT /api/squad` body: the whole squad, keyed by role. */
export type SquadPayload = Record<Role, RolePayload>;

/** `GET /api/projects` (and `/api/project`, the default one): a project as the daemon runs with it. */
export interface ProjectInfo {
  id: number;
  /** The project's name, unique on the board. */
  name: string;
  /** True for an API-forge project with no local repository: the runner clones it. */
  clone: boolean;
  repo: string | null;
  base_ref: string;
  remote: string;
  base_branch: string;
  /** The declared secret references, names only. */
  secrets: string[];
  /** The forge approval goes through: `plain`, `github`, `gitea` or `gitlab`. */
  forge: string;
  /** The API forge's `owner/repo`, when the forge is not `plain`. */
  slug?: string;
  /** The forge token's secret reference; the value never leaves the daemon. */
  token?: string;
  /** The forge API base (GitHub Enterprise, a self-hosted Gitea or GitLab). */
  api?: string;
  /** The logins whose PR review approves a ticket; empty means any reviewer but the bot. */
  reviewers?: string[];
  solo_approval?: boolean;
  /** The webhook secret's reference, when the `/webhooks/<forge>` endpoint is configured. */
  webhook_secret?: string;
  config_file: string | null;
}

/**
 * The `POST /api/projects` and `PUT /api/projects/{id}` body: the whole project, flat like the config file's `[project]` table. Keys left out get their
 * defaults, so the PUT replaces the whole project; the forge keys (`slug`, `token`, `api`, `reviewers`,
 * `webhook_secret`) are only sent for an API forge.
 */
export interface ProjectPayload {
  name?: string;
  repo?: string | null;
  base_ref?: string;
  remote?: string;
  base_branch?: string;
  secrets?: string[];
  forge?: string;
  slug?: string;
  token?: string;
  api?: string;
  reviewers?: string[];
  solo_approval?: boolean;
  webhook_secret?: string;
}

/** `POST /api/projects/detect`: what the daemon read from a local git checkout, to fill a new project's form with. */
export interface DetectedProject {
  name: string;
  repo: string;
  remote: string;
  base_branch: string;
  base_ref: string;
  /** `plain`, `github`, `gitlab` or `gitea`, from the remote's URL. */
  forge: string;
  /** The API forge's `owner/repo`, when the remote is on one. */
  slug?: string;
  /** The forge API base, when it is not the forge's default. */
  api?: string;
  /** A secret reference to suggest (`env://GITHUB_TOKEN`), never a token. */
  token?: string;
}

/** One sub-folder in a `FolderListing`. */
export interface FolderEntry {
  name: string;
  /** The absolute path. */
  path: string;
  /** Whether it holds a `.git`: a checkout a project can point at. */
  git: boolean;
}

/** `POST /api/projects/folders`: the sub-folders of one folder on the daemon's machine (hidden ones left out, sorted). */
export interface FolderListing {
  path: string;
  /** The folder above; absent at the root. */
  parent?: string;
  /** Whether `path` itself is a git checkout. */
  git: boolean;
  entries: FolderEntry[];
  /** True when the folder had more sub-folders than the list holds. */
  truncated: boolean;
}

/** `GET /api/data`: where the daemon keeps its files, and the activity retention. */
export interface DataInfo {
  data_dir: string;
  /** The database: its file path when local, the redacted URL when a libSQL team database. */
  database: string;
  /** The kind of database: `local` (the SQLite file) or `libsql` (a remote team database). */
  database_kind: string;
  /** Whether the database answered a `SELECT 1` when the page loaded. */
  database_reachable: boolean;
  token_file: string;
  config_file: string | null;
  /** How many days of activity are kept; null keeps the log forever. */
  retention_days: number | null;
}

/** The body of `PUT /api/data`: the activity retention in days; null keeps the log forever. */
export interface DataUpdate {
  retention_days: number | null;
}

/** The payload of one SSE event: the new activity row and the ticket it changed. */
export interface StreamEvent {
  activity: Activity;
  ticket: TicketSummary | null;
}

/** What a job's agent did, as the runner sent it. */
export type JobEventData =
  | { type: 'progress'; text: string }
  | { type: 'tool'; name: string; detail: string }
  | { type: 'message'; text: string }
  | {
      type: 'usage';
      input_tokens: number;
      output_tokens: number;
      cost_usd?: number;
      turns?: number;
      duration_ms?: number;
    }
  | { type: 'ask'; question: string };

export interface JobEventRow {
  id: number;
  job_id: number;
  at: string;
  kind: JobEventData['type'];
  data: JobEventData;
}

export interface JobEventPage {
  items: JobEventRow[];
  next_after: number | null;
}

/** The payload of a `job.event` SSE event: the stored row and the ticket its job works on. */
export interface JobEventNotice extends JobEventRow {
  ticket_id: number;
}

/** Event names the daemon sends with an id; `resync` and the id-less `job.event` and `runners.changed` are handled separately. */
export const ACTIVITY_KINDS = [
  'ticket.created',
  'ticket.moved',
  'ticket.spec',
  'ticket.routed',
  'task.answered',
  'comment.created',
  'job.queued',
  'job.started',
  'job.parked',
  'job.resumed',
  'job.done',
  'job.failed',
  'job.cancelled',
  'secret.requested',
  'squad.updated',
  'forge.pr_opened',
  'forge.pr_failed',
  'forge.merged',
  'forge.merge_failed',
  'forge.changes_requested',
] as const;

export interface ApiErrorBody {
  error: string;
  message: string;
}

export interface PrStatus {
  head: string;
  state: 'passed' | 'failed' | 'pending' | 'none';
  failures: { name: string; job: number | null }[];
}

export type PrAction =
  | { action: 'approve'; head: string }
  | { action: 'retry'; head: string; job: number }
  | { action: 'fix'; head: string; details: string };
