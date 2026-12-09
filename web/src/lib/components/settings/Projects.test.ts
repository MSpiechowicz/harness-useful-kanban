import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse } from '$lib/testing/fixtures';

import Data from './Data.svelte';
import Projects from './Projects.svelte';

afterEach(() => {
  vi.unstubAllGlobals();
});

const PLAIN: Record<string, unknown> = {
  repo: '/home/me/app',
  base_ref: 'HEAD',
  remote: 'origin',
  base_branch: 'main',
  secrets: ['op://Dev/app-db/url'],
  forge: 'plain',
  config_file: '/home/me/.config/harness/config.toml',
};

/** Stubs fetch: GET /api/project answers `project`, everything else records the call and answers `answer`. */
function stubFetch(project: Record<string, unknown>, answer: (method: string, path: string, body: unknown) => Response) {
  return vi.fn(async (path: string, init?: RequestInit) => {
    if (path === '/api/project' && init?.method === 'GET') {
      return jsonResponse(project);
    }

    return answer(init?.method ?? 'GET', path, init?.body ? JSON.parse(init.body as string) : undefined);
  });
}

describe('Projects settings', () => {
  it('shows the project in editable fields, secrets as names only', async () => {
    vi.stubGlobal('fetch', stubFetch(PLAIN, () => jsonResponse({ error: 'not-found', message: 'no stub' }, 404)));

    render(Projects);

    expect(await screen.findByLabelText('Path')).toHaveValue('/home/me/app');
    expect(screen.getByLabelText('Base ref')).toHaveValue('HEAD');
    expect(screen.getByLabelText('Remote')).toHaveValue('origin');
    expect(screen.getByLabelText('Base branch')).toHaveValue('main');
    expect(screen.getByLabelText('Declared')).toHaveValue('op://Dev/app-db/url');
    expect(screen.getByRole('combobox', { name: 'Provider' })).toHaveTextContent(/plain git/i);
    expect(screen.getByText('/home/me/.config/harness/config.toml')).toBeInTheDocument();
    expect(screen.getByText(/lives in the daemon's database/i)).toBeInTheDocument();
    // The plain forge takes no forge keys, so they are not shown.
    expect(screen.queryByLabelText('Repository slug')).not.toBeInTheDocument();
  });

  it('copies the config file path', async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal('navigator', { clipboard: { writeText } });
    vi.stubGlobal('fetch', stubFetch(PLAIN, () => jsonResponse({ error: 'not-found', message: 'no stub' }, 404)));

    render(Projects);

    await fireEvent.click(await screen.findByRole('button', { name: 'Copy config file path' }));

    expect(writeText).toHaveBeenCalledWith('/home/me/.config/harness/config.toml');
  });

  it('shows the defaults when no repo is set', async () => {
    vi.stubGlobal(
      'fetch',
      stubFetch({ ...PLAIN, repo: null, secrets: [], config_file: null }, () =>
        jsonResponse({ error: 'not-found', message: 'no stub' }, 404),
      ),
    );

    render(Projects);

    expect(await screen.findByLabelText('Path')).toHaveValue('');
    expect(screen.getByLabelText('Declared')).toHaveValue('');
    expect(screen.getByText(/none — the defaults apply/i)).toBeInTheDocument();
  });

  it('shows the github forge settings, the token as a reference only', async () => {
    vi.stubGlobal(
      'fetch',
      stubFetch(
        {
          ...PLAIN,
          forge: 'github',
          slug: 'me/app',
          token: 'env://GITHUB_TOKEN',
          api: 'https://github.example.com/api/v3',
          reviewers: ['alice'],
          webhook_secret: 'env://HOOK',
        },
        () => jsonResponse({ error: 'not-found', message: 'no stub' }, 404),
      ),
    );

    render(Projects);

    expect(await screen.findByRole('combobox', { name: 'Provider' })).toHaveTextContent('GitHub');
    expect(screen.getByLabelText('Repository slug')).toHaveValue('me/app');
    expect(screen.getByLabelText('Token')).toHaveValue('env://GITHUB_TOKEN');
    expect(screen.getByLabelText('API base')).toHaveValue('https://github.example.com/api/v3');
    expect(screen.getByLabelText('Approvers')).toHaveValue('alice');
    expect(screen.getByLabelText('Webhook secret')).toHaveValue('env://HOOK');
    expect(screen.getByText(/opens a PR/i)).toBeInTheDocument();
  });

  it('saves through PUT /api/project and shows the notice', async () => {
    const calls: { method: string; path: string; body: unknown }[] = [];
    const fetchMock = stubFetch(PLAIN, (method, path, body) => {
      calls.push({ method, path, body });
      return jsonResponse({ ...PLAIN, base_ref: 'v9' });
    });
    vi.stubGlobal('fetch', fetchMock);

    render(Projects);

    await fireEvent.input(await screen.findByLabelText('Base ref'), { target: { value: 'v9' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save project' }));

    await screen.findByText(/Saved\. It applies without a restart/i);
    expect(calls).toEqual([
      {
        method: 'PUT',
        path: '/api/project',
        body: {
          repo: '/home/me/app',
          base_ref: 'v9',
          remote: 'origin',
          base_branch: 'main',
          secrets: ['op://Dev/app-db/url'],
          forge: 'plain',
        },
      },
    ]);
    // The form follows the daemon's answer.
    expect(screen.getByLabelText('Base ref')).toHaveValue('v9');
  });

  it('sends the forge keys only for an API forge', async () => {
    const calls: { method: string; path: string; body: Record<string, unknown> }[] = [];
    vi.stubGlobal(
      'fetch',
      stubFetch(
        { ...PLAIN, forge: 'github', slug: 'me/app', token: 'env://GITHUB_TOKEN', api: 'https://api.github.com', reviewers: ['alice'] },
        (method, path, body) => {
          calls.push({ method, path, body: body as Record<string, unknown> });
          return jsonResponse({ ...PLAIN, forge: 'github', slug: 'me/app', token: 'env://GITHUB_TOKEN', api: 'https://api.github.com', reviewers: ['alice'] });
        },
      ),
    );

    render(Projects);

    await fireEvent.input(await screen.findByLabelText('Approvers'), { target: { value: 'alice, bob' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save project' }));

    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0].body).toMatchObject({ forge: 'github', slug: 'me/app', token: 'env://GITHUB_TOKEN', reviewers: ['alice', 'bob'] });
  });

  it('shows the daemon’s 400 message when the project is refused', async () => {
    vi.stubGlobal(
      'fetch',
      stubFetch(PLAIN, (method) =>
        method === 'PUT'
          ? jsonResponse({ error: 'invalid', message: '`project.repo` must be an absolute path, not `app`' }, 400)
          : jsonResponse({ error: 'not-found', message: 'no stub' }, 404),
      ),
    );

    render(Projects);

    await fireEvent.input(await screen.findByLabelText('Path'), { target: { value: 'app' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save project' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('`project.repo` must be an absolute path');
    // Nothing was applied: the field keeps the edit, the saved values are untouched.
    expect(screen.getByLabelText('Base ref')).toHaveValue('HEAD');
  });

  it('discards unsaved changes', async () => {
    vi.stubGlobal('fetch', stubFetch(PLAIN, () => jsonResponse({ error: 'not-found', message: 'no stub' }, 404)));

    render(Projects);

    const baseRef = await screen.findByLabelText('Base ref');
    await fireEvent.input(baseRef, { target: { value: 'v9' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Discard changes' }));

    expect(screen.getByLabelText('Base ref')).toHaveValue('HEAD');
  });

  it('imports the [project] table from the config file again', async () => {
    const calls: { method: string; path: string }[] = [];
    vi.stubGlobal(
      'fetch',
      stubFetch(PLAIN, (method, path) => {
        calls.push({ method, path });
        return jsonResponse({ ...PLAIN, base_ref: 'from-config' });
      }),
    );

    render(Projects);

    await screen.findByLabelText('Base ref');
    await fireEvent.click(screen.getByRole('button', { name: 'Import from config file' }));

    await screen.findByText(/Imported the \[project\] table/i);
    expect(calls).toEqual([{ method: 'POST', path: '/api/project/import' }]);
    expect(screen.getByLabelText('Base ref')).toHaveValue('from-config');
  });

  it('shows the forge keys once an API forge is picked', async () => {
    vi.stubGlobal('fetch', stubFetch(PLAIN, () => jsonResponse({ error: 'not-found', message: 'no stub' }, 404)));

    render(Projects);

    expect(await screen.findByRole('combobox', { name: 'Provider' })).toBeInTheDocument();
    expect(screen.queryByLabelText('Repository slug')).not.toBeInTheDocument();

    await fireEvent.click(screen.getByRole('combobox', { name: 'Provider' }));
    await fireEvent.click(await screen.findByRole('option', { name: 'GitHub' }));

    expect(await screen.findByLabelText('Repository slug')).toBeInTheDocument();
    expect(screen.getByLabelText('Token')).toBeInTheDocument();
  });
});

describe('Data settings', () => {
  const DATA = {
    data_dir: '/home/me/.local/share/harness-useful-kanban',
    database: '/home/me/.local/share/harness-useful-kanban/kanban.sqlite3',
    database_kind: 'local',
    database_reachable: true,
    token_file: '/home/me/.local/share/harness-useful-kanban/token',
    config_file: null,
    retention_days: null,
  };

  it('shows where the daemon keeps its files and the retention', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async (path: string) =>
        path === '/api/data'
          ? jsonResponse(DATA)
          : jsonResponse({ error: 'not-found', message: 'no stub' }, 404),
      ),
    );

    render(Data);

    await waitFor(() => expect(screen.getByText('/home/me/.local/share/harness-useful-kanban/kanban.sqlite3')).toBeInTheDocument());
    expect(screen.getByText('/home/me/.local/share/harness-useful-kanban/token')).toBeInTheDocument();
    expect(await screen.findByRole('combobox', { name: 'Activity log' })).toHaveTextContent(/keep forever/i);
    expect(screen.getByText(/append-only/i)).toBeInTheDocument();
  });

  it('offers the activity log as a JSON or CSV download', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async (path: string) =>
        path === '/api/data'
          ? jsonResponse(DATA)
          : jsonResponse({ error: 'not-found', message: 'no stub' }, 404),
      ),
    );

    render(Data);

    expect(await screen.findByRole('link', { name: 'JSON' })).toHaveAttribute('href', '/api/activity/export?format=json');
    expect(screen.getByRole('link', { name: 'CSV' })).toHaveAttribute('href', '/api/activity/export?format=csv');
  });

  it('saves the retention when it changes', async () => {
    const calls: { method: string; path: string; body: unknown }[] = [];
    vi.stubGlobal(
      'fetch',
      vi.fn(async (path: string, init?: RequestInit) => {
        if (path === '/api/data' && init?.method === 'GET') {
          return jsonResponse(DATA);
        }

        calls.push({
          method: init?.method ?? 'GET',
          path,
          body: init?.body ? JSON.parse(init.body as string) : undefined,
        });

        return jsonResponse({ ...DATA, retention_days: 30 });
      }),
    );

    render(Data);

    await fireEvent.click(await screen.findByRole('combobox', { name: 'Activity log' }));
    await fireEvent.click(await screen.findByRole('option', { name: '30 days' }));

    await waitFor(() =>
      expect(calls).toEqual([{ method: 'PUT', path: '/api/data', body: { retention_days: 30 } }]),
    );
    expect(await screen.findByRole('combobox', { name: 'Activity log' })).toHaveTextContent('30 days');
  });
});
