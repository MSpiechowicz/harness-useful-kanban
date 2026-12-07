/** Hand-written types for the daemon's JSON API (snake_case, as on the wire). */

export const STATION_IDS = [
  'backlog',
  'spec',
  'design',
  'dev',
  'test',
  'review',
  'awaiting_approval',
  'merge',
  'done',
] as const;

export type StationId = (typeof STATION_IDS)[number];

export type ThemePref = 'system' | 'light' | 'dark';

export type Role = 'pm' | 'designer' | 'developer' | 'tester' | 'reviewer';

export type JobState = 'queued' | 'running' | 'parked' | 'done' | 'failed' | 'cancelled';

/** One unit of work a role's seat does on a ticket. Times are RFC 3339 strings, like the rest of the API. */
export interface Job {
  id: number;
  /** For example `#12/dev/r1`; a re-dispatch in the same round adds the attempt (`#12/dev/r1.2`). */
  key: string;
  ticket_id: number;
  /** The station the job belongs to; always one of the five that has a role. */
  station: StationId;
  role: Role;
  round: number;
  attempt: number;
  seat: string | null;
  harness: string;
  model: string | null;
  state: JobState;
  result: string | null;
  created_at: string;
  started_at: string | null;
  finished_at: string | null;
  updated_at: string;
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
}

export interface Ticket extends TicketSummary {
  description: string;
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

export interface Preferences {
  theme: ThemePref;
}

/** The payload of one SSE event: the new activity row and the ticket it changed. */
export interface StreamEvent {
  activity: Activity;
  ticket: TicketSummary | null;
}

/** Event names the daemon sends with an id; `resync` is handled separately. */
export const ACTIVITY_KINDS = [
  'ticket.created',
  'ticket.moved',
  'job.queued',
  'job.started',
  'job.done',
  'job.failed',
  'job.cancelled',
] as const;

export interface ApiErrorBody {
  error: string;
  message: string;
}
