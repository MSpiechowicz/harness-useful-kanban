import { afterEach, describe, expect, it, vi } from 'vitest';

import { comment, job, jsonResponse, preferences, project, snapshot } from '$lib/testing/fixtures';
import { session } from '$lib/stores/session.svelte';

import { api, UnauthorizedError } from './client';

afterEach(() => {
  vi.unstubAllGlobals();
  session.state = 'unknown';
});

describe('api client', () => {
  it('reports signed out when the board answers 401', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'unauthorized', message: 'no' }, 401)));

    await expect(api.board()).rejects.toBeInstanceOf(UnauthorizedError);
    expect(session.state).toBe('signed-out');
  });

  it('reports signed in when the board answers 200', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse(snapshot())));

    await api.board();

    expect(session.state).toBe('signed-in');
  });

  it('sends the CSRF header on changes but not on reads', async () => {
    const fetchMock = vi.fn(async (_path: string, _init?: RequestInit) => jsonResponse(snapshot()));
    vi.stubGlobal('fetch', fetchMock);

    await api.board();
    await api.setPreferences({ theme: 'dark' });

    const [read, write] = fetchMock.mock.calls.map(([, init]) => init!);

    expect(read.headers).not.toHaveProperty('X-Harness-Kanban');
    expect(write.headers).toHaveProperty('X-Harness-Kanban', '1');
    expect(write.credentials).toBe('same-origin');
  });

  it('uploads an image as the raw body with its own content type and the CSRF header', async () => {
    const stored = { id: 7, url: '/api/attachments/7', content_type: 'image/png', size: 3 };
    const fetchMock = vi.fn(async (_path: string, _init?: RequestInit) => jsonResponse(stored, 201));
    vi.stubGlobal('fetch', fetchMock);
    const file = new Blob([new Uint8Array([1, 2, 3])], { type: 'image/png' });

    await expect(api.uploadAttachment(file)).resolves.toEqual(stored);

    const [path, init] = fetchMock.mock.calls[0];

    expect(path).toBe('/api/attachments');
    expect(init).toMatchObject({ method: 'POST', credentials: 'same-origin', body: file });
    expect(init!.headers).toEqual({ 'X-Harness-Kanban': '1', 'Content-Type': 'image/png' });
  });

  it('turns an upload refusal into an error with the daemon\'s message', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'too_large', message: 'Image is over 10 MiB.' }, 413)));

    await expect(api.uploadAttachment(new Blob(['x'], { type: 'image/png' }))).rejects.toMatchObject({
      status: 413,
      message: 'Image is over 10 MiB.',
    });
  });

  it('signs out through the session store', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => new Response(null, { status: 204 })));
    session.state = 'signed-in';

    await session.signOut();

    expect(session.state).toBe('signed-out');
  });

  it('lists a ticket\'s jobs, dispatches and cancels with the CSRF header on changes', async () => {
    const fetchMock = vi.fn(async (path: string, _init?: RequestInit) =>
      path.startsWith('/api/jobs?') ? jsonResponse({ items: [job(3)], next_before: null }) : jsonResponse(job(3), 201),
    );
    vi.stubGlobal('fetch', fetchMock);

    await expect(api.jobs({ ticket: 12 })).resolves.toEqual({ items: [job(3)], next_before: null });
    await api.dispatchJob(12);
    await api.cancelJob(3);

    const [list, dispatch, cancel] = fetchMock.mock.calls;

    expect(list[0]).toBe('/api/jobs?ticket=12');
    expect(list[1]!.headers).not.toHaveProperty('X-Harness-Kanban');
    expect(dispatch[0]).toBe('/api/jobs');
    expect(dispatch[1]).toMatchObject({ method: 'POST', body: JSON.stringify({ ticket: 12 }) });
    expect(dispatch[1]!.headers).toHaveProperty('X-Harness-Kanban', '1');
    expect(cancel[0]).toBe('/api/jobs/3/cancel');
    expect(cancel[1]).toMatchObject({ method: 'POST' });
    expect(cancel[1]!.headers).toHaveProperty('X-Harness-Kanban', '1');
  });

  it('reads a job\'s events after a cursor with a limit, as a plain read', async () => {
    const page = { items: [], next_after: null };
    const fetchMock = vi.fn(async (_path: string, _init?: RequestInit) => jsonResponse(page));
    vi.stubGlobal('fetch', fetchMock);

    await expect(api.jobEvents(4)).resolves.toEqual(page);
    await api.jobEvents(4, { after: 17, limit: 500 });

    const [plain, paged] = fetchMock.mock.calls;

    expect(plain[0]).toBe('/api/jobs/4/events');
    expect(paged[0]).toBe('/api/jobs/4/events?after=17&limit=500');
    expect(paged[1]!.headers).not.toHaveProperty('X-Harness-Kanban');
  });

  it('surfaces a 409 conflict message', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'conflict', message: 'job already open' }, 409)));

    await expect(api.dispatchJob(1)).rejects.toMatchObject({ status: 409, code: 'conflict', message: 'job already open' });
  });

  it('reads a ticket\'s comments, after the last one held', async () => {
    const fetchMock = vi.fn(async (_path: string, _init?: RequestInit) => jsonResponse({ items: [comment(8)], next_after: null }));
    vi.stubGlobal('fetch', fetchMock);

    await api.comments(1);
    const page = await api.comments(1, 7);

    expect(fetchMock.mock.calls.map(([path]) => path)).toEqual(['/api/tickets/1/comments', '/api/tickets/1/comments?after=7']);
    expect(page.items[0].id).toBe(8);
  });

  it('posts a comment with the CSRF header', async () => {
    const fetchMock = vi.fn(async (_path: string, _init?: RequestInit) => jsonResponse(comment(9, { body: 'Looks good' }), 201));
    vi.stubGlobal('fetch', fetchMock);

    const created = await api.addComment(1, 'Looks good');
    const [path, init] = fetchMock.mock.calls[0];

    expect(path).toBe('/api/tickets/1/comments');
    expect(init!.method).toBe('POST');
    expect(init!.headers).toHaveProperty('X-Harness-Kanban', '1');
    expect(JSON.parse(init!.body as string)).toEqual({ body: 'Looks good' });
    expect(created.id).toBe(9);
  });

  it('saves the theme alone, or with the column styles', async () => {
    const fetchMock = vi.fn(async (_path: string, _init?: RequestInit) => jsonResponse(preferences()));
    vi.stubGlobal('fetch', fetchMock);

    await api.setPreferences({ theme: 'light' });
    await api.setPreferences({ theme: 'light', columns: { dev: { icon: 'eye', color: 'blue' } } });

    const bodies = fetchMock.mock.calls.map(([, init]) => JSON.parse(init!.body as string));

    expect(bodies).toEqual([{ theme: 'light' }, { theme: 'light', columns: { dev: { icon: 'eye', color: 'blue' } } }]);
  });

  it('reads and writes projects through /api/projects, with the CSRF header on changes only', async () => {
    const fetchMock = vi.fn(async (_path: string, init?: RequestInit) =>
      init?.method === 'DELETE' ? new Response(null, { status: 204 }) : jsonResponse(init?.method === 'GET' ? [project(1)] : project(2), 200),
    );
    vi.stubGlobal('fetch', fetchMock);

    expect(await api.projects()).toEqual([project(1)]);
    await api.projectById(2);
    await api.createProject({ name: 'docs', repo: '/home/me/docs' });
    await api.updateProject(2, { name: 'docs2', repo: '/home/me/docs' });
    await expect(api.deleteProject(2)).resolves.toBeUndefined();

    const calls = fetchMock.mock.calls.map(([path, init]) => [path, init!.method, init!.body, init!.headers]);

    expect(calls.map(([path, method]) => `${method} ${path}`)).toEqual([
      'GET /api/projects',
      'GET /api/projects/2',
      'POST /api/projects',
      'PUT /api/projects/2',
      'DELETE /api/projects/2',
    ]);
    expect(JSON.parse(calls[2][2] as string)).toEqual({ name: 'docs', repo: '/home/me/docs' });
    expect(JSON.parse(calls[3][2] as string)).toEqual({ name: 'docs2', repo: '/home/me/docs' });
    expect(calls[0][3]).not.toHaveProperty('X-Harness-Kanban');
    for (const call of calls.slice(2)) {
      expect(call[3]).toHaveProperty('X-Harness-Kanban', '1');
    }
  });

  it('detects a project from a local folder through POST /api/projects/detect', async () => {
    const found = {
      name: 'app',
      repo: '/home/me/app',
      remote: 'origin',
      base_branch: 'main',
      base_ref: 'HEAD',
      forge: 'github',
      slug: 'me/app',
      token: 'env://GITHUB_TOKEN',
    };
    const fetchMock = vi.fn(async () => jsonResponse(found, 200));
    vi.stubGlobal('fetch', fetchMock);

    expect(await api.detectProject('/home/me/app')).toEqual(found);

    const [path, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];

    expect(path).toBe('/api/projects/detect');
    expect(init.method).toBe('POST');
    expect(JSON.parse(init.body as string)).toEqual({ repo: '/home/me/app' });
    expect(init.headers).toHaveProperty('X-Harness-Kanban', '1');
  });

  it('surfaces the 400 message of a folder that is not a git checkout', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'invalid', message: '/tmp/x is not a git checkout' }, 400)));

    await expect(api.detectProject('/tmp/x')).rejects.toMatchObject({ status: 400, message: '/tmp/x is not a git checkout' });
  });

  it('lists folders through POST /api/projects/folders, the home folder when no path is given', async () => {
    const listing = { path: '/home/me', git: false, entries: [{ name: 'app', path: '/home/me/app', git: true }], truncated: false };
    const fetchMock = vi.fn(async () => jsonResponse(listing, 200));
    vi.stubGlobal('fetch', fetchMock);

    expect(await api.listFolders()).toEqual(listing);
    await api.listFolders('/home/me/app');

    const calls = fetchMock.mock.calls as unknown as [string, RequestInit][];

    expect(calls.map(([path, init]) => `${init.method} ${path}`)).toEqual([
      'POST /api/projects/folders',
      'POST /api/projects/folders',
    ]);
    expect(JSON.parse(calls[0][1].body as string)).toEqual({});
    expect(JSON.parse(calls[1][1].body as string)).toEqual({ path: '/home/me/app' });
    expect(calls[0][1].headers).toHaveProperty('X-Harness-Kanban', '1');
  });

  it('surfaces the 409 message of deleting a project that tickets use', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'conflict', message: 'used by 2 tickets' }, 409)));

    await expect(api.deleteProject(1)).rejects.toMatchObject({ status: 409, message: 'used by 2 tickets' });
  });

  it('creates a ticket with the project only when one is given', async () => {
    const fetchMock = vi.fn(async (_path: string, _init?: RequestInit) => jsonResponse({}, 201));
    vi.stubGlobal('fetch', fetchMock);

    await api.createTicket('A', 'details', 3);
    await api.createTicket('B');

    const bodies = fetchMock.mock.calls.map(([, init]) => JSON.parse(init!.body as string));

    expect(bodies).toEqual([{ title: 'A', description: 'details', project: 3 }, { title: 'B' }]);
  });
});
