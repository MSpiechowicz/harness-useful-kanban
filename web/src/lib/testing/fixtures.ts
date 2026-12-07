import { STATION_IDS, type Activity, type BoardSnapshot, type StationId, type TicketSummary } from '$lib/api/types';

const LABELS: Record<StationId, string> = {
  backlog: 'Backlog',
  spec: 'Spec',
  design: 'Design',
  dev: 'Dev',
  test: 'Test',
  review: 'Review',
  awaiting_approval: 'Awaiting approval',
  merge: 'Merge',
  done: 'Done',
};

export function ticket(id: number, station: StationId = 'backlog', overrides: Partial<TicketSummary> = {}): TicketSummary {
  return { id, title: `Ticket ${id}`, station, round: 0, updated_at: '2026-12-07T10:00:00Z', ...overrides };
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
