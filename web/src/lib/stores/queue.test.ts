import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { WaitingJob, WaitingReason } from '$lib/api/types';
import { jsonResponse } from '$lib/testing/fixtures';

import { queue } from './queue.svelte';

const noRunner: WaitingReason = { kind: 'no_runner', message: 'No runner is connected' };
const inQueue: WaitingReason = { kind: 'in_queue', message: 'Next in line' };

function waiting(jobId: number, reason: WaitingReason): WaitingJob {
  return { job_id: jobId, ticket_id: jobId, reason };
}

function stubQueue(entries: WaitingJob[]) {
  const fetchMock = vi.fn(async () => jsonResponse({ waiting: entries }));

  vi.stubGlobal('fetch', fetchMock);

  return fetchMock;
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  queue.reset();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('the queue store', () => {
  it('knows the reason of each queued job and nothing of other jobs', async () => {
    stubQueue([waiting(1, noRunner), waiting(2, inQueue)]);

    await queue.load();

    expect(queue.reasonFor(1)).toEqual(noRunner);
    expect(queue.reasonFor(2)).toEqual(inQueue);
    expect(queue.reasonFor(3)).toBeUndefined();
  });

  it('reports a blocking reason only for what needs something to change', async () => {
    stubQueue([
      waiting(1, noRunner),
      waiting(2, inQueue),
      waiting(3, { kind: 'slots_full', message: 'Every runner slot is busy' }),
    ]);

    await queue.load();

    expect(queue.blockingFor(1)).toEqual(noRunner);
    expect(queue.blockingFor(2)).toBeUndefined();
    expect(queue.blockingFor(3)).toBeUndefined();
  });

  it('replaces the reasons on a reload, so a job that started has none', async () => {
    stubQueue([waiting(1, noRunner)]);
    await queue.load();

    stubQueue([]);
    await queue.load();

    expect(queue.reasonFor(1)).toBeUndefined();
  });

  it('keeps the reasons it has when the queue cannot be read', async () => {
    stubQueue([waiting(1, noRunner)]);
    await queue.load();

    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'internal', message: 'boom' }, 500)));
    await queue.load();

    expect(queue.reasonFor(1)).toEqual(noRunner);
  });

  it('answers a burst of refreshes with one request', async () => {
    const fetchMock = stubQueue([waiting(1, noRunner)]);

    queue.refresh();
    queue.refresh();
    queue.refresh();
    expect(fetchMock).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(500);

    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(queue.reasonFor(1)).toEqual(noRunner);
  });

  it('drops an answer that arrives after the store was reset', async () => {
    stubQueue([waiting(1, noRunner)]);

    const pending = queue.load();
    queue.reset();
    await pending;

    expect(queue.reasonFor(1)).toBeUndefined();
  });
});
