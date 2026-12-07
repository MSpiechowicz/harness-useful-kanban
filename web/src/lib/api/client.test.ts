import { afterEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse, snapshot } from '$lib/testing/fixtures';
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

  it('signs out through the session store', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => new Response(null, { status: 204 })));
    session.state = 'signed-in';

    await session.signOut();

    expect(session.state).toBe('signed-out');
  });
});
