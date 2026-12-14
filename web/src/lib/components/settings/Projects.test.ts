import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { ProjectInfo } from '$lib/api/types';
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

/** Opens the collapsed "Advanced" section (base ref, remote, secrets, API base, approvers). */
async function openAdvanced(): Promise<void> {
  await fireEvent.click(await screen.findByRole('button', { name: /^Advanced/ }));
}

function notFound(): Response {
  return jsonResponse({ error: 'not-found', message: 'no stub' }, 404);
}

describe('Projects settings', () => {
  async function openPicker() {
    await fireEvent.click(await screen.findByRole('button', { name: /^Project:/ }));

    return within(await screen.findByRole('listbox', { name: 'Projects' }));
  }

  it('shows the edited project in a dropdown that lists each with its forge, slug or repo and a clone hint', async () => {
    stubFetch([PLAIN, CLONE]);

    render(Projects);

    const trigger = await screen.findByRole('button', { name: 'Project: app' });

    expect(trigger).toHaveTextContent('/home/me/app');
    expect(trigger).toHaveTextContent('Plain git');

    const list = await openPicker();
    const options = list.getAllByRole('option');

    expect(options).toHaveLength(2);
    expect(options[0]).toHaveAttribute('aria-selected', 'true');
    expect(options[0]).toHaveTextContent('Plain git');
    expect(options[0]).not.toHaveTextContent('cloned by runner');
    expect(options[1]).toHaveTextContent('acme/widgets');
    expect(options[1]).toHaveTextContent('GitHub');
    expect(options[1]).toHaveTextContent('cloned by runner');
  });

  it('filters by name, slug or folder as you type and picks with Enter', async () => {
    stubFetch([PLAIN, CLONE, project(3, { name: 'docs', repo: '/srv/manuals' })]);

    render(Projects);

    const list = await openPicker();
    const search = screen.getByRole('combobox', { name: 'Search projects' });

    expect(search).toHaveFocus();

    await fireEvent.input(search, { target: { value: 'ACME wid' } });
    expect(list.getAllByRole('option').map((option) => option.textContent)).toEqual([
      expect.stringContaining('widgets'),
    ]);

    await fireEvent.input(search, { target: { value: 'manuals' } });
    expect(list.getAllByRole('option')).toHaveLength(1);

    await fireEvent.keyDown(search, { key: 'Enter' });

    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Project: docs' })).toBeInTheDocument();
    expect(screen.getByLabelText('Name')).toHaveValue('docs');
  });

  it('says when nothing matches, moves with the arrows and closes on Escape', async () => {
    stubFetch([PLAIN, CLONE]);

    render(Projects);

    await openPicker();
    const search = screen.getByRole('combobox', { name: 'Search projects' });

    await fireEvent.input(search, { target: { value: 'zzz' } });
    expect(screen.getByText(/No project matches/)).toBeInTheDocument();

    await fireEvent.input(search, { target: { value: '' } });
    await fireEvent.keyDown(search, { key: 'ArrowDown' });
    expect(search).toHaveAttribute('aria-activedescendant', screen.getAllByRole('option')[1].id);

    await fireEvent.keyDown(search, { key: 'Escape' });
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Project: app' })).toHaveFocus();
  });

  it('keeps the dropdown shut while the project has unsaved changes', async () => {
    stubFetch([PLAIN, CLONE]);

    render(Projects);

    await fireEvent.input(await screen.findByLabelText('Name'), { target: { value: 'changed' } });

    expect(screen.getByRole('button', { name: /^Project:/ })).toBeDisabled();
  });

  it('says there is no local folder for a project without a slug or repo', async () => {
    stubFetch([{ ...CLONE, slug: undefined }]);

    render(Projects);

    expect(await screen.findByRole('button', { name: /^Project: widgets/ })).toHaveTextContent('No local folder');
  });

  it('opens the first project in the editor, secrets as names only', async () => {
    stubFetch([PLAIN, CLONE]);

    render(Projects);

    expect(await screen.findByLabelText('Name')).toHaveValue('app');
    expect(screen.getByLabelText('Path')).toHaveValue('/home/me/app');
    expect(screen.getByLabelText('Base branch')).toHaveValue('main');
    // The rarely changed fields wait behind "Advanced".
    expect(screen.queryByLabelText('Base ref')).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Declared')).not.toBeInTheDocument();

    await openAdvanced();

    expect(screen.getByLabelText('Base ref')).toHaveValue('HEAD');
    expect(screen.getByLabelText('Remote')).toHaveValue('origin');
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
    await openAdvanced();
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

    await fireEvent.click((await openPicker()).getByRole('option', { name: /widgets/ }));

    expect(screen.getByLabelText('Name')).toHaveValue('widgets');
    expect(screen.getByLabelText('Path')).toHaveValue('');
    expect(screen.getByRole('combobox', { name: 'Provider' })).toHaveTextContent('GitHub');
    expect(screen.getByLabelText('Repository slug')).toHaveValue('acme/widgets');
    expect(screen.getByLabelText('Token')).toHaveValue(TOKEN_REF);

    await openAdvanced();

    expect(screen.getByLabelText('API base')).toHaveValue('https://github.example.com/api/v3');
    expect(screen.getByLabelText('Approvers')).toHaveValue('alice');
    expect(screen.getByLabelText('Webhook secret')).toHaveValue('env://HOOK');
    expect(screen.getByText(/opens a PR/i)).toBeInTheDocument();
  });

  it('saves through PUT /api/projects/{id}, name included, and shows the notice', async () => {
    const calls = stubFetch([PLAIN, CLONE], () => jsonResponse({ ...PLAIN, name: 'app2', base_ref: 'v9' }));

    render(Projects);

    await fireEvent.input(await screen.findByLabelText('Name'), { target: { value: 'app2' } });
    await openAdvanced();
    await fireEvent.input(screen.getByLabelText('Base ref'), { target: { value: 'v9' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));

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

  it('defaults existing GitHub projects to solo approval and saves an explicit opt-out', async () => {
    const solo = { ...CLONE, reviewers: [] };
    const calls = stubFetch([solo], () => jsonResponse({ ...solo, solo_approval: false }));
    render(Projects);
    await openAdvanced();
    const checkbox = await screen.findByLabelText('Solo approval');
    expect(checkbox).toBeChecked();
    await fireEvent.click(checkbox);
    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(calls[0]?.body).toMatchObject({ solo_approval: false }));
    expect(screen.getByLabelText('Solo approval')).not.toBeChecked();
  });

  it('sends the forge keys only for an API forge', async () => {
    const calls = stubFetch([CLONE], () => jsonResponse(CLONE));

    render(Projects);

    await openAdvanced();
    await fireEvent.input(await screen.findByLabelText('Approvers'), { target: { value: 'alice, bob' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));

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
    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('`project.repo` must be an absolute path');
    // Nothing was applied: the field keeps the edit, the saved values are untouched.
    await openAdvanced();
    expect(screen.getByLabelText('Base ref')).toHaveValue('HEAD');
    expect(screen.getByLabelText('Path')).toHaveValue('app');
  });

  it('discards unsaved changes', async () => {
    stubFetch([PLAIN]);

    render(Projects);

    await openAdvanced();
    await fireEvent.input(await screen.findByLabelText('Base ref'), { target: { value: 'v9' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Discard changes' }));

    expect(screen.getByLabelText('Base ref')).toHaveValue('HEAD');
  });

  it('keeps unsaved edits from being lost by selecting another project', async () => {
    stubFetch([PLAIN, CLONE]);

    render(Projects);

    await fireEvent.input(await screen.findByLabelText('Name'), { target: { value: 'renamed' } });

    expect(screen.getByRole('button', { name: /^Project:/ })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'New project' })).toBeDisabled();
  });

  it('creates a project through POST /api/projects and selects it', async () => {
    const created = project(3, { name: 'docs', repo: '/home/me/docs' });
    const calls = stubFetch([PLAIN], () => jsonResponse(created, 201));

    render(Projects);

    await screen.findByLabelText('Name');
    await fireEvent.click(screen.getByRole('button', { name: 'New project' }));

    expect(screen.getByLabelText('Name')).toHaveValue('');
    expect(screen.getByLabelText('Local folder')).toHaveValue('');
    expect(screen.queryByRole('button', { name: 'Delete project' })).not.toBeInTheDocument();

    await fireEvent.input(screen.getByLabelText('Name'), { target: { value: 'docs' } });
    await fireEvent.input(screen.getByLabelText('Local folder'), { target: { value: '/home/me/docs' } });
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
    expect(screen.getByRole('button', { name: 'Project: docs' })).toBeInTheDocument();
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
      solo_approval: true,
    });
    expect(await screen.findByRole('button', { name: 'Project: widgets' })).toBeInTheDocument();
    expect((await openPicker()).getByRole('option', { name: /widgets/ })).toHaveTextContent('cloned by runner');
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
    expect(screen.getByRole('button', { name: 'Project: widgets' })).toBeInTheDocument();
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

    await openAdvanced();
    await screen.findByLabelText('Base ref');
    await fireEvent.click(screen.getByRole('button', { name: 'Import from config file' }));

    await screen.findByText(/Imported the \[project\] table/i);
    expect(calls).toEqual([{ method: 'POST', path: '/api/project/import', body: {} }]);
    expect(screen.getByLabelText('Base ref')).toHaveValue('from-config');
  });
});

describe('Projects settings: folder detection and the Advanced section', () => {
  const FOUND = {
    name: 'app',
    repo: '/home/me/app',
    remote: 'upstream',
    base_branch: 'trunk',
    base_ref: 'origin/trunk',
    forge: 'github',
    slug: 'me/app',
    api: 'https://github.example.com/api/v3',
    token: TOKEN_REF,
  };

  async function openNew(): Promise<void> {
    await screen.findByLabelText('Name');
    await fireEvent.click(screen.getByRole('button', { name: 'New project' }));
  }

  it('starts a new project with the folder field and a primary button to fill in the rest', async () => {
    stubFetch([PLAIN]);

    render(Projects);
    await openNew();

    expect(screen.getByRole('button', { name: 'Fill in from folder' })).toBeDisabled();

    await fireEvent.input(screen.getByLabelText('Local folder'), { target: { value: '/home/me/app' } });

    expect(screen.getByRole('button', { name: 'Fill in from folder' })).toBeEnabled();
  });

  it('fills the draft from the folder, confirms inline and creates with what was found', async () => {
    const calls = stubFetch([PLAIN], ({ path }) =>
      path === '/api/projects/detect' ? jsonResponse(FOUND) : jsonResponse(project(3, { name: 'app' }), 201),
    );

    render(Projects);
    await openNew();
    await fireEvent.input(screen.getByLabelText('Local folder'), { target: { value: ' /home/me/app ' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Fill in from folder' }));

    expect(await screen.findByText('Found me/app on GitHub, base branch trunk.')).toBeInTheDocument();
    expect(calls).toEqual([{ method: 'POST', path: '/api/projects/detect', body: { repo: '/home/me/app' } }]);
    expect(screen.getByLabelText('Name')).toHaveValue('app');
    expect(screen.getByLabelText('Local folder')).toHaveValue('/home/me/app');
    expect(screen.getByLabelText('Base branch')).toHaveValue('trunk');
    expect(screen.getByRole('combobox', { name: 'Provider' })).toHaveTextContent('GitHub');
    expect(screen.getByLabelText('Repository slug')).toHaveValue('me/app');
    expect(screen.getByLabelText('Token')).toHaveValue(TOKEN_REF);

    await openAdvanced();

    expect(screen.getByLabelText('Base ref')).toHaveValue('origin/trunk');
    expect(screen.getByLabelText('Remote')).toHaveValue('upstream');
    expect(screen.getByLabelText('API base')).toHaveValue('https://github.example.com/api/v3');

    await fireEvent.click(screen.getByRole('button', { name: 'Create project' }));

    await waitFor(() => expect(calls.length).toBe(2));
    expect(calls[1]).toEqual({
      method: 'POST',
      path: '/api/projects',
      body: {
        name: 'app',
        repo: '/home/me/app',
        base_ref: 'origin/trunk',
        remote: 'upstream',
        base_branch: 'trunk',
        secrets: [],
        forge: 'github',
        slug: 'me/app',
        token: TOKEN_REF,
        api: 'https://github.example.com/api/v3',
        reviewers: [],
        solo_approval: true,
      },
    });
  });

  it('detects on Enter in the folder field', async () => {
    const calls = stubFetch([PLAIN], () => jsonResponse({ ...FOUND, forge: 'plain', slug: undefined, token: undefined }));

    render(Projects);
    await openNew();

    const field = screen.getByLabelText('Local folder');

    await fireEvent.input(field, { target: { value: '/home/me/app' } });
    await fireEvent.keyDown(field, { key: 'Enter' });

    expect(await screen.findByText('Found app, a plain git checkout, base branch trunk.')).toBeInTheDocument();
    expect(calls).toHaveLength(1);
    // A plain checkout has no forge keys.
    expect(screen.queryByLabelText('Repository slug')).not.toBeInTheDocument();
  });

  it('shows the daemon’s refusal under the field and leaves the form alone', async () => {
    stubFetch([PLAIN], () =>
      jsonResponse({ error: 'invalid', message: '`/tmp/nope` is not a git checkout' }, 400),
    );

    render(Projects);
    await openNew();
    await fireEvent.input(screen.getByLabelText('Name'), { target: { value: 'keep' } });
    await fireEvent.input(screen.getByLabelText('Local folder'), { target: { value: '/tmp/nope' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Fill in from folder' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('`/tmp/nope` is not a git checkout');
    expect(screen.getByLabelText('Name')).toHaveValue('keep');
    expect(screen.getByLabelText('Local folder')).toHaveValue('/tmp/nope');

    // Typing again clears the message.
    await fireEvent.input(screen.getByLabelText('Local folder'), { target: { value: '/tmp/nope2' } });

    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('re-detects a saved project and keeps a name the user chose', async () => {
    stubFetch([{ ...PLAIN, name: 'My app' }], () => jsonResponse({ ...FOUND, name: 'other' }));

    render(Projects);

    await fireEvent.click(await screen.findByRole('button', { name: 'Re-detect' }));

    expect(await screen.findByText(/Found me\/app on GitHub/)).toBeInTheDocument();
    expect(screen.getByLabelText('Name')).toHaveValue('My app');
    expect(screen.getByLabelText('Base branch')).toHaveValue('trunk');
  });

  it('re-detect replaces an automatic name — default, or the old folder’s — with the repository’s', async () => {
    for (const name of ['default', 'app']) {
      stubFetch([{ ...PLAIN, name }], () => jsonResponse({ ...FOUND, name: 'frogius-gaming' }));

      const { unmount } = render(Projects);

      await fireEvent.click(await screen.findByRole('button', { name: 'Re-detect' }));

      await screen.findByText(/Found me\/app on GitHub/);
      expect(screen.getByLabelText('Name')).toHaveValue('frogius-gaming');
      unmount();
    }
  });

  it('hides the rarely changed fields behind Advanced and toggles them', async () => {
    stubFetch([CLONE]);

    render(Projects);

    const toggle = await screen.findByRole('button', { name: /^Advanced/ });

    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    for (const label of ['Base ref', 'Remote', 'Declared', 'API base', 'Approvers']) {
      expect(screen.queryByLabelText(label)).not.toBeInTheDocument();
    }
    // The everyday ones stay in view.
    for (const label of ['Name', 'Path', 'Base branch', 'Repository slug', 'Token']) {
      expect(screen.getByLabelText(label)).toBeInTheDocument();
    }

    await fireEvent.click(toggle);

    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    for (const label of ['Base ref', 'Remote', 'Declared', 'API base', 'Approvers']) {
      expect(screen.getByLabelText(label)).toBeInTheDocument();
    }

    await fireEvent.click(toggle);

    expect(screen.queryByLabelText('Base ref')).not.toBeInTheDocument();
  });

  it('explains that the runner clones a forge project with no folder', async () => {
    stubFetch([PLAIN]);

    render(Projects);
    await openNew();

    expect(screen.queryByText(/the runner clones this project from the forge/i)).not.toBeInTheDocument();

    await chooseOption('Provider', 'GitHub');

    expect(await screen.findByText(/No local folder: the runner clones this project from the forge/i)).toBeInTheDocument();
  });
});

describe('Projects settings: the folder browser', () => {
  const HOME = {
    path: '/home/me',
    parent: '/home',
    git: false,
    entries: [
      { name: 'app', path: '/home/me/app', git: true },
      { name: 'notes', path: '/home/me/notes', git: false },
    ],
    truncated: false,
  };
  const APP = { path: '/home/me/app', parent: '/home/me', git: true, entries: [], truncated: false };
  const FOUND = {
    name: 'app',
    repo: '/home/me/app',
    remote: 'origin',
    base_branch: 'main',
    base_ref: 'HEAD',
    forge: 'plain',
  };

  /** Folders answer from `tree` by requested path (home when none), detect answers `FOUND`. */
  function stubFolders(
    tree: Record<string, unknown>,
    detect: () => Response = () => jsonResponse(FOUND),
    list: ProjectInfo[] = [PLAIN],
  ) {
    return stubFetch(list, ({ path, body }) => {
      if (path === '/api/projects/folders') {
        const asked = (body as { path?: string }).path ?? 'home';
        const found = tree[asked];

        return found ? jsonResponse(found) : jsonResponse({ error: 'invalid', message: `${asked} cannot be read` }, 400);
      }

      return path === '/api/projects/detect' ? detect() : notFound();
    });
  }

  async function openNewAndBrowse(): Promise<HTMLElement> {
    await screen.findByLabelText('Name');
    await fireEvent.click(screen.getByRole('button', { name: 'New project' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Browse…' }));

    return await screen.findByRole('dialog', { name: 'Choose a folder' });
  }

  it('opens at the home folder, walks into a folder and back up', async () => {
    const calls = stubFolders({ home: HOME, '/home/me/app': APP, '/home/me': HOME });

    render(Projects);

    const dialog = within(await openNewAndBrowse());

    expect(await dialog.findByRole('button', { name: /app/ })).toHaveTextContent('git');
    expect(dialog.getByRole('button', { name: /notes/ })).toBeInTheDocument();
    expect(dialog.getByLabelText('Current folder')).toHaveTextContent('/home/me');
    expect(dialog.getByRole('button', { name: 'Use this folder' })).toBeEnabled();
    expect(calls[0]).toEqual({ method: 'POST', path: '/api/projects/folders', body: {} });

    await fireEvent.click(dialog.getByRole('button', { name: /app/ }));

    expect(await dialog.findByText('No sub-folders')).toBeInTheDocument();
    expect(dialog.getByLabelText('Current folder')).toHaveTextContent('/home/me/app');
    // A git checkout offers itself by name.
    expect(dialog.getByRole('button', { name: 'Use app' })).toBeInTheDocument();

    await fireEvent.click(dialog.getByRole('button', { name: 'Up' }));

    expect(await dialog.findByRole('button', { name: /notes/ })).toBeInTheDocument();
  });

  it('disables Up where there is no parent', async () => {
    stubFolders({ home: { path: '/', git: false, entries: [], truncated: true } });

    render(Projects);

    const dialog = within(await openNewAndBrowse());

    expect(await dialog.findByText('No sub-folders')).toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Up' })).toBeDisabled();
    expect(dialog.getByText(/Only the first folders are listed/)).toBeInTheDocument();
  });

  it('fills the path with the folder shown and detects from it', async () => {
    const calls = stubFolders({ home: HOME, '/home/me/app': APP });

    render(Projects);

    const dialog = within(await openNewAndBrowse());

    await fireEvent.click(await dialog.findByRole('button', { name: /app/ }));
    await fireEvent.click(await dialog.findByRole('button', { name: 'Use app' }));

    expect(await screen.findByText('Found app, a plain git checkout, base branch main.')).toBeInTheDocument();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(screen.getByLabelText('Local folder')).toHaveValue('/home/me/app');
    expect(screen.getByLabelText('Name')).toHaveValue('app');
    expect(calls.at(-1)).toEqual({ method: 'POST', path: '/api/projects/detect', body: { repo: '/home/me/app' } });
  });

  it('starts at the typed path, and at home when that path cannot be read', async () => {
    const calls = stubFolders({ home: HOME, '/home/me/app': APP });

    render(Projects);
    await screen.findByLabelText('Name');
    await fireEvent.click(screen.getByRole('button', { name: 'New project' }));
    await fireEvent.input(screen.getByLabelText('Local folder'), { target: { value: '/home/me/app' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Browse…' }));

    expect(await screen.findByRole('button', { name: 'Use app' })).toBeInTheDocument();
    expect(calls[0].body).toEqual({ path: '/home/me/app' });

    await fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Cancel' }));
    await fireEvent.input(screen.getByLabelText('Local folder'), { target: { value: '/nope' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Browse…' }));

    expect(await screen.findByRole('button', { name: /notes/ })).toBeInTheDocument();
    expect(calls.slice(-2).map((call) => call.body)).toEqual([{ path: '/nope' }, {}]);
  });

  it('shows a refusal inline and keeps the folder that was shown', async () => {
    stubFolders({ home: HOME });

    render(Projects);

    const dialog = within(await openNewAndBrowse());

    await fireEvent.click(await dialog.findByRole('button', { name: /app/ }));

    expect(await dialog.findByRole('alert')).toHaveTextContent('/home/me/app cannot be read');
    expect(dialog.getByRole('button', { name: /notes/ })).toBeInTheDocument();
  });

  it('closes on Cancel without touching the field', async () => {
    stubFolders({ home: HOME });

    render(Projects);

    const dialog = within(await openNewAndBrowse());

    await fireEvent.click(await dialog.findByRole('button', { name: 'Cancel' }));

    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(screen.getByLabelText('Local folder')).toHaveValue('');
  });

  it('browses from a saved project too, next to Re-detect, and keeps a chosen name', async () => {
    stubFolders({ home: HOME, '/home/me/app': APP }, () => jsonResponse({ ...FOUND, name: 'other' }), [
      { ...PLAIN, name: 'My app' },
    ]);

    render(Projects);

    expect(await screen.findByRole('button', { name: 'Re-detect' })).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Browse…' }));

    const dialog = within(await screen.findByRole('dialog', { name: 'Choose a folder' }));

    await fireEvent.click(await dialog.findByRole('button', { name: 'Use app' }));

    await screen.findByText(/Found other/);
    expect(screen.getByLabelText('Name')).toHaveValue('My app');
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
