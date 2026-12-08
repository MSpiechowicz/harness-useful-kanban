import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse, squadStatus } from '$lib/testing/fixtures';
import { chooseOption } from '$lib/testing/select';

import McpServers from './McpServers.svelte';

function stubDaemon(squad: unknown) {
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path === '/api/squad' && init?.method === 'PUT') {
      return jsonResponse(squad);
    }
    if (path === '/api/squad') {
      return jsonResponse(squad);
    }

    return jsonResponse({ error: 'not-found', message: `no stub for ${path}` }, 404);
  });

  vi.stubGlobal('fetch', fetchMock);

  return fetchMock;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('MCP servers settings', () => {
  it('loads the roles the daemon sends without env, with no error', async () => {
    stubDaemon(squadStatus());

    render(McpServers);

    expect(await screen.findByRole('combobox', { name: 'Role' })).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('adds an http server to the backend role and saves it into agent.mcp_servers', async () => {
    const fetchMock = stubDaemon(squadStatus());

    render(McpServers);

    await screen.findByRole('combobox', { name: 'Role' });
    await fireEvent.click(screen.getByRole('button', { name: /add server/i }));

    const section = screen.getByLabelText('MCP server 1');
    const fields = within(section);

    await fireEvent.input(fields.getByLabelText('Name'), { target: { value: 'docs' } });
    await chooseOption('Type', /^http/);
    await fireEvent.input(await fields.findByLabelText('URL'), { target: { value: 'https://mcp.example.com/mcp' } });

    await fireEvent.click(screen.getByRole('button', { name: /^save$/i }));

    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent(/saved/i));

    const put = fetchMock.mock.calls.find(([path, init]) => path === '/api/squad' && init?.method === 'PUT');
    const body = JSON.parse(String(put![1]!.body));
    expect(body.backend.agent.mcp_servers).toEqual({ docs: { type: 'http', url: 'https://mcp.example.com/mcp' } });
    expect(body.pm.agent.mcp_servers).toEqual({});
  });

  it('keeps the servers the status already has when another role is saved', async () => {
    const status = squadStatus();
    status.roles = status.roles.map((role) =>
      role.role === 'pm'
        ? { ...role, agent: { ...role.agent, mcp_servers: { memory: { type: 'stdio', command: 'harness-memory', args: ['mcp'], env: {} } } } }
        : role,
    );
    const fetchMock = stubDaemon(status);

    render(McpServers);

    await screen.findByRole('combobox', { name: 'Role' });
    await chooseOption('Role', 'Project Manager');

    const section = await screen.findByLabelText('MCP server 1');
    expect(within(section).getByLabelText('Command')).toHaveValue('harness-memory');

    await fireEvent.click(screen.getByRole('button', { name: /^save$/i }));

    await waitFor(() => expect(screen.getByRole('status')).toBeInTheDocument());

    const put = fetchMock.mock.calls.find(([path, init]) => path === '/api/squad' && init?.method === 'PUT');
    const body = JSON.parse(String(put![1]!.body));
    expect(body.pm.agent.mcp_servers.memory).toEqual({ type: 'stdio', command: 'harness-memory', args: ['mcp'], env: {} });
  });

  it('refuses a server with a bad name before any request', async () => {
    const fetchMock = stubDaemon(squadStatus());

    render(McpServers);

    await screen.findByRole('combobox', { name: 'Role' });
    await fireEvent.click(screen.getByRole('button', { name: /add server/i }));

    const fields = within(screen.getByLabelText('MCP server 1'));
    await fireEvent.input(fields.getByLabelText('Name'), { target: { value: 'a b' } });
    await fireEvent.input(fields.getByLabelText('Command'), { target: { value: 'srv' } });
    await fireEvent.click(screen.getByRole('button', { name: /^save$/i }));

    await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent(/name/i));
    expect(fetchMock.mock.calls.some(([, init]) => init?.method === 'PUT')).toBe(false);
  });
});
