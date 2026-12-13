import { render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { projects } from '$lib/stores/projects.svelte';
import { project } from '$lib/testing/fixtures';

import TopBar from './TopBar.svelte';

afterEach(() => {
  projects.reset();
  vi.unstubAllGlobals();
});

describe('TopBar', () => {
  it('names a single project by its forge slug', () => {
    projects.set([project(1, { repo: '/home/me/code/kanban', slug: 'acme/widgets', forge: 'github' })]);
    render(TopBar, { onNewTicket: vi.fn() });

    expect(screen.getByRole('link', { name: 'acme/widgets' })).toBeInTheDocument();
  });

  it('names a single project by the last segment of its repository path without a slug', () => {
    projects.set([project(1, { repo: '/home/me/code/kanban/' })]);
    render(TopBar, { onNewTicket: vi.fn() });

    expect(screen.getByRole('link', { name: 'kanban' })).toBeInTheDocument();
  });

  it('falls back to the product name when the projects are unknown', () => {
    render(TopBar, { onNewTicket: vi.fn() });

    expect(screen.getByRole('link', { name: 'harness-useful-kanban' })).toBeInTheDocument();
  });

  it('shows the product name and the project count when there are several projects', () => {
    projects.set([project(1, { slug: 'acme/widgets', forge: 'github' }), project(2, { repo: '/home/me/code/kanban' })]);
    render(TopBar, { onNewTicket: vi.fn() });

    expect(screen.getByRole('link', { name: 'harness-useful-kanban 2 projects' })).toBeInTheDocument();
    expect(screen.queryByText('acme/widgets')).not.toBeInTheDocument();
  });
});
