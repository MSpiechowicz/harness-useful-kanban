import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { activity, ticket } from '$lib/testing/fixtures';

import { UnauthorizedError } from './client';
import { connectEvents, type StreamStatus } from './events';
import type { StreamEvent } from './types';

/** Just enough of EventSource for the wrapper: named listeners plus `onopen` / `onerror`. */
class FakeSource {
  static instances: FakeSource[] = [];

  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  closed = false;
  private listeners = new Map<string, (message: { data: string }) => void>();

  constructor(readonly url: string) {
    FakeSource.instances.push(this);
  }

  addEventListener(name: string, listener: (message: { data: string }) => void): void {
    this.listeners.set(name, listener);
  }

  close(): void {
    this.closed = true;
  }

  emit(name: string, data: unknown): void {
    this.listeners.get(name)?.({ data: JSON.stringify(data) });
  }
}

const flush = () => vi.advanceTimersByTimeAsync(0);

describe('connectEvents', () => {
  let cursor: number;
  let prepare: ReturnType<typeof vi.fn<() => Promise<void>>>;
  let events: StreamEvent[];
  let statuses: StreamStatus[];

  function start() {
    return connectEvents({
      prepare,
      cursor: () => cursor,
      onEvent: (event) => events.push(event),
      onStatus: (status) => statuses.push(status),
      createSource: (url) => new FakeSource(url) as unknown as EventSource,
      retryDelays: { min: 100, max: 400 },
    });
  }

  beforeEach(() => {
    vi.useFakeTimers();
    FakeSource.instances = [];
    cursor = 5;
    prepare = vi.fn(async () => {});
    events = [];
    statuses = [];
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it('refetches the board, then streams after the cursor and delivers events', async () => {
    const stop = start();
    await flush();

    const [source] = FakeSource.instances;
    expect(source.url).toBe('/api/events?after=5');

    source.onopen?.();
    source.emit('ticket.created', { activity: activity(6), ticket: ticket(1) });

    expect(statuses).toEqual(['live']);
    expect(events.map((event) => event.activity.id)).toEqual([6]);

    stop();
    expect(source.closed).toBe(true);
  });

  it('delivers every job event kind, not only ticket ones', async () => {
    start();
    await flush();

    const [source] = FakeSource.instances;
    const kinds = ['job.queued', 'job.started', 'job.done', 'job.failed', 'job.cancelled'] as const;

    kinds.forEach((kind, index) => {
      source.emit(kind, { activity: activity(6 + index, { kind }), ticket: ticket(1) });
    });

    expect(events.map((event) => event.activity.kind)).toEqual([...kinds]);
  });

  it('reconnects after an error with a fresh board and the new cursor', async () => {
    start();
    await flush();

    cursor = 9;
    FakeSource.instances[0].onerror?.();

    expect(statuses).toEqual(['reconnecting']);
    expect(FakeSource.instances[0].closed).toBe(true);

    await vi.advanceTimersByTimeAsync(100);

    expect(prepare).toHaveBeenCalledTimes(2);
    expect(FakeSource.instances[1].url).toBe('/api/events?after=9');
  });

  it('refetches the board on resync', async () => {
    start();
    await flush();

    FakeSource.instances[0].emit('resync', {});
    await flush();

    expect(prepare).toHaveBeenCalledTimes(2);
    expect(FakeSource.instances).toHaveLength(2);
  });

  it('stops for good when the refetch is unauthorized', async () => {
    prepare.mockRejectedValue(new UnauthorizedError('no'));

    start();
    await vi.advanceTimersByTimeAsync(1000);

    expect(FakeSource.instances).toHaveLength(0);
    expect(prepare).toHaveBeenCalledTimes(1);
  });
});
