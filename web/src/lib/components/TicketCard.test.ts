import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { WaitingReason } from '$lib/api/types';
import { queue } from '$lib/stores/queue.svelte';
import { badge, job, jsonResponse, ticket } from '$lib/testing/fixtures';

import TicketCard from './TicketCard.svelte';

afterEach(() => {
  cleanup();
  queue.reset();
  vi.unstubAllGlobals();
});

async function showCard(reason: WaitingReason | null, state: 'queued' | 'running' = 'queued') {
  const waiting = reason ? [{ job_id: 1, ticket_id: 1, reason }] : [];

  vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ waiting })));
  await queue.load();

  render(TicketCard, {
    ticket: ticket(1, 'dev', { job: badge(job(1, { state, seat: state === 'running' ? 'backend-1' : null })) }),
    tabbable: true,
  });
}

function hint(): HTMLElement | null {
  return document.querySelector<HTMLElement>('[data-waiting]');
}

describe('the waiting hint of a card', () => {
  it.each<[WaitingReason, string]>([
    [{ kind: 'no_runner', message: 'No runner is connected' }, 'no runner'],
    [{ kind: 'no_harness', harness: 'codex', message: 'No connected runner offers codex' }, 'no codex'],
    [{ kind: 'no_runtime', runtime: 'docker', message: 'No connected runner offers docker' }, 'no docker'],
    [{ kind: 'no_labels', labels: ['gpu'], message: 'No runner has the label gpu' }, 'needs labels'],
    [{ kind: 'seats_busy', role: 'backend', seats: 1, message: 'All 1 backend seat is busy' }, 'seats busy'],
  ])('shows when the job is blocked by %j', async (reason, label) => {
    await showCard(reason);

    expect(hint()).toHaveAttribute('data-waiting', reason.kind);
    expect(hint()).toHaveAttribute('title', reason.message);
    expect(hint()).toHaveTextContent(label);
  });

  it.each<WaitingReason>([
    { kind: 'slots_full', message: 'Every runner slot is busy' },
    { kind: 'in_queue', message: 'Next in line' },
  ])('stays quiet for ordinary queueing (%j)', async (reason) => {
    await showCard(reason);

    expect(screen.getByText('Queued')).toBeInTheDocument();
    expect(hint()).toBeNull();
  });

  it('stays quiet when no reason is known yet', async () => {
    await showCard(null);

    expect(hint()).toBeNull();
  });

  it('stays quiet once the job runs, even if a stale reason is still known', async () => {
    await showCard({ kind: 'no_runner', message: 'No runner is connected' }, 'running');

    expect(hint()).toBeNull();
  });

  it('appears and clears as the queue store changes', async () => {
    await showCard(null);
    expect(hint()).toBeNull();

    vi.stubGlobal(
      'fetch',
      vi.fn(async () =>
        jsonResponse({ waiting: [{ job_id: 1, ticket_id: 1, reason: { kind: 'no_runner', message: 'No runner is connected' } }] }),
      ),
    );
    await queue.load();
    await vi.waitFor(() => expect(hint()).not.toBeNull());

    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ waiting: [] })));
    await queue.load();
    await vi.waitFor(() => expect(hint()).toBeNull());
  });
});
