import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse, roleStatus, squadStatus } from '$lib/testing/fixtures';

import Squad from './Squad.svelte';

function stubDaemon(squad: unknown, putStatus = 200, putBody: unknown = null) {
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path === '/api/squad' && init?.method === 'PUT') {
      return jsonResponse(putBody ?? squad, putStatus);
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

async function backendSection() {
  const heading = await screen.findByRole('heading', { name: 'backend' });
  const section = heading.closest('section');

  if (!section) {
    throw new Error('no backend section');
  }

  return within(section);
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('Squad settings', () => {
  it('loads the squad and shows every role with its seats and queue', async () => {
    stubDaemon(
      squadStatus({
        roles: undefined,
      }),
    );

    render(Squad);

    const backend = await backendSection();

    expect(backend.getByText(/2 seats|1 seat/)).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'pm' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'security_reviewer' })).toBeInTheDocument();
  });

  it('saves the whole squad as a PUT body with the edited seats', async () => {
    const status = squadStatus();
    status.roles = status.roles.map((role) => (role.role === 'backend' ? roleStatus('backend', { seats: [{ id: 'backend-1', job: null }, { id: 'backend-2', job: null }] }) : role));
    const fetchMock = stubDaemon(status);

    render(Squad);

    const backend = await backendSection();
    await fireEvent.input(backend.getByLabelText('Seats'), { target: { value: '3' } });

    await fireEvent.click(screen.getByRole('button', { name: /save squad/i }));

    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent(/saved/i));

    const put = fetchMock.mock.calls.find(([path, init]) => path === '/api/squad' && init?.method === 'PUT');
    expect(put).toBeDefined();

    const body = JSON.parse(String(put![1]!.body));
    expect(Object.keys(body)).toHaveLength(9);
    expect(body.backend.seats).toBe(3);
    expect(body.backend.runtime).toEqual({ kind: 'process' });
    expect(body.backend.limits).toEqual({ timeout_secs: 1800 });
  });

  it('sends a docker runtime with its image', async () => {
    const status = squadStatus();
    const fetchMock = stubDaemon(status);

    render(Squad);

    const backend = await backendSection();
    await fireEvent.change(backend.getByLabelText('Runtime'), { target: { value: 'docker' } });
    await fireEvent.input(await backend.findByLabelText('Container image'), { target: { value: 'rust:1' } });
    await fireEvent.click(screen.getByRole('button', { name: /save squad/i }));

    await waitFor(() => expect(screen.getByRole('status')).toBeInTheDocument());

    const put = fetchMock.mock.calls.find(([path, init]) => path === '/api/squad' && init?.method === 'PUT');
    const body = JSON.parse(String(put![1]!.body));
    expect(body.backend.runtime).toEqual({ kind: 'docker', image: 'rust:1' });
  });

  it('shows the daemon message when the save is refused', async () => {
    stubDaemon(squadStatus(), 400, { error: 'invalid', message: '`squad.backend.seats` is 99, but it must be 1 to 16' });

    render(Squad);

    await backendSection();
    await fireEvent.click(screen.getByRole('button', { name: /save squad/i }));

    await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent('squad.backend.seats'));
  });

  it('refuses to save a docker runtime without an image, before any request', async () => {
    const fetchMock = stubDaemon(squadStatus());

    render(Squad);

    const backend = await backendSection();
    await fireEvent.change(backend.getByLabelText('Runtime'), { target: { value: 'docker' } });
    await fireEvent.click(screen.getByRole('button', { name: /save squad/i }));

    await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent(/image/i));
    expect(fetchMock.mock.calls.some(([path, init]) => init?.method === 'PUT')).toBe(false);
  });

  it('re-imports the [squad] tables from the config file', async () => {
    const fetchMock = stubDaemon(squadStatus());

    render(Squad);

    await backendSection();
    await fireEvent.click(screen.getByRole('button', { name: /import from config file/i }));

    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent(/re-imported/i));
    expect(fetchMock.mock.calls.some(([path, init]) => path === '/api/squad/import' && init?.method === 'POST')).toBe(true);
  });
});
