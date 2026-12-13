import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { Job, JobEventData, JobEventNotice, JobEventRow } from '$lib/api/types';
import { jobEvents } from '$lib/stores/jobEvents.svelte';
import { queue } from '$lib/stores/queue.svelte';
import { job, jobEvent, jsonResponse } from '$lib/testing/fixtures';

import TicketJobs from './TicketJobs.svelte';

/** A daemon with one ticket's jobs and the events of job 1, paged like the real one (limit and after). */
function stubDaemon(jobs: Job[], events: JobEventRow[] = []) {
  const fetchMock = vi.fn(async (path: string) => {
    const url = new URL(path, 'http://daemon');

    if (url.pathname.endsWith('/events')) {
      const after = Number(url.searchParams.get('after') ?? 0);
      const limit = Number(url.searchParams.get('limit') ?? 200);
      const rest = events.filter((row) => row.id > after);
      const items = rest.slice(0, limit);
      const next = rest.length > limit ? items[items.length - 1].id : null;

      return jsonResponse({ items, next_after: next });
    }

    return jsonResponse({ items: jobs, next_before: null });
  });

  vi.stubGlobal('fetch', fetchMock);

  return fetchMock;
}

function open() {
  return render(TicketJobs, { ticketId: 1, station: 'dev', badge: null, updatedAt: '2026-12-07T10:00:00Z' });
}

function notice(id: number, data: JobEventData): JobEventNotice {
  return { ...jobEvent(id, data), ticket_id: 1 };
}

function eventRequests(fetchMock: ReturnType<typeof stubDaemon>): string[] {
  return fetchMock.mock.calls.map(([path]) => String(path)).filter((path) => path.includes('/events'));
}

afterEach(() => {
  cleanup();
  queue.reset();
  vi.unstubAllGlobals();
});

/** The value a job's details list gives for a term, or undefined when the job has none. */
function detail(item: HTMLElement, term: string): string | undefined {
  const dt = [...item.querySelectorAll('dt')].find((node) => node.textContent?.trim() === term);

  return dt?.nextElementSibling?.textContent?.trim();
}

describe('the log of a job', () => {
  it('names the trigger of a PM turn', async () => {
    const requests = stubDaemon([job(1, { role: 'pm', trigger: 'question', state: 'parked' })]);
    open();

    expect(await screen.findByText('Trigger: question')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Dispatch to/ })).toBeInTheDocument();
    await fireEvent.input(screen.getByLabelText('Answer the PM'), { target: { value: 'Ship locally' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Send answer' }));

    expect(requests).toHaveBeenCalledWith(
      '/api/tickets/1/answer',
      expect.objectContaining({ method: 'POST', body: JSON.stringify({ answer: 'Ship locally' }) }),
    );
  });

  it('shows the verdict of each completed check', async () => {
    stubDaemon([job(2, { state: 'done', verdict: 'pass' }), job(1, { state: 'done', verdict: 'changes' })]);
    open();

    expect(await screen.findByText('Verdict: Pass')).toBeInTheDocument();
    expect(screen.getByText('Verdict: Changes requested')).toBeInTheDocument();
  });

  it('is open while the job runs and shows its history', async () => {
    stubDaemon(
      [job(1, { state: 'running', seat: 'backend-1' })],
      [
        jobEvent(1, { type: 'progress', text: 'Session started' }),
        jobEvent(2, { type: 'tool', name: 'Bash', detail: 'git status' }),
        jobEvent(3, { type: 'message', text: 'Reading the form' }),
      ],
    );
    open();

    const log = await screen.findByRole('list', { name: 'Log of #1/dev/r1' });

    expect(within(log).getAllByRole('listitem').map((item) => item.textContent)).toEqual([
      'Session started',
      'Bash: git status',
      'Reading the form',
    ]);
    expect(log.closest('details')).toHaveAttribute('open');
  });

  it('adds the live events of the job as they arrive, once each', async () => {
    stubDaemon([job(1, { state: 'running' })], [jobEvent(1, { type: 'progress', text: 'Session started' })]);
    open();
    await screen.findByText('Session started');

    jobEvents.publish(notice(2, { type: 'message', text: 'Working on it' }));
    jobEvents.publish(notice(2, { type: 'message', text: 'Working on it' }));
    jobEvents.publish({ ...notice(3, { type: 'message', text: 'Another job' }), job_id: 2 });

    expect(await screen.findByText('Working on it')).toBeInTheDocument();
    expect(screen.getAllByText('Working on it')).toHaveLength(1);
    expect(screen.queryByText('Another job')).not.toBeInTheDocument();
  });

  it('is a closed details element once the job has finished, and reads the history when opened', async () => {
    const fetchMock = stubDaemon(
      [job(1, { state: 'done', result: 'Shipped', head: 'abcdef1234567' })],
      [jobEvent(1, { type: 'message', text: 'All done' })],
    );
    open();

    const summary = await screen.findByText('Log');
    const details = summary.closest('details')!;

    expect(details).not.toHaveAttribute('open');
    expect(eventRequests(fetchMock)).toEqual([]);

    details.open = true;
    await fireEvent(details, new Event('toggle'));

    expect(await screen.findByText('All done')).toBeInTheDocument();
    expect(eventRequests(fetchMock)).toHaveLength(1);
  });

  it('has none on a job that is still queued', async () => {
    stubDaemon([job(1, { state: 'queued' })]);
    open();

    await screen.findByText('#1/dev/r1');

    expect(screen.queryByText('Log')).not.toBeInTheDocument();
  });

  it('keeps the last 500 lines of a longer history, reading it page by page', async () => {
    const history = Array.from({ length: 650 }, (_, index) =>
      jobEvent(index + 1, { type: 'message', text: `line ${index + 1}` }),
    );
    const fetchMock = stubDaemon([job(1, { state: 'running' })], history);
    open();

    const log = await screen.findByRole('list', { name: 'Log of #1/dev/r1' });
    await waitFor(() => expect(within(log).getAllByRole('listitem')).toHaveLength(500));

    const lines = within(log).getAllByRole('listitem');

    expect(lines[0]).toHaveTextContent('line 151');
    expect(lines[499]).toHaveTextContent('line 650');
    expect(screen.getByText('Showing the last 500 lines.')).toBeInTheDocument();
    expect(eventRequests(fetchMock)).toHaveLength(2);

    jobEvents.publish(notice(651, { type: 'message', text: 'line 651' }));

    await waitFor(() => expect(within(log).getAllByRole('listitem')).toHaveLength(500));
    expect(within(log).getAllByRole('listitem')[0]).toHaveTextContent('line 152');
  });

  it('shows text only: markup in an event is not interpreted', async () => {
    stubDaemon(
      [job(1, { state: 'running' })],
      [jobEvent(1, { type: 'message', text: '<img src=x onerror="alert(1)"> <b>bold</b>' })],
    );
    open();

    const log = await screen.findByRole('list', { name: 'Log of #1/dev/r1' });

    expect(log).toHaveTextContent('<img src=x onerror="alert(1)"> <b>bold</b>');
    expect(log.querySelector('img, b')).toBeNull();
  });

  it('reads the history again when the stream reopens', async () => {
    const events = [jobEvent(1, { type: 'message', text: 'first' })];
    const fetchMock = stubDaemon([job(1, { state: 'running' })], events);
    open();
    await screen.findByText('first');

    events.push(jobEvent(2, { type: 'message', text: 'missed while disconnected' }));
    jobEvents.reset();

    expect(await screen.findByText('missed while disconnected')).toBeInTheDocument();
    expect(eventRequests(fetchMock)).toHaveLength(2);
  });

  it('says so when the history cannot be read', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async (path: string) =>
        String(path).includes('/events')
          ? jsonResponse({ error: 'internal', message: 'boom' }, 500)
          : jsonResponse({ items: [job(1, { state: 'running' })], next_before: null }),
      ),
    );
    open();

    expect(await screen.findByText('Could not load the log.')).toBeInTheDocument();
  });

  it('formats usage, ask and a tool without detail as text lines', async () => {
    stubDaemon(
      [job(1, { state: 'running' })],
      [
        jobEvent(1, { type: 'usage', input_tokens: 10, output_tokens: 20, turns: 3, cost_usd: 0.5, duration_ms: 1200 }),
        jobEvent(2, { type: 'ask', question: 'Which branch?' }),
        jobEvent(3, { type: 'tool', name: 'Read', detail: '' }),
      ],
    );
    open();

    const log = await screen.findByRole('list', { name: 'Log of #1/dev/r1' });

    expect(within(log).getAllByRole('listitem').map((item) => item.textContent)).toEqual([
      'Usage: 10 tokens in, 20 out, 3 turns, $0.50, 1.2 s',
      '? Which branch?',
      'Read',
    ]);
  });
});

describe('the jobs list', () => {
  it('drops the previous ticket’s jobs as soon as the ticket changes', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async (path: string) => {
        const url = new URL(path, 'http://daemon');

        if (url.pathname.endsWith('/events')) {
          return jsonResponse({ items: [], next_after: null });
        }

        const ticket = Number(url.searchParams.get('ticket') ?? 1);
        const items = ticket === 1 ? [job(1)] : [job(7, { ticket_id: 2, key: '#2/dev/r1' })];

        return jsonResponse({ items, next_before: null });
      }),
    );

    const view = render(TicketJobs, { ticketId: 1, station: 'dev', badge: null, updatedAt: '2026-12-07T10:00:00Z' });
    await screen.findByText('#1/dev/r1');

    await view.rerender({ ticketId: 2, station: 'dev', badge: null, updatedAt: '2026-12-07T10:01:00Z' });

    // The old ticket's job is gone immediately, not when the new load returns.
    expect(screen.queryByText('#1/dev/r1')).not.toBeInTheDocument();
    expect(await screen.findByText('#2/dev/r1')).toBeInTheDocument();
  });

  it('loads more past the first page and keeps the older pages on a refresh', async () => {
    const fetchMock = vi.fn(async (path: string) => {
      const url = new URL(path, 'http://daemon');

      if (url.pathname.endsWith('/events')) {
        return jsonResponse({ items: [], next_after: null });
      }

      const before = url.searchParams.get('before');

      if (before === null) {
        return jsonResponse({
          items: [job(3, { key: '#1/dev/r1.3' }), job(2, { key: '#1/dev/r1.2' })],
          next_before: 2,
        });
      }

      return jsonResponse({ items: [job(1)], next_before: null });
    });
    vi.stubGlobal('fetch', fetchMock);
    const view = open();

    expect(await screen.findByText('#1/dev/r1.3')).toBeInTheDocument();
    expect(screen.queryByText('#1/dev/r1')).not.toBeInTheDocument();

    await fireEvent.click(screen.getByRole('button', { name: 'Load more' }));

    expect(await screen.findByText('#1/dev/r1')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Load more' })).not.toBeInTheDocument();
    expect(
      fetchMock.mock.calls.map(([path]) => String(path)).some((path) => path.includes('before=2')),
    ).toBe(true);

    // A job event refreshes the first page; the page loaded with "Load more" stays below it.
    await view.rerender({
      ticketId: 1,
      station: 'dev',
      badge: { id: 3, key: '#1/dev/r1.3', role: 'backend', seat: 'backend-1', state: 'running' },
      updatedAt: '2026-12-07T10:02:00Z',
    });

    await waitFor(() => expect(screen.getByText('#1/dev/r1.3')).toBeInTheDocument());
    expect(screen.getByText('#1/dev/r1.2')).toBeInTheDocument();
    expect(screen.getByText('#1/dev/r1')).toBeInTheDocument();
  });
});

describe('what a job row shows', () => {
  it('shows the effort, the runtime, the branch and the short head', async () => {
    stubDaemon([
      job(1, { state: 'done', effort: 'high', branch: 'kanban/1', head: 'abcdef1234567', result: 'Shipped' }),
    ]);
    open();

    const item = (await screen.findByText('#1/dev/r1')).closest('li')!;

    expect(detail(item, 'Effort')).toBe('high');
    expect(detail(item, 'Runtime')).toBe('process');
    expect(detail(item, 'Branch')).toBe('kanban/1');
    expect(detail(item, 'Head')).toBe('abcdef1');
    expect(item).not.toHaveTextContent('abcdef12');
    expect(screen.getByTitle('abcdef1234567')).toBeInTheDocument();
  });

  it('shows the image of a docker job and leaves out what it does not have', async () => {
    stubDaemon([job(1, { state: 'queued', runtime: 'docker', image: 'rust:1.98' })]);
    open();

    const item = (await screen.findByText('#1/dev/r1')).closest('li')!;

    expect(detail(item, 'Runtime')).toBe('docker');
    expect(detail(item, 'Image')).toBe('rust:1.98');
    expect(detail(item, 'Effort')).toBeUndefined();
    expect(detail(item, 'Branch')).toBeUndefined();
    expect(detail(item, 'Head')).toBeUndefined();
  });
});

describe('why a queued job waits', () => {
  const noDocker = { kind: 'no_runtime', runtime: 'docker', message: 'No connected runner offers docker' } as const;
  const busy = { kind: 'seats_busy', role: 'backend', seats: 1, message: 'All 1 backend seat is busy' } as const;

  it('shows the reason the daemon sent with the job', async () => {
    stubDaemon([job(1, { state: 'queued', waiting: noDocker })]);
    open();

    const item = (await screen.findByText('#1/dev/r1')).closest('li')!;

    expect(detail(item, 'Waiting')).toBe('No connected runner offers docker');
  });

  it('follows the live queue, which wins over the reason the list loaded with', async () => {
    stubDaemon([job(1, { state: 'queued', waiting: noDocker })]);
    vi.stubGlobal(
      'fetch',
      vi.fn(async (path: string) =>
        path.startsWith('/api/queue')
          ? jsonResponse({ waiting: [{ job_id: 1, ticket_id: 1, reason: busy }] })
          : jsonResponse({ items: [job(1, { state: 'queued', waiting: noDocker })], next_before: null }),
      ),
    );
    open();

    const item = (await screen.findByText('#1/dev/r1')).closest('li')!;
    expect(detail(item, 'Waiting')).toBe('No connected runner offers docker');

    await queue.load();

    await waitFor(() => expect(detail(item, 'Waiting')).toBe('All 1 backend seat is busy'));
  });

  it('is not shown for a job that is no longer queued', async () => {
    stubDaemon([job(1, { state: 'running', seat: 'backend-1' })]);
    open();

    const item = (await screen.findByText('#1/dev/r1')).closest('li')!;

    expect(detail(item, 'Waiting')).toBeUndefined();
  });
});
