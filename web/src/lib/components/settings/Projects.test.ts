import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { projects } from '$lib/stores/projects.svelte';
import { jsonResponse, project } from '$lib/testing/fixtures';
import { chooseOption } from '$lib/testing/select';

import Data from './Data.svelte';
import Projects from './Projects.svelte';

afterEach(() => {
  projects.reset();
  vi.unstubAllGlobals();
});

const TOKEN_REF = 'env://GITHUB_TOKEN';

const PLAIN = project(1, {
  name: 'app',
  repo: '/home/me/app',
  secrets: ['op://Dev/app-db/url'],
  config_file: '/home/me/.config/harness/config.toml',
});

const CLONE = project(2, {
  name: 'widgets',
  clone: true,
  repo: null,
  forge: 'github',
  slug: 'acme/widgets',
  token: TOKEN_REF,
  api: 'https://github.example.com/api/v3',
  reviewers: ['alice'],
  webhook_secret: 'env://HOOK',
});

interface Call {
  method: string;
  path: string;
  body: unknown;
}

/** Stubs fetch: GET /api/projects answers `list`, everything else records the call and answers `answer`. */
function stubFetch(list: unknown[], answer: (call: Call) => Response = notFound) {
  const calls: Call[] = [];

  vi.stubGlobal(
    'fetch',
    vi.fn(async (path: string, init?: RequestInit) => {
      const method = init?.method ?? 'GET';

      if (path === '/api/projects' && method === 'GET') {
        return jsonResponse(list);
      }

      const call = { method, path, body: init?.body ? JSON.parse(init.body as string) : undefined };

      calls.push(call);

      return answer(call);
    }),
  );

  return calls;
}

function notFound(): Response {
  return jsonResponse({ error: 'not-found', message: 'no stub' }, 404);
}

describe('Projects settings', () => {
  it('lists the projects with their forge, slug or repo and a clone hint', async () => {
    stubFetch([PLAIN, CLONE]);

    render(Projects);

    const list = await screen.findByRole('region', { name: 'Project list' });
    const rows = within(list).getAllByRole('button');

    expect(rows).toHaveLength(2);
    expect(rows[0]).toHaveTextContent('app');
    expect(rows[0]).toHaveTextContent('/home/me/app');
    expect(rows[0]).toHaveTextContent('plain');
    expect(rows[0]).not.toHaveTextContent('clone');
    expect(rows[1]).toHaveTextContent('widgets');
    expect(rows[1]).toHaveTextContent('acme/widgets');
    expect(rows[1]).toHaveTextContent('github');
    expect(rows[1]).toHaveTextContent('clone');
  });

  it('opens the first project in the editor, secrets as names only', async () => {
    stubFetch([PLAIN, CLONE]);

    render(Projects);

    expect(await screen.findByLabelText('Name')).toHaveValue('app');
    expect(screen.getByLabelText('Path')).toHaveValue('/home/me/app');
    expect(screen.getByLabelText('Base ref')).toHaveValue('HEAD');
    expect(screen.getByLabelText('Remote')).toHaveValue('origin');
    expect(screen.getByLabelText('Base branch')).toHaveValue('main');
    expect(screen.getByLabelText('Declared')).toHaveValue('op://Dev/app-db/url');
    expect(screen.getByRole('combobox', { name: 'Provider' })).toHaveTextContent(/plain git/i);
    expect(screen.getByText('/home/me/.config/harness/config.toml')).toBeInTheDocument();
    expect(screen.getByText(/live in the daemon's database/i)).toBeInTheDocument();
    expect(screen.getByText(/leave it empty for a GitHub, Gitea or GitLab project/i)).toBeInTheDocument();
    // The plain forge takes no forge keys, so they are not shown.
    expect(screen.queryByLabelText('Repository slug')).not.toBeInTheDocument();
  });

  it('copies the config file path', async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal('navigator', { clipboard: { writeText } });
    stubFetch([PLAIN]);

    render(Projects);

    await fireEvent.click(await screen.findByRole('button', { name: 'Copy config file path' }));

    expect(writeText).toHaveBeenCalledWith('/home/me/.config/harness/config.toml');
  });

  it('shows empty fields and no config file for a project without a repo', async () => {
    stubFetch([{ ...PLAIN, repo: null, secrets: [], config_file: null }]);

    render(Projects);

    expect(await screen.findByLabelText('Path')).toHaveValue('');
    expect(screen.getByLabelText('Declared')).toHaveValue('');
    expect(screen.queryByText('Config file')).not.toBeInTheDocument();
  });

  it('shows an empty list with a prompt when there are no projects', async () => {
    stubFetch([]);

    render(Projects);

    expect(await screen.findByText(/No projects yet/i)).toBeInTheDocument();
    expect(screen.queryByLabelText('Name')).not.toBeInTheDocument();
  });

  it('selects another project and shows its forge settings, the token as a reference only', async () => {
    stubFetch([PLAIN, CLONE]);

    render(Projects);

    await fireEvent.click(await screen.findByRole('button', { name: /widgets/ }));

    expect(screen.getByLabelText('Name')).toHaveValue('widgets');
    expect(screen.getByLabelText('Path')).toHaveValue('');
    expect(screen.getByRole('combobox', { name: 'Provider' })).toHaveTextContent('GitHub');
    expect(screen.getByLabelText('Repository slug')).toHaveValue('acme/widgets');
    expect(screen.getByLabelText('Token')).toHaveValue(TOKEN_REF);
    expect(screen.getByLabelText('API base')).toHaveValue('https://github.example.com/api/v3');
    expect(screen.getByLabelText('Approvers')).toHaveValue('alice');
    expect(screen.getByLabelText('Webhook secret')).toHaveValue('env://HOOK');
    expect(screen.getByText(/opens a PR/i)).toBeInTheDocument();
  });

  it('saves through PUT /api/projects/{id}, name included, and shows the notice', async () => {
    const calls = stubFetch([PLAIN, CLONE], () => jsonResponse({ ...PLAIN, name: 'app2', base_ref: 'v9' }));

    render(Projects);

    await fireEvent.input(await screen.findByLabelText('Name'), { target: { value: 'app2' } });
    await fireEvent.input(screen.getByLabelText('Base ref'), { target: { value: 'v9' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save project' }));

    await screen.findByText(/Saved\. It applies without a restart/i);
    expect(
      screen
        .getAllByRole('status')
        .map((element) => element.textContent)
        .join(' '),
    ).toMatch(/reads its project.s repo and base when a runner takes it/i);
    expect(screen.queryByText(/keeps what it was queued with/i)).not.toBeInTheDocument();
    expect(calls).toEqual([
      {
        method: 'PUT',
        path: '/api/projects/1',
        body: {
          name: 'app2',
          repo: '/home/me/app',
          base_ref: 'v9',
          remote: 'origin',
          base_branch: 'main',
          secrets: ['op://Dev/app-db/url'],
          forge: 'plain',
        },
      },
    ]);
    // The form and the list follow the daemon's answer, and the board-wide list too.
    expect(screen.getByLabelText('Base ref')).toHaveValue('v9');
    expect(screen.getByRole('button', { name: /app2/ })).toBeInTheDocument();
    expect(projects.list.map((item) => item.name)).toEqual(['app2', 'widgets']);
  });

  it('sends the forge keys only for an API forge', async () => {
    const calls = stubFetch([CLONE], () => jsonResponse(CLONE));

    render(Projects);

    await fireEvent.input(await screen.findByLabelText('Approvers'), { target: { value: 'alice, bob' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save project' }));

    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0].path).toBe('/api/projects/2');
    expect(calls[0].body).toMatchObject({
      name: 'widgets',
      repo: null,
      forge: 'github',
      slug: 'acme/widgets',
      token: TOKEN_REF,
      reviewers: ['alice', 'bob'],
    });
  });

  it('shows the forge keys once an API forge is picked', async () => {
    stubFetch([PLAIN]);

    render(Projects);

    expect(await screen.findByRole('combobox', { name: 'Provider' })).toBeInTheDocument();
    expect(screen.queryByLabelText('Repository slug')).not.toBeInTheDocument();

    await chooseOption('Provider', 'GitHub');

    expect(await screen.findByLabelText('Repository slug')).toBeInTheDocument();
    expect(screen.getByLabelText('Token')).toBeInTheDocument();
  });

  it('shows the daemon’s 400 message when the project is refused', async () => {
    stubFetch([PLAIN], ({ method }) =>
      method === 'PUT'
        ? jsonResponse({ error: 'invalid', message: '`project.repo` must be an absolute path, not `app`' }, 400)
        : notFound(),
    );

    render(Projects);

    await fireEvent.input(await screen.findByLabelText('Path'), { target: { value: 'app' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save project' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('`project.repo` must be an absolute path');
    // Nothing was applied: the field keeps the edit, the saved values are untouched.
    expect(screen.getByLabelText('Base ref')).toHaveValue('HEAD');
    expect(screen.getByLabelText('Path')).toHaveValue('app');
  });

  it('discards unsaved changes', async () => {
    stubFetch([PLAIN]);

    render(Projects);

    await fireEvent.input(await screen.findByLabelText('Base ref'), { target: { value: 'v9' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Discard changes' }));

    expect(screen.getByLabelText('Base ref')).toHaveValue('HEAD');
  });

  it('keeps unsaved edits from being lost by selecting another project', async () => {
    stubFetch([PLAIN, CLONE]);

    render(Projects);

    await fireEvent.input(await screen.findByLabelText('Name'), { target: { value: 'renamed' } });

    expect(screen.getByRole('button', { name: /widgets/ })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'New project' })).toBeDisabled();
  });

  it('creates a project through POST /api/projects and selects it', async () => {
    const created = project(3, { name: 'docs', repo: '/home/me/docs' });
    const calls = stubFetch([PLAIN], () => jsonResponse(created, 201));

    render(Projects);

    await screen.findByLabelText('Name');
    await fireEvent.click(screen.getByRole('button', { name: 'New project' }));

    expect(screen.getByLabelText('Name')).toHaveValue('');
    expect(screen.getByLabelText('Path')).toHaveValue('');
    expect(screen.queryByRole('button', { name: 'Delete project' })).not.toBeInTheDocument();

    await fireEvent.input(screen.getByLabelText('Name'), { target: { value: 'docs' } });
    await fireEvent.input(screen.getByLabelText('Path'), { target: { value: '/home/me/docs' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create project' }));

    await screen.findByText(/Created docs/);
    expect(calls).toEqual([
      {
        method: 'POST',
        path: '/api/projects',
        body: {
          name: 'docs',
          repo: '/home/me/docs',
          base_ref: 'HEAD',
          remote: 'origin',
          base_branch: 'main',
          secrets: [],
          forge: 'plain',
        },
      },
    ]);
    // The new project joins the list, is the one being edited, and reaches the board-wide list.
    expect(screen.getByRole('button', { name: /docs/ })).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByLabelText('Name')).toHaveValue('docs');
    expect(projects.list.map((item) => item.id)).toEqual([1, 3]);
  });

  it('creates a clone project: an API forge without a path', async () => {
    const calls = stubFetch([PLAIN], () => jsonResponse({ ...CLONE, id: 4 }, 201));

    render(Projects);

    await screen.findByLabelText('Name');
    await fireEvent.click(screen.getByRole('button', { name: 'New project' }));
    await chooseOption('Provider', 'GitHub');
    await fireEvent.input(screen.getByLabelText('Repository slug'), { target: { value: 'acme/widgets' } });
    await fireEvent.input(screen.getByLabelText('Token'), { target: { value: TOKEN_REF } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create project' }));

    await waitFor(() => expect(calls.length).toBe(1));
    // The name was left out: the daemon names it.
    expect(calls[0].body).toEqual({
      repo: null,
      base_ref: 'HEAD',
      remote: 'origin',
      base_branch: 'main',
      secrets: [],
      forge: 'github',
      slug: 'acme/widgets',
      token: TOKEN_REF,
      reviewers: [],
    });
    expect(await screen.findByRole('button', { name: /widgets/ })).toHaveTextContent('clone');
  });

  it('shows the daemon’s message when a new project is refused and keeps the form', async () => {
    stubFetch([PLAIN], () => jsonResponse({ error: 'invalid', message: 'the project name `app` is taken' }, 400));

    render(Projects);

    await screen.findByLabelText('Name');
    await fireEvent.click(screen.getByRole('button', { name: 'New project' }));
    await fireEvent.input(screen.getByLabelText('Name'), { target: { value: 'app' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create project' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('the project name `app` is taken');
    expect(screen.getByLabelText('Name')).toHaveValue('app');
    expect(screen.getByRole('button', { name: 'Create project' })).toBeInTheDocument();
  });

  it('cancels a new project', async () => {
    stubFetch([PLAIN, CLONE]);

    render(Projects);

    await screen.findByLabelText('Name');
    await fireEvent.click(screen.getByRole('button', { name: 'New project' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));

    expect(screen.getByLabelText('Name')).toHaveValue('app');
  });

  it('asks in the page before deleting, then deletes through DELETE /api/projects/{id}', async () => {
    const confirm = vi.fn(() => true);
    vi.stubGlobal('confirm', confirm);
    const calls = stubFetch([PLAIN, CLONE], () => new Response(null, { status: 204 }));

    render(Projects);

    await screen.findByLabelText('Name');
    await fireEvent.click(screen.getByRole('button', { name: 'Delete project' }));

    // Nothing is sent until the in-page confirmation.
    expect(screen.getByText('Delete app?')).toBeInTheDocument();
    expect(calls).toEqual([]);

    await fireEvent.click(screen.getByRole('button', { name: 'Yes, delete project' }));

    await screen.findByText('Deleted app.');
    expect(calls).toEqual([{ method: 'DELETE', path: '/api/projects/1', body: undefined }]);
    expect(confirm).not.toHaveBeenCalled();
    // The other project is edited now, and the board-wide list lost the deleted one.
    expect(screen.getByLabelText('Name')).toHaveValue('widgets');
    expect(screen.queryByRole('button', { name: /^app/ })).not.toBeInTheDocument();
    expect(projects.list.map((item) => item.id)).toEqual([2]);
  });

  it('backs out of the delete confirmation', async () => {
    const calls = stubFetch([PLAIN]);

    render(Projects);

    await screen.findByLabelText('Name');
    await fireEvent.click(screen.getByRole('button', { name: 'Delete project' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Keep it' }));

    expect(screen.getByRole('button', { name: 'Delete project' })).toBeInTheDocument();
    expect(calls).toEqual([]);
  });

  it('shows the daemon’s 409 text when tickets still use the project', async () => {
    stubFetch([PLAIN, CLONE], () =>
      jsonResponse({ error: 'conflict', message: 'project `app` is used by 3 tickets' }, 409),
    );

    render(Projects);

    await screen.findByLabelText('Name');
    await fireEvent.click(screen.getByRole('button', { name: 'Delete project' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Yes, delete project' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('project `app` is used by 3 tickets');
    // The project stays, and the confirmation is gone.
    expect(screen.getByRole('button', { name: /app/ })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Delete project' })).toBeInTheDocument();
    expect(projects.list).toEqual([]);
  });

  it('imports the [project] table from the config file again into the default project', async () => {
    const calls = stubFetch([PLAIN], () => jsonResponse({ ...PLAIN, base_ref: 'from-config' }));

    render(Projects);

    await screen.findByLabelText('Base ref');
    await fireEvent.click(screen.getByRole('button', { name: 'Import from config file' }));

    await screen.findByText(/Imported the \[project\] table/i);
    expect(calls).toEqual([{ method: 'POST', path: '/api/project/import', body: {} }]);
    expect(screen.getByLabelText('Base ref')).toHaveValue('from-config');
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
