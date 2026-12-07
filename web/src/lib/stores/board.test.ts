import { describe, expect, it } from 'vitest';

import { activity, badge, job, snapshot, ticket } from '$lib/testing/fixtures';

import { applyEvent, type BoardState } from './board.svelte';

function stationOf(state: BoardState, id: string) {
  return state.stations.find((station) => station.id === id)!;
}

describe('applyEvent', () => {
  const empty: BoardState = snapshot([], 0);

  it('adds a created ticket to its column and advances the cursor', () => {
    const created = ticket(1, 'backlog');
    const next = applyEvent(empty, { activity: activity(1), ticket: created });

    expect(stationOf(next, 'backlog').tickets).toEqual([created]);
    expect(next.cursor).toBe(1);
  });

  it('moves a ticket between columns', () => {
    const start = applyEvent(empty, { activity: activity(1), ticket: ticket(1, 'backlog') });
    const moved = ticket(1, 'dev', { updated_at: '2026-12-07T10:05:00Z' });
    const next = applyEvent(start, { activity: activity(2, { kind: 'ticket.moved' }), ticket: moved });

    expect(stationOf(next, 'backlog').tickets).toEqual([]);
    expect(stationOf(next, 'dev').tickets).toEqual([moved]);
    expect(next.cursor).toBe(2);
  });

  it('keeps cards oldest first', () => {
    let state = applyEvent(empty, { activity: activity(1), ticket: ticket(5) });
    state = applyEvent(state, { activity: activity(2), ticket: ticket(2) });

    expect(stationOf(state, 'backlog').tickets.map((t) => t.id)).toEqual([2, 5]);
  });

  it('ignores a duplicate event', () => {
    const event = { activity: activity(1), ticket: ticket(1) };
    const once = applyEvent(empty, event);

    expect(applyEvent(once, event)).toBe(once);
  });

  it('ignores an older event that arrives after a newer one', () => {
    const newer = applyEvent(empty, {
      activity: activity(7, { kind: 'ticket.moved' }),
      ticket: ticket(1, 'dev', { updated_at: '2026-12-07T10:07:00Z' }),
    });
    const next = applyEvent(newer, {
      activity: activity(6),
      ticket: ticket(1, 'backlog', { updated_at: '2026-12-07T10:06:00Z' }),
    });

    expect(next).toBe(newer);
    expect(stationOf(next, 'dev').tickets).toHaveLength(1);
    expect(next.cursor).toBe(7);
  });

  it('shows a job transition on the card and clears the badge after a move', () => {
    const start = applyEvent(empty, { activity: activity(1), ticket: ticket(1, 'dev') });
    const queued = job(1);
    const running = job(1, { state: 'running', seat: 'developer-1' });

    const afterQueued = applyEvent(start, {
      activity: activity(2, { kind: 'job.queued', data: { job: queued } }),
      ticket: ticket(1, 'dev', { updated_at: '2026-12-07T10:01:00Z', job: badge(queued) }),
    });
    expect(stationOf(afterQueued, 'dev').tickets[0].job).toEqual(badge(queued));

    const afterStarted = applyEvent(afterQueued, {
      activity: activity(3, { kind: 'job.started', data: { job: running } }),
      ticket: ticket(1, 'dev', { updated_at: '2026-12-07T10:02:00Z', job: badge(running) }),
    });
    expect(stationOf(afterStarted, 'dev').tickets[0].job).toMatchObject({ state: 'running', seat: 'developer-1' });

    const afterMove = applyEvent(afterStarted, {
      activity: activity(4, { kind: 'ticket.moved' }),
      ticket: ticket(1, 'test', { updated_at: '2026-12-07T10:03:00Z' }),
    });
    expect(stationOf(afterMove, 'test').tickets[0].job).toBeNull();
  });
});
