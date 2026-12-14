import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { Activity, Comment, Job, StationId, Ticket } from '$lib/api/types';
import { board } from '$lib/stores/board.svelte';
import { projects } from '$lib/stores/projects.svelte';
import { activity, badge, comment, job, jsonResponse, project, snapshot, ticket } from '$lib/testing/fixtures';

import TicketDetail from './TicketDetail.svelte';

interface Daemon {
  jobs: Job[];
  dispatch?: () => Response;
  cancel?: () => Response;
}

/** A daemon that answers the page's reads and records the writes. */
function stubDaemon(station: StationId, daemon: Daemon) {
  const current = ticket(1, station, { job: daemon.jobs[0] ? badge(daemon.jobs[0]) : null });
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path === '/api/jobs' && init?.method === 'POST') {
      return daemon.dispatch?.() ?? jsonResponse(job(9), 201);
    }
    if (path.endsWith('/cancel')) {
      return daemon.cancel?.() ?? jsonResponse(job(1, { state: 'cancelled' }));
    }
    if (path.includes('/comments')) {
      return jsonResponse({ items: [], next_after: null });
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

    return jsonResponse({ ...current, description: '', spec: '', acceptance: '', route: [], created_at: current.updated_at });
  });

  vi.stubGlobal('fetch', fetchMock);
  board.stations = snapshot([current]).stations;

  return fetchMock;
}

afterEach(() => {
  // Unmount first: resetting the board would otherwise re-run the panel's loads against the real fetch.
  cleanup();
  board.reset();
  projects.reset();
  vi.unstubAllGlobals();
});

function open() {
  return render(TicketDetail, { id: 1, onBack: () => {} });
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

/** What the daemon holds for ticket 1, for the page-level tests. Activity is oldest first here; the wire is newest first. */
interface Page {
  ticket?: Partial<Ticket>;
  activity: Activity[];
  /** Rows older than `activity`, oldest first; the newest page then has a `next_before`. */
  older?: Activity[];
  comments: Comment[];
  post?: (body: string) => Response;
}

function stubPage(page: Page, summary = ticket(1, 'dev', { round: 2, pr: { number: 7, url: 'https://forge.example/pr/7' } })) {
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    const url = new URL(path, 'http://daemon');

    if (url.pathname === '/api/tickets/1/comments' && init?.method === 'POST') {
      const body = (JSON.parse(String(init.body)) as { body: string }).body;

      return page.post?.(body) ?? jsonResponse(comment(99, { body }), 201);
    }
    if (url.pathname === '/api/tickets/1/comments') {
      const after = Number(url.searchParams.get('after') ?? 0);

      return jsonResponse({ items: page.comments.filter((item) => item.id > after), next_after: null });
    }
    if (url.pathname === '/api/tickets/1/activity') {
      if (url.searchParams.has('before')) {
        return jsonResponse({ items: [...(page.older ?? [])].reverse(), next_before: null });
      }

      const next = page.older?.[0]?.id ?? null;

      return jsonResponse({ items: [...page.activity].reverse(), next_before: next });
    }
    if (url.pathname === '/api/jobs') {
      return jsonResponse({ items: [], next_before: null });
    }

    return jsonResponse({
      ...summary,
      description: 'The **login** page is slow.',
      spec: 'Cache the session.\n\n<script>alert(1)</script>',
      acceptance: '- [ ] under 100ms',
      route: ['dev', 'review'],
      created_at: '2026-12-07T09:00:00Z',
      ...page.ticket,
    });
  });

  vi.stubGlobal('fetch', fetchMock);
  board.stations = snapshot([summary]).stations;

  return fetchMock;
}

const COMMENT_ROW = (id: number, commentId: number): Activity =>
  activity(id, { kind: 'comment.created', summary: 'Commented on #1', data: { comment_id: commentId } });

describe('TicketDetail page', () => {
  it('shows the title, id, status pill, pull request and the text sections as markdown', async () => {
    stubPage({ activity: [], comments: [] });
    open();

    expect(await screen.findByRole('heading', { level: 1 })).toHaveTextContent('Ticket 1 #1');
    expect(screen.getByText('Dev', { selector: '.chip' })).toBeInTheDocument();
    expect(screen.getAllByRole('link', { name: /PR #7/ })[0]).toHaveAttribute('href', 'https://forge.example/pr/7');

    expect((await screen.findByText('login')).tagName).toBe('STRONG');
    expect(screen.getByRole('heading', { name: 'Spec' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Acceptance' })).toBeInTheDocument();
    expect(screen.getByRole('checkbox', { name: 'Not done' })).toBeDisabled();
    expect(screen.getByText('Route', { selector: 'dt' })).toBeInTheDocument();
  });

  it('shows a pull request address that is not a web address as text, not as a link', async () => {
    stubPage({ activity: [], comments: [] }, ticket(1, 'dev', { pr: { number: 7, url: 'javascript:alert(1)' } }));
    open();

    expect(await screen.findByRole('heading', { level: 1 })).toHaveTextContent('Ticket 1 #1');
    expect(screen.getAllByText(/#7/)).not.toHaveLength(0);
    expect(screen.queryByRole('link', { name: /#7/ })).toBeNull();
    expect(document.querySelector('a[href^="javascript:"]')).toBeNull();
  });

  it('shows script text in the spec as text, not as markup', async () => {
    stubPage({ activity: [], comments: [] });
    const { container } = open();

    expect(await screen.findByText('<script>alert(1)</script>')).toBeInTheDocument();
    expect(container.querySelector('script')).toBeNull();
  });

  it('labels decisions in the ticket history as PM notes', async () => {
    stubPage({ activity: [COMMENT_ROW(1, 7)], comments: [comment(7, { kind: 'pm_note', body: 'Wait for tests.' })] });
    open();

    expect(await screen.findByText('PM note')).toBeInTheDocument();
    expect(screen.getByText('Wait for tests.')).toBeInTheDocument();
  });

  it('draws a comment row as a comment with its markdown body, and other events as one line', async () => {
    stubPage({
      activity: [activity(1, { summary: 'Created #1' }), COMMENT_ROW(2, 7)],
      comments: [comment(7, { actor: 'job#42', body: 'Found a **race**.' })],
    });
    open();

    const box = await screen.findByRole('article', { name: 'Comment by Job #42' });

    expect(within(box).getByText('race').tagName).toBe('STRONG');
    expect(screen.getByText('Created #1')).toBeInTheDocument();
  });

  it('lists the activity oldest first and loads older rows above on request', async () => {
    stubPage({
      activity: [activity(5, { summary: 'Fifth' }), activity(6, { summary: 'Sixth' })],
      older: [activity(3, { summary: 'Third' })],
      comments: [],
    });
    open();

    await screen.findByText('Sixth');
    await fireEvent.click(screen.getByRole('button', { name: 'Show older' }));
    await screen.findByText('Third');

    const order = screen.getAllByRole('listitem').map((item) => item.getAttribute('data-activity-id'));

    expect(order.filter(Boolean)).toEqual(['3', '5', '6']);
    expect(screen.queryByRole('button', { name: 'Show older' })).not.toBeInTheDocument();
  });

  it('posts a comment with the CSRF header and shows it at once', async () => {
    const page: Page = { activity: [], comments: [] };
    const fetchMock = stubPage(page);

    page.post = (body) => {
      const created = comment(8, { body });

      page.comments.push(created);
      page.activity.push(COMMENT_ROW(3, 8));

      return jsonResponse(created, 201);
    };

    open();
    const field = await screen.findByRole('textbox', { name: 'Add a comment' });
    const submit = screen.getByRole('button', { name: 'Comment' });

    expect(submit).toBeDisabled();

    await fireEvent.input(field, { target: { value: 'Looks `good`' } });
    await fireEvent.click(submit);

    const box = await screen.findByRole('article', { name: 'Comment by You' });

    expect(within(box).getByText('good').tagName).toBe('CODE');
    expect(field).toHaveValue('');
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/tickets/1/comments',
      expect.objectContaining({
        method: 'POST',
        body: '{"body":"Looks `good`"}',
        headers: expect.objectContaining({ 'X-Harness-Kanban': '1' }),
      }),
    );
  });

  it('submits with Ctrl+Enter and keeps the text when the daemon refuses', async () => {
    stubPage({
      activity: [],
      comments: [],
      post: () => jsonResponse({ error: 'invalid', message: 'comment is too long' }, 400),
    });
    open();

    const field = await screen.findByRole('textbox', { name: 'Add a comment' });

    await fireEvent.input(field, { target: { value: 'hello' } });
    await fireEvent.keyDown(field, { key: 'Enter', ctrlKey: true });

    expect(await screen.findByRole('alert')).toHaveTextContent('comment is too long');
    expect(field).toHaveValue('hello');
  });

  it('previews the comment as markdown without running markup', async () => {
    stubPage({ activity: [], comments: [] });
    const { container } = open();

    const field = await screen.findByRole('textbox', { name: 'Add a comment' });

    await fireEvent.input(field, { target: { value: '**bold** <img src=x onerror=alert(1)> [x](javascript:alert(1))' } });
    await fireEvent.click(screen.getByRole('tab', { name: 'Preview' }));

    const panel = screen.getByRole('tabpanel', { name: 'Preview' });

    expect(within(panel).getByText('bold').tagName).toBe('STRONG');
    expect(panel).toHaveTextContent('<img src=x onerror=alert(1)>');
    expect(container.querySelector('img')).toBeNull();
    expect(within(panel).queryByRole('link')).not.toBeInTheDocument();
    expect(screen.getByRole('tab', { name: 'Preview' })).toHaveAttribute('aria-selected', 'true');
  });

  it('adds a live comment event for this ticket and ignores one for another', async () => {
    const page: Page = { activity: [], comments: [] };

    stubPage(page);
    open();
    await screen.findByRole('heading', { level: 1 });

    page.comments.push(comment(11, { actor: 'mcp', body: 'From the PM' }));
    board.apply({ activity: COMMENT_ROW(20, 11), ticket: ticket(1, 'dev') });

    expect(await screen.findByText('From the PM')).toBeInTheDocument();

    board.apply({ activity: activity(21, { ticket_id: 2, summary: 'Elsewhere' }), ticket: null });
    expect(screen.queryByText('Elsewhere')).not.toBeInTheDocument();
  });

  it('does not list the same event twice when it arrives live and on reload', async () => {
    const page: Page = { activity: [activity(1, { summary: 'Created #1' })], comments: [] };

    stubPage(page);
    open();
    await screen.findByText('Created #1');

    const row = activity(2, { summary: 'Moved #1' });

    page.activity.push(row);
    board.apply({ activity: row, ticket: ticket(1, 'dev') });
    await screen.findByText('Moved #1');
    board.status = 'reconnecting';
    board.status = 'live';

    await waitFor(() => expect(screen.getAllByText('Moved #1')).toHaveLength(1));
  });

  it('reads the activity again when the stream comes back', async () => {
    const page: Page = { activity: [activity(1, { summary: 'Created #1' })], comments: [] };

    stubPage(page);
    board.status = 'reconnecting';
    open();
    await screen.findByText('Created #1');

    page.activity.push(activity(2, { summary: 'Missed while offline' }));
    board.status = 'live';

    expect(await screen.findByText('Missed while offline')).toBeInTheDocument();
  });
});

describe('TicketDetail project', () => {
  function stubProjectTicket() {
    const current = ticket(1, 'dev', { project: 2 });

    vi.stubGlobal(
      'fetch',
      vi.fn(async (path: string) => {
        if (path.includes('/comments')) {
          return jsonResponse({ items: [], next_after: null });
        }
        if (path.startsWith('/api/jobs?')) {
          return jsonResponse({ items: [], next_before: null });
        }
        if (path.endsWith('/activity')) {
          return jsonResponse({ items: [], next_before: null });
        }

        return jsonResponse({ ...current, description: '', spec: '', acceptance: '', route: [], created_at: current.updated_at });
      }),
    );
    board.stations = snapshot([current]).stations;
  }

  it('names the project in the header when the board has several projects', async () => {
    stubProjectTicket();
    projects.set([project(1, { name: 'app' }), project(2, { name: 'docs' })]);
    open();

    const header = (await screen.findByRole('heading', { level: 1 })).closest('header')!;

    expect(header).toHaveTextContent('docs');
  });

  it('does not name the project when there is only one', async () => {
    stubProjectTicket();
    projects.set([project(2, { name: 'docs' })]);
    open();

    const header = (await screen.findByRole('heading', { level: 1 })).closest('header')!;

    expect(header).not.toHaveTextContent('docs');
  });
});
