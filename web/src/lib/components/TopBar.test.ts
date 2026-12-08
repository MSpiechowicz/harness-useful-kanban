import { render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse } from '$lib/testing/fixtures';

import TopBar from './TopBar.svelte';

const project = { repo: null, base_ref: 'main', remote: 'origin', base_branch: 'main', secrets: [], forge: 'plain' };

function stubProject(info: Record<string, unknown>): void {
  vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ ...project, ...info })));
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('TopBar', () => {
  it('names the project by its forge slug', async () => {
    stubProject({ repo: '/home/me/code/kanban', slug: 'acme/widgets', forge: 'github' });
    render(TopBar, { onNewTicket: vi.fn() });

    expect(await screen.findByRole('link', { name: 'acme/widgets' })).toBeInTheDocument();
  });

  it('names the project by the last segment of its repository path without a slug', async () => {
    stubProject({ repo: '/home/me/code/kanban/' });
    render(TopBar, { onNewTicket: vi.fn() });

    expect(await screen.findByRole('link', { name: 'kanban' })).toBeInTheDocument();
  });

  it('falls back to the product name when the project is unknown or unreachable', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'unauthorized', message: 'no' }, 401)));
    render(TopBar, { onNewTicket: vi.fn() });

    expect(await screen.findByRole('link', { name: 'harness-useful-kanban' })).toBeInTheDocument();
  });
});
