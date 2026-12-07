import type { JobState, Role, StationId } from '$lib/api/types';

/** The role that works a station; the other four stations (backlog, awaiting approval, merge, done) have none. */
const STATION_ROLES: Partial<Record<StationId, Role>> = {
  spec: 'pm',
  design: 'designer',
  dev: 'developer',
  test: 'tester',
  review: 'reviewer',
};

export const ROLE_LABELS: Record<Role, string> = {
  pm: 'PM',
  designer: 'Designer',
  developer: 'Developer',
  tester: 'Tester',
  reviewer: 'Reviewer',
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
