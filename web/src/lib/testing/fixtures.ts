import {
  STATION_IDS,
  type Activity,
  type AgentConfig,
  type BoardSnapshot,
  type Job,
  type JobBadge,
  type JobEventRow,
  type StationId,
  type TicketSummary,
} from '$lib/api/types';

/** The safe defaults: the client set nothing. */
export const AGENT_DEFAULTS: AgentConfig = {
  permission_mode: null,
  allowed_tools: [],
  disallowed_tools: [],
  claude_md: false,
  prompt: null,
  mcp_servers: {},
};

const LABELS: Record<StationId, string> = {
  backlog: 'Backlog',
  spec: 'Spec',
  design: 'Design',
  dev: 'Dev',
  test: 'Test',
  review: 'Review',
  security_review: 'Security review',
  awaiting_approval: 'Awaiting approval',
  merge: 'Merge',
  done: 'Done',
  cancelled: 'Cancelled',
};

export function ticket(id: number, station: StationId = 'backlog', overrides: Partial<TicketSummary> = {}): TicketSummary {
  return { id, title: `Ticket ${id}`, station, round: 0, updated_at: '2026-12-07T10:00:00Z', job: null, ...overrides };
}

export function activity(id: number, overrides: Partial<Activity> = {}): Activity {
  return {
    id,
    at: '2026-12-07T10:00:00Z',
    ticket_id: 1,
    kind: 'ticket.created',
    actor: 'user',
    station: 'backlog',
    round: 0,
    summary: `Event ${id}`,
    data: {},
    ...overrides,
  };
}

/** A job on ticket 1 at the dev station, queued unless overridden. */
export function job(id: number, overrides: Partial<Job> = {}): Job {
  return {
    id,
    key: `#1/dev/r1`,
    ticket_id: 1,
    station: 'dev',
    role: 'developer',
    round: 0,
    attempt: 1,
    seat: null,
    harness: 'claude',
    model: null,
    effort: null,
    runtime: 'process',
    image: null,
    agent: AGENT_DEFAULTS,
    state: 'queued',
    result: null,
    branch: null,
    head: null,
    created_at: '2026-12-07T10:00:00Z',
    started_at: null,
    finished_at: null,
    updated_at: '2026-12-07T10:00:00Z',
    ...overrides,
  };
}

/** An event row of job 1; the kind follows the data. */
export function jobEvent(id: number, data: JobEventRow['data'], overrides: Partial<JobEventRow> = {}): JobEventRow {
  return { id, job_id: 1, at: '2026-12-07T10:01:00Z', kind: data.type, data, ...overrides };
}

export function badge(source: Job): JobBadge {
  return { id: source.id, key: source.key, role: source.role, seat: source.seat, state: source.state };
}

/** A board snapshot with the nine stations in train order, holding the given tickets. */
export function snapshot(tickets: TicketSummary[] = [], cursor = 0): BoardSnapshot {
  return {
    cursor,
    stations: STATION_IDS.map((id) => ({
      id,
      label: LABELS[id],
      tickets: tickets.filter((candidate) => candidate.station === id),
    })),
  };
}

export function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });
}
