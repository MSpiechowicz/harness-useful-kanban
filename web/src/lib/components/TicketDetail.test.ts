import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { Job, StationId } from '$lib/api/types';
import { board } from '$lib/stores/board.svelte';
import { badge, job, jsonResponse, snapshot, ticket } from '$lib/testing/fixtures';

import TicketDetail from './TicketDetail.svelte';

interface Daemon {
  jobs: Job[];
  dispatch?: () => Response;
  cancel?: () => Response;
}

/** A daemon that answers the detail's four reads and records the writes. */
function stubDaemon(station: StationId, daemon: Daemon) {
  const current = ticket(1, station, { job: daemon.jobs[0] ? badge(daemon.jobs[0]) : null });
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path === '/api/jobs' && init?.method === 'POST') {
      return daemon.dispatch?.() ?? jsonResponse(job(9), 201);
    }
    if (path.endsWith('/cancel')) {
      return daemon.cancel?.() ?? jsonResponse(job(1, { state: 'cancelled' }));
    }
    if (path.includes('/events')) {
      return jsonResponse({ items: [], next_after: null });
    }
    if (path.startsWith('/api/jobs?')) {
      return jsonResponse({ items: daemon.jobs, next_before: null });
    }
    if (path.endsWith('/activity')) {
      return jsonResponse({ items: [], next_before: null });
    }

    return jsonResponse({ ...current, description: '', created_at: current.updated_at });
  });

  vi.stubGlobal('fetch', fetchMock);
  board.stations = snapshot([current]).stations;

  return fetchMock;
}

afterEach(() => {
  // Unmount first: resetting the board would otherwise re-run the panel's loads against the real fetch.
  cleanup();
  board.reset();
  vi.unstubAllGlobals();
});

function open() {
  return render(TicketDetail, { id: 1, onClose: () => {} });
}

describe('TicketDetail jobs', () => {
  it.each([
    ['spec', 'Planner'],
    ['design', 'Designer'],
    ['dev', 'Backend'],
    ['test', 'Tester'],
    ['review', 'Reviewer'],
    ['security_review', 'Security reviewer'],
  ] as const)('offers Dispatch at %s for the %s role', async (station, role) => {
    stubDaemon(station, { jobs: [] });
    open();

    expect(await screen.findByRole('button', { name: `Dispatch to ${role}` })).toBeInTheDocument();
  });

  it.each(['backlog', 'awaiting_approval', 'merge', 'done'] as const)('hides Dispatch at %s', async (station) => {
    stubDaemon(station, { jobs: [] });
    open();

    expect(await screen.findByText('No jobs yet.')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /dispatch/i })).not.toBeInTheDocument();
  });

  it.each(['queued', 'running', 'parked'] as const)('hides Dispatch while a %s job is open', async (state) => {
    stubDaemon('dev', { jobs: [job(1, { state })] });
    open();

    expect(await screen.findByText('#1/dev/r1')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /dispatch/i })).not.toBeInTheDocument();
  });

  it('offers Dispatch again once the last job has ended', async () => {
    stubDaemon('dev', { jobs: [job(1, { state: 'failed', result: 'tests red' })] });
    open();

    expect(await screen.findByRole('button', { name: 'Dispatch to Backend' })).toBeInTheDocument();
    expect(screen.getByText('tests red')).toBeInTheDocument();
  });

  it('lists a job with its role, seat, harness, model and state', async () => {
    stubDaemon('dev', { jobs: [job(1, { state: 'running', seat: 'backend-1', model: 'gpt-5', harness: 'codex' })] });
    open();

    const item = (await screen.findByText('#1/dev/r1')).closest('li')!;

    expect(item).toHaveTextContent('Running');
    expect(item).toHaveTextContent('backend-1');
    expect(item).toHaveTextContent('codex');
    expect(item).toHaveTextContent('gpt-5');
  });

  it('dispatches and reloads the list', async () => {
    const daemon: Daemon = { jobs: [] };
    const fetchMock = stubDaemon('dev', daemon);
    open();

    const button = await screen.findByRole('button', { name: 'Dispatch to Backend' });
    daemon.jobs = [job(9)];
    await fireEvent.click(button);

    expect(await screen.findByText('#1/dev/r1')).toBeInTheDocument();
    expect(fetchMock).toHaveBeenCalledWith('/api/jobs', expect.objectContaining({ method: 'POST', body: '{"ticket":1}' }));
    expect(screen.queryByRole('button', { name: /dispatch/i })).not.toBeInTheDocument();
  });

  it('shows a dispatch conflict inline', async () => {
    stubDaemon('dev', { jobs: [], dispatch: () => jsonResponse({ error: 'conflict', message: 'ticket already has an open job' }, 409) });
    open();

    await fireEvent.click(await screen.findByRole('button', { name: 'Dispatch to Backend' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('ticket already has an open job');
  });

  it('cancels an open job and shows a conflict inline when the daemon refuses', async () => {
    const daemon: Daemon = {
      jobs: [job(1, { state: 'running', seat: 'backend-1' })],
      cancel: () => jsonResponse({ error: 'conflict', message: 'job is already done' }, 409),
    };
    const fetchMock = stubDaemon('dev', daemon);
    open();

    await fireEvent.click(await screen.findByRole('button', { name: 'Cancel job #1/dev/r1' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('job is already done');
    expect(fetchMock).toHaveBeenCalledWith('/api/jobs/1/cancel', expect.objectContaining({ method: 'POST' }));
  });

  it('has no Cancel on a finished job', async () => {
    stubDaemon('dev', { jobs: [job(1, { state: 'done' })] });
    open();

    await screen.findByText('#1/dev/r1');
    expect(screen.queryByRole('button', { name: /^cancel/i })).not.toBeInTheDocument();
  });

  it('reloads the list when a job event updates the ticket on the board', async () => {
    const daemon: Daemon = { jobs: [job(1)] };
    stubDaemon('dev', daemon);
    open();

    const item = (await screen.findByText('#1/dev/r1')).closest('li')!;
    expect(item).toHaveTextContent('Queued');

    daemon.jobs = [job(1, { state: 'running', seat: 'backend-1' })];
    board.apply({
      activity: { ...snapshotActivity(), kind: 'job.started' },
      ticket: ticket(1, 'dev', { updated_at: '2026-12-07T10:05:00Z', job: badge(daemon.jobs[0]) }),
    });

    await waitFor(() => expect(screen.getByText('#1/dev/r1').closest('li')).toHaveTextContent('Running'));
  });
});

function snapshotActivity() {
  return {
    id: 1,
    at: '2026-12-07T10:05:00Z',
    ticket_id: 1,
    kind: 'job.queued',
    actor: 'runner',
    station: 'dev' as const,
    round: 0,
    summary: 'Job started',
    data: {},
  };
}
