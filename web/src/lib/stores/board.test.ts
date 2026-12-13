import { afterEach, describe, expect, it, vi } from 'vitest';

import { activity, badge, job, jsonResponse, snapshot, ticket } from '$lib/testing/fixtures';

import { applyEvent, board, type BoardState } from './board.svelte';
import { queue } from './queue.svelte';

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
    const running = job(1, { state: 'running', seat: 'backend-1' });

    const afterQueued = applyEvent(start, {
      activity: activity(2, { kind: 'job.queued', data: { job: queued } }),
      ticket: ticket(1, 'dev', { updated_at: '2026-12-07T10:01:00Z', job: badge(queued) }),
    });
    expect(stationOf(afterQueued, 'dev').tickets[0].job).toEqual(badge(queued));

    const afterStarted = applyEvent(afterQueued, {
      activity: activity(3, { kind: 'job.started', data: { job: running } }),
      ticket: ticket(1, 'dev', { updated_at: '2026-12-07T10:02:00Z', job: badge(running) }),
    });
    expect(stationOf(afterStarted, 'dev').tickets[0].job).toMatchObject({ state: 'running', seat: 'backend-1' });

    const afterMove = applyEvent(afterStarted, {
      activity: activity(4, { kind: 'ticket.moved' }),
      ticket: ticket(1, 'test', { updated_at: '2026-12-07T10:03:00Z' }),
    });
    expect(stationOf(afterMove, 'test').tickets[0].job).toBeNull();
  });
});

describe('board.onActivity', () => {
  afterEach(() => board.reset());

  it('tells a listener about each new event once and stops after unsubscribe', () => {
    const listener = vi.fn();
    const stop = board.onActivity(listener);
    const first = { activity: activity(1), ticket: ticket(1) };

    board.apply(first);
    board.apply(first);
    expect(listener).toHaveBeenCalledTimes(1);
    expect(listener).toHaveBeenCalledWith(first);

    stop();
    board.apply({ activity: activity(2), ticket: ticket(1) });
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it('reaches a listener even when the event has no ticket', () => {
    const listener = vi.fn();
    const stop = board.onActivity(listener);

    board.apply({ activity: activity(3, { ticket_id: null }), ticket: null });
    expect(listener).toHaveBeenCalledTimes(1);

    stop();
  });
});

describe('board.connect and the queue', () => {
  class FakeSource {
    static last: FakeSource;

    private listeners = new Map<string, (message: { data: string }) => void>();

    constructor(readonly url: string) {
      FakeSource.last = this;
    }

    addEventListener(name: string, listener: (message: { data: string }) => void): void {
      this.listeners.set(name, listener);
    }

    close(): void {}

    emit(name: string, data: unknown): void {
      this.listeners.get(name)?.({ data: JSON.stringify(data) });
    }
  }

  const reason = { kind: 'no_runner', message: 'No runner is connected' };
  let queueBody: () => Response;
  let queueRequests: number;

  function stubDaemon() {
    queueRequests = 0;
    vi.stubGlobal('EventSource', FakeSource);
    vi.stubGlobal(
      'fetch',
      vi.fn(async (path: string) => {
        if (path === '/api/queue') {
          queueRequests += 1;

          return queueBody();
        }

        return jsonResponse(snapshot([ticket(1, 'dev')], 3));
      }),
    );
  }

  afterEach(() => {
    board.reset();
    vi.unstubAllGlobals();
  });

  it('loads the queue with the board', async () => {
    queueBody = () => jsonResponse({ waiting: [{ job_id: 1, ticket_id: 1, reason }] });
    stubDaemon();

    const stop = board.connect();
    await vi.waitFor(() => expect(board.loaded).toBe(true));

    await vi.waitFor(() => expect(queue.reasonFor(1)).toEqual(reason));

    stop();
  });

  it('still shows the board when the queue cannot be read', async () => {
    queueBody = () => jsonResponse({ error: 'internal', message: 'boom' }, 500);
    stubDaemon();

    const stop = board.connect();
    await vi.waitFor(() => expect(board.loaded).toBe(true));

    await vi.waitFor(() => expect(queueRequests).toBe(1));

    expect(board.find(1)).toBeDefined();
    expect(queue.reasonFor(1)).toBeUndefined();

    stop();
  });

  it('reads the queue again after a runner change, a job event or a squad edit, but not a comment', async () => {
    queueBody = () => jsonResponse({ waiting: [] });
    stubDaemon();

    const stop = board.connect();
    await vi.waitFor(() => expect(board.loaded).toBe(true));
    await vi.waitFor(() => expect(FakeSource.last).toBeDefined());

    const settle = () => new Promise((resolve) => setTimeout(resolve, 400));
    const initial = queueRequests;

    FakeSource.last.emit('runners.changed', {});
    await settle();
    expect(queueRequests).toBe(initial + 1);

    FakeSource.last.emit('job.started', { activity: activity(4, { kind: 'job.started' }), ticket: null });
    await settle();
    expect(queueRequests).toBe(initial + 2);

    FakeSource.last.emit('squad.updated', { activity: activity(5, { kind: 'squad.updated' }), ticket: null });
    await settle();
    expect(queueRequests).toBe(initial + 3);

    FakeSource.last.emit('comment.created', { activity: activity(6, { kind: 'comment.created' }), ticket: null });
    await settle();
    expect(queueRequests).toBe(initial + 3);

    stop();
  });
});
