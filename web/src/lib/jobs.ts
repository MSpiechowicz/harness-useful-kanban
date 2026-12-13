import type { JobEventData, JobEventRow, JobState, Role, StationId, WaitingReason } from '$lib/api/types';

/** The board's name of each station, in words. */
export const STATION_LABELS: Record<StationId, string> = {
  backlog: 'Backlog',
  spec: 'Spec',
  design: 'Design',
  dev: 'Development',
  test: 'Test',
  review: 'Review',
  security_review: 'Security review',
  awaiting_approval: 'Awaiting approval',
  merge: 'Merge',
  done: 'Done',
  cancelled: 'Cancelled',
};

/** The role that works a station by default; the other stations (backlog, awaiting approval, merge, done, cancelled) have none. */
const STATION_ROLES: Partial<Record<StationId, Role>> = {
  spec: 'planner',
  design: 'designer',
  dev: 'backend',
  test: 'tester',
  review: 'reviewer',
  security_review: 'security_reviewer',
};

export const ROLE_LABELS: Record<Role, string> = {
  pm: 'Project Manager',
  scout: 'Scout',
  planner: 'Planner',
  designer: 'Designer',
  backend: 'Backend',
  frontend: 'Frontend',
  tester: 'Tester',
  reviewer: 'Reviewer',
  security_reviewer: 'Security reviewer',
};

export const STATE_LABELS: Record<JobState, string> = {
  queued: 'Queued',
  running: 'Running',
  parked: 'Parked',
  done: 'Done',
  failed: 'Failed',
  cancelled: 'Cancelled',
};

export function roleForStation(station: StationId): Role | undefined {
  return STATION_ROLES[station];
}

/** A job that still holds the ticket: the daemon allows only one of these per ticket. */
export function isOpen(state: JobState): boolean {
  return state === 'queued' || state === 'running' || state === 'parked';
}

/**
 * A short label for a queued job that cannot start until something changes (a runner connects, a role is
 * reconfigured); undefined for ordinary queueing (`slots_full`, `in_queue`), which the card leaves unsaid.
 */
export function blockedLabel(reason: WaitingReason): string | undefined {
  switch (reason.kind) {
    case 'no_runner':
      return 'no runner';
    case 'no_harness':
      return `no ${reason.harness}`;
    case 'no_runtime':
      return `no ${reason.runtime}`;
    case 'no_labels':
      return 'needs labels';
    case 'seats_busy':
      return 'seats busy';
    case 'slots_full':
    case 'in_queue':
      return undefined;
  }
}

/** How many events of a job's log the board keeps and shows. */
export const LOG_LINES = 500;

/** One event of a job as a line of plain text. */
export function eventLine(data: JobEventData): string {
  switch (data.type) {
    case 'progress':
    case 'message':
      return data.text;
    case 'tool':
      return data.detail ? `${data.name}: ${data.detail}` : data.name;
    case 'ask':
      return `? ${data.question}`;
    case 'usage':
      return usageLine(data);
  }
}

function usageLine(data: Extract<JobEventData, { type: 'usage' }>): string {
  const parts = [`${data.input_tokens} tokens in`, `${data.output_tokens} out`];

  if (data.turns !== undefined) {
    parts.push(`${data.turns} turns`);
  }
  if (data.cost_usd !== undefined) {
    parts.push(`$${data.cost_usd.toFixed(2)}`);
  }
  if (data.duration_ms !== undefined) {
    parts.push(`${(data.duration_ms / 1000).toFixed(1)} s`);
  }

  return `Usage: ${parts.join(', ')}`;
}

/** Merges event rows into a log: by id, oldest first, keeping the last [`LOG_LINES`]. */
export function mergeEvents(current: JobEventRow[], incoming: JobEventRow[]): JobEventRow[] {
  const byId = new Map<number, JobEventRow>();

  for (const row of [...current, ...incoming]) {
    byId.set(row.id, row);
  }

  return [...byId.values()].sort((a, b) => a.id - b.id).slice(-LOG_LINES);
}
