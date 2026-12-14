import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { AGENT_DEFAULTS, jsonResponse, roleStatus, squadStatus } from '$lib/testing/fixtures';

import Squad from './Squad.svelte';

function stubDaemon(squad: unknown, putStatus = 200, putBody: unknown = null) {
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path === '/api/squad' && init?.method === 'PUT') {
      return jsonResponse(putBody ?? squad, putStatus);
    }
    if (path === '/api/autopilot') {
      return jsonResponse(init?.method === 'PUT' ? JSON.parse(String(init.body)) : { enabled: true });
    }
    if (path === '/api/squad') {
      return jsonResponse(squad);
    }
    if (path === '/api/squad/import') {
      return jsonResponse(squad);
    }

    return jsonResponse({ error: 'not-found', message: `no stub for ${path}` }, 404);
  });

  vi.stubGlobal('fetch', fetchMock);

  return fetchMock;
}

/** Opens a role in the editor from the list of roles. */
async function openRole(name: string) {
  const roles = await screen.findByRole('list', { name: 'Roles' });

  await fireEvent.click(within(roles).getByRole('button', { name: new RegExp(`^${name}\\b`) }));

  return within(screen.getByRole('heading', { level: 2, name }).closest('section')!);
}

async function chooseRuntime(editor: ReturnType<typeof within>, option: string) {
  await fireEvent.click(editor.getByRole('combobox', { name: 'Runtime' }));
  await fireEvent.click(await screen.findByRole('option', { name: option }));
}

function putBody(fetchMock: ReturnType<typeof stubDaemon>) {
  const put = fetchMock.mock.calls.find(([path, init]) => path === '/api/squad' && init?.method === 'PUT');

  return put ? JSON.parse(String(put[1]!.body)) : undefined;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('Squad settings', () => {
  it('loads the board autopilot and saves the switch independently of the role editor', async () => {
    const fetchMock = stubDaemon(squadStatus());
    render(Squad);

    const toggle = await screen.findByRole('switch', { name: 'Autopilot', checked: true });
    await fireEvent.click(toggle);

    await waitFor(() => expect(toggle).not.toBeChecked());
    expect(fetchMock).toHaveBeenCalledWith('/api/autopilot', expect.objectContaining({
      method: 'PUT',
      body: JSON.stringify({ enabled: false }),
    }));
  });

  it('lists every role by its full name on one screen and edits the first one beside the list', async () => {
    stubDaemon(squadStatus());

    render(Squad);

    const roles = within(await screen.findByRole('list', { name: 'Roles' }));

    expect(roles.getAllByRole('button')).toHaveLength(9);
    expect(roles.getByRole('button', { name: /^Project Manager/ })).toHaveAttribute('aria-current', 'true');
    expect(roles.getByRole('button', { name: /^Security reviewer/ })).toHaveTextContent('claude · 1 seat');
    expect(screen.queryByText('pm')).not.toBeInTheDocument();
    expect(screen.getByRole('heading', { level: 2, name: 'Project Manager' })).toBeInTheDocument();
  });

  it('describes the selected role with its stations by name and its seats', async () => {
    stubDaemon(squadStatus());

    render(Squad);

    const editor = await openRole('Reviewer');

    expect(editor.getByText(/Works Review/)).toHaveTextContent('1 seat, all free');
  });

  it('saves only the selected role, keeps the other roles as the daemon has them, and marks unsaved roles', async () => {
    const fetchMock = stubDaemon(squadStatus());

    render(Squad);

    const tester = await openRole('Tester');
    await fireEvent.input(tester.getByLabelText('Seats'), { target: { value: '4' } });

    const backend = await openRole('Backend');
    await fireEvent.input(backend.getByLabelText('Seats'), { target: { value: '3' } });

    const roles = within(screen.getByRole('list', { name: 'Roles' }));
    expect(roles.getByRole('button', { name: /^Tester/ })).toHaveTextContent('unsaved changes');

    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Saved the Backend'));

    const body = putBody(fetchMock);
    expect(Object.keys(body)).toHaveLength(9);
    expect(body.backend.seats).toBe(3);
    expect(body.backend.runtime).toEqual({ kind: 'process' });
    expect(body.tester.seats).toBe(1);
    expect(roles.getByRole('button', { name: /^Tester/ })).toHaveTextContent('unsaved changes');
  });

  it('discards the changes of the selected role', async () => {
    stubDaemon(squadStatus());

    render(Squad);

    const backend = await openRole('Backend');
    const seats = backend.getByLabelText('Seats');
    await fireEvent.input(seats, { target: { value: '3' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Discard changes' }));

    expect(seats).toHaveValue(1);
    expect(screen.getByRole('button', { name: 'Discard changes' })).toBeDisabled();
  });

  it('sends a docker runtime with its image', async () => {
    const fetchMock = stubDaemon(squadStatus());

    render(Squad);

    const backend = await openRole('Backend');
    await chooseRuntime(backend, 'docker');
    await fireEvent.input(await backend.findByLabelText('Container image'), { target: { value: 'rust:1' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    await waitFor(() => expect(putBody(fetchMock)?.backend.runtime).toEqual({ kind: 'docker', image: 'rust:1' }));
  });

  it('shows the daemon message when the save is refused', async () => {
    stubDaemon(squadStatus(), 400, { error: 'invalid', message: '`squad.backend.seats` is 99, but it must be 1 to 16' });

    render(Squad);

    await openRole('Backend');
    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent('squad.backend.seats'));
  });

  it('refuses to save a docker runtime without an image, before any request, naming the role in full', async () => {
    const fetchMock = stubDaemon(squadStatus());

    render(Squad);

    const manager = await openRole('Project Manager');
    await chooseRuntime(manager, 'docker');
    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent('The Project Manager runtime is docker'));
    expect(fetchMock.mock.calls.some(([, init]) => init?.method === 'PUT')).toBe(false);
  });

  it('toggles CLAUDE.md from the checkbox or its label, with the checkbox on the title line', async () => {
    stubDaemon(squadStatus());

    render(Squad);

    const backend = await openRole('Backend');
    await fireEvent.click(backend.getByRole('tab', { name: 'Agent' }));

    const box = backend.getByRole('checkbox', { name: 'CLAUDE.md' });
    const before = (box as HTMLInputElement).checked;

    await fireEvent.click(backend.getByText('CLAUDE.md'));
    expect(box).toHaveProperty('checked', !before);

    await fireEvent.click(box);
    expect(box).toHaveProperty('checked', before);
    expect(box.parentElement).toBe(backend.getByText('CLAUDE.md').parentElement);
  });

  it.each([false, true])('loads CLAUDE.md as %s and saves the opposite value only for Backend', async (initial) => {
    const squad = squadStatus({ agent: { ...AGENT_DEFAULTS, claude_md: initial } });
    const saved = squadStatus({
      roles: squad.roles.map((role) =>
        role.role === 'backend' ? roleStatus('backend', { agent: { ...AGENT_DEFAULTS, claude_md: !initial } }) : role,
      ),
    });
    const fetchMock = stubDaemon(squad, 200, saved);
    render(Squad);

    const backend = await openRole('Backend');
    await fireEvent.click(backend.getByRole('tab', { name: 'Agent' }));
    const box = backend.getByRole('checkbox', { name: 'CLAUDE.md', checked: initial });
    await fireEvent.click(initial ? box : backend.getByText('CLAUDE.md'));
    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Saved the Backend'));
    const body = putBody(fetchMock);
    for (const { role } of squad.roles) {
      expect(body[role].agent.claude_md).toBe(role === 'backend' ? !initial : initial);
    }
    expect(backend.getByLabelText('CLAUDE.md')).toHaveProperty('checked', !initial);
    expect(screen.getByRole('button', { name: 'Discard changes' })).toBeDisabled();
  });

  it('keeps the CLAUDE.md draft after a rejected save and restores the loaded value on discard', async () => {
    stubDaemon(squadStatus(), 400, { error: 'invalid', message: 'Rejected agent settings' });
    render(Squad);

    const backend = await openRole('Backend');
    await fireEvent.click(backend.getByRole('tab', { name: 'Agent' }));
    await fireEvent.click(backend.getByText('CLAUDE.md'));
    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('Rejected agent settings');
    expect(backend.getByLabelText('CLAUDE.md')).toBeChecked();
    await fireEvent.click(screen.getByRole('button', { name: 'Discard changes' }));
    expect(backend.getByLabelText('CLAUDE.md')).not.toBeChecked();
  });

  it('keeps the agent settings on their own tab', async () => {
    stubDaemon(squadStatus());

    render(Squad);

    const backend = await openRole('Backend');
    expect(backend.queryByLabelText('Permission mode')).not.toBeInTheDocument();

    await fireEvent.click(backend.getByRole('tab', { name: 'Agent' }));

    expect(backend.getByLabelText('Permission mode')).toBeInTheDocument();
    expect(backend.queryByLabelText('Seats')).not.toBeInTheDocument();
  });

  it('waits for unsaved changes before importing, since an import replaces every role', async () => {
    stubDaemon(squadStatus());

    render(Squad);

    const backend = await openRole('Backend');
    const importButton = screen.getByRole('button', { name: /import from config file/i });
    expect(importButton).toBeEnabled();

    await fireEvent.input(backend.getByLabelText('Seats'), { target: { value: '3' } });
    expect(importButton).toBeDisabled();

    await fireEvent.click(screen.getByRole('button', { name: 'Discard changes' }));
    expect(importButton).toBeEnabled();
  });

  it('keeps a change another page made to a different role, by saving on top of the daemon\'s current squad', async () => {
    const loaded = squadStatus();
    const changed = squadStatus();
    changed.roles = changed.roles.map((role) => (role.role === 'tester' ? { ...role, model: 'opus' } : role));
    let reads = 0;
    const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
      if (path === '/api/squad' && init?.method === 'PUT') {
        return jsonResponse(changed);
      }

      reads += 1;

      return jsonResponse(reads === 1 ? loaded : changed);
    });
    vi.stubGlobal('fetch', fetchMock);

    render(Squad);

    const backend = await openRole('Backend');
    await fireEvent.input(backend.getByLabelText('Seats'), { target: { value: '2' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    await waitFor(() => expect(putBody(fetchMock as never)?.tester.model).toBe('opus'));
    expect(putBody(fetchMock as never).backend.seats).toBe(2);
  });

  it('names the role in full when a number is off', async () => {
    stubDaemon(squadStatus());

    render(Squad);

    const reviewer = await openRole('Security reviewer');
    await fireEvent.input(reviewer.getByLabelText('Seats'), { target: { value: '99' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent('The Security reviewer seats must be'));
  });

  it('imports the [squad] tables from the config file again', async () => {
    const fetchMock = stubDaemon(squadStatus());

    render(Squad);

    await openRole('Backend');
    await fireEvent.click(screen.getByRole('button', { name: /import from config file/i }));

    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent(/imported/i));
    expect(fetchMock.mock.calls.some(([path, init]) => path === '/api/squad/import' && init?.method === 'POST')).toBe(true);
  });
});
