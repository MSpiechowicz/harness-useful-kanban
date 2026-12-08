import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse, preferences as preferencesFixture } from '$lib/testing/fixtures';

import { preferences } from './preferences.svelte';

beforeEach(() => {
  localStorage.clear();
  preferences.theme = 'system';
  preferences.resetColumns();
  preferences.error = null;
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('preferences store', () => {
  it('loads the theme and the restyled columns', async () => {
    const columns = { dev: { icon: 'eye', color: 'blue' } };
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse(preferencesFixture({ theme: 'dark', columns }))));

    await preferences.load();

    expect(preferences.theme).toBe('dark');
    expect(preferences.styleOf('dev')).toEqual({ icon: 'eye', color: 'blue' });
    expect(preferences.styleOf('done')).toEqual({ icon: 'circle', color: 'green' });
  });

  it('copes with an answer that has no columns', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ theme: 'light' })));

    await preferences.load();

    expect(preferences.columns).toEqual({});
  });

  it('sends only the theme when the theme changes', async () => {
    const fetchMock = vi.fn(async (_path: string, _init?: RequestInit) => jsonResponse(preferencesFixture()));
    vi.stubGlobal('fetch', fetchMock);
    preferences.columns = { dev: { icon: 'eye', color: 'blue' } };

    await preferences.setTheme('dark');

    expect(JSON.parse(fetchMock.mock.calls[0][1]!.body as string)).toEqual({ theme: 'dark' });
  });

  it('restyles a column at once and sends the theme with every column override', async () => {
    let finish: (response: Response) => void = () => {};
    const fetchMock = vi.fn((_path: string, _init?: RequestInit) => new Promise<Response>((resolve) => (finish = resolve)));
    vi.stubGlobal('fetch', fetchMock);

    const saving = preferences.setColumnStyle('dev', { icon: 'eye', color: 'blue' });

    expect(preferences.styleOf('dev')).toEqual({ icon: 'eye', color: 'blue' });

    await vi.waitFor(() => expect(fetchMock).toHaveBeenCalled());
    finish(jsonResponse(preferencesFixture()));
    await saving;

    expect(JSON.parse(fetchMock.mock.calls[0][1]!.body as string)).toEqual({
      theme: 'system',
      columns: { dev: { icon: 'eye', color: 'blue' } },
    });
  });

  it('puts the default back for null and restores the previous styles when saving fails', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse(preferencesFixture())));
    preferences.columns = { dev: { icon: 'eye', color: 'blue' } };

    await preferences.setColumnStyle('dev', null);

    expect(preferences.columns).toEqual({});

    await preferences.setColumnStyle('dev', { icon: 'eye', color: 'blue' });
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'internal', message: 'boom' }, 500)));

    await preferences.setColumnStyle('dev', null);

    expect(preferences.columns).toEqual({ dev: { icon: 'eye', color: 'blue' } });
    expect(preferences.error).toBe('boom');
  });

  it('keeps a later edit when an earlier save fails', async () => {
    const answers = [jsonResponse({ error: 'internal', message: 'boom' }, 500), jsonResponse(preferencesFixture())];
    const fetchMock = vi.fn(async (_path: string, _init?: RequestInit) => answers.shift()!);
    vi.stubGlobal('fetch', fetchMock);

    const first = preferences.setColumnStyle('dev', { icon: 'eye', color: 'blue' });
    const second = preferences.setColumnStyle('done', { icon: 'archive', color: 'gray' });
    await Promise.all([first, second]);

    expect(preferences.columns).toEqual({ dev: { icon: 'eye', color: 'blue' }, done: { icon: 'archive', color: 'gray' } });
    expect(JSON.parse(fetchMock.mock.calls[1][1]!.body as string).columns).toEqual(preferences.columns);
    expect(preferences.error).toBeNull();
  });
});
