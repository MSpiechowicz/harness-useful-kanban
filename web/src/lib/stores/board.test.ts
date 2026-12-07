import { describe, expect, it } from 'vitest';

import { activity, snapshot, ticket } from '$lib/testing/fixtures';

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
});
