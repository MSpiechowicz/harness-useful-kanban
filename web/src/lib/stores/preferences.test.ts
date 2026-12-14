import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse, preferences as preferencesFixture } from '$lib/testing/fixtures';

import { preferences, readCachedBoardView } from './preferences.svelte';

beforeEach(() => {
  localStorage.clear();
  preferences.theme = 'system';
  preferences.boardView = 'classic';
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

  describe('board view', () => {
    it('is classic by default and for an unknown or missing value', async () => {
      expect(preferences.boardView).toBe('classic');

      vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ theme: 'light', board_view: 'hologram' })));
      await preferences.load();
      expect(preferences.boardView).toBe('classic');

      vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ theme: 'light' })));
      await preferences.load();
      expect(preferences.boardView).toBe('classic');
    });

    it('loads the saved view and caches it for the first paint', async () => {
      vi.stubGlobal('fetch', vi.fn(async () => jsonResponse(preferencesFixture({ board_view: 'reactor' }))));

      await preferences.load();

      expect(preferences.boardView).toBe('reactor');
      expect(localStorage.getItem('board-view')).toBe('reactor');
      expect(readCachedBoardView()).toBe('reactor');
    });

    it('ignores a corrupt cache', () => {
      localStorage.setItem('board-view', 'nope');

      expect(readCachedBoardView()).toBe('classic');
    });

    it('saves only the view, at once, and persists it', async () => {
      const fetchMock = vi.fn(async (_path: string, _init?: RequestInit) => jsonResponse(preferencesFixture({ board_view: 'reactor' })));
      vi.stubGlobal('fetch', fetchMock);

      const saving = preferences.setBoardView('reactor');

      expect(preferences.boardView).toBe('reactor');
      await saving;

      expect(JSON.parse(fetchMock.mock.calls[0][1]!.body as string)).toEqual({ board_view: 'reactor' });
      expect(localStorage.getItem('board-view')).toBe('reactor');
    });

    it.each([
      { firstStatus: 200, lastStatus: 503, expected: 'reactor' },
      { firstStatus: 503, lastStatus: 200, expected: 'classic' },
    ])('serializes overlapping switches with responses $firstStatus then $lastStatus', async ({ firstStatus, lastStatus, expected }) => {
      let finish!: (response: Response) => void;
      const pending = new Promise<Response>((resolve) => (finish = resolve));
      const save = vi.fn().mockReturnValueOnce(pending).mockResolvedValueOnce(
        lastStatus === 200 ? jsonResponse(preferencesFixture({ board_view: 'classic' })) : jsonResponse({ error: 'offline', message: 'Save unavailable' }, 503),
      );
      vi.stubGlobal('fetch', save);

      const first = preferences.setBoardView('reactor');
      const last = preferences.setBoardView('classic');
      await Promise.resolve();
      expect(save).toHaveBeenCalledTimes(1);
      expect(readCachedBoardView()).toBe('classic');
      finish(firstStatus === 200 ? jsonResponse(preferencesFixture({ board_view: 'reactor' })) : jsonResponse({ error: 'offline', message: 'Save unavailable' }, 503));
      await Promise.all([first, last]);

      expect(save.mock.calls.map(([, init]) => JSON.parse(init.body))).toEqual([{ board_view: 'reactor' }, { board_view: 'classic' }]);
      expect(preferences.boardView).toBe(expected);
      expect(readCachedBoardView()).toBe(expected);
      if (lastStatus === 200) expect(preferences.error).toBeNull();
      else expect(preferences.error).toBe('Save unavailable');
    });

    it('rolls consecutive rejected switches back to the last server-confirmed view', async () => {
      vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'unavailable' }, 503)));

      const first = preferences.setBoardView('reactor');
      const second = preferences.setBoardView('classic');
      await Promise.all([first, second]);

      expect(preferences.boardView).toBe('classic');
      expect(readCachedBoardView()).toBe('classic');
    });

    it('puts the previous view back when the save fails', async () => {
      vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'no' }, 500)));

      await preferences.setBoardView('reactor');

      expect(preferences.boardView).toBe('classic');
      expect(localStorage.getItem('board-view')).toBe('classic');
      expect(preferences.error).not.toBeNull();
    });
  });
});
