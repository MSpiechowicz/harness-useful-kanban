import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse } from '$lib/testing/fixtures';

import Data from './Data.svelte';
import Projects from './Projects.svelte';

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('Projects settings', () => {
  it('shows the project the daemon runs with, secrets as names only', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async (path: string) =>
        path === '/api/project'
          ? jsonResponse({
              repo: '/home/me/app',
              base_ref: 'HEAD',
              remote: 'origin',
              base_branch: 'main',
              secrets: ['op://Dev/app-db/url'],
              forge: 'plain',
              config_file: '/home/me/.config/harness/config.toml',
            })
          : jsonResponse({ error: 'not-found', message: 'no stub' }, 404),
      ),
    );

    render(Projects);

    expect(await screen.findByText('/home/me/app')).toBeInTheDocument();
    expect(screen.getByText('op://Dev/app-db/url')).toBeInTheDocument();
    expect(screen.getByText('/home/me/.config/harness/config.toml')).toBeInTheDocument();
    expect(screen.getByText(/edit it there and restart/i)).toBeInTheDocument();
  });

  it('copies the repository path', async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal('navigator', { clipboard: { writeText } });
    vi.stubGlobal(
      'fetch',
      vi.fn(async () =>
        jsonResponse({ repo: '/home/me/app', base_ref: 'HEAD', remote: 'origin', base_branch: 'main', secrets: [], forge: 'plain', config_file: null }),
      ),
    );

    render(Projects);

    await fireEvent.click(await screen.findByRole('button', { name: 'Copy repository path' }));

    expect(writeText).toHaveBeenCalledWith('/home/me/app');
  });

  it('shows the defaults when no repo is set', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () =>
        jsonResponse({ repo: null, base_ref: 'HEAD', remote: 'origin', base_branch: 'main', secrets: [], forge: 'plain', config_file: null }),
      ),
    );

    render(Projects);

    expect(await screen.findByText(/none set/i)).toBeInTheDocument();
    expect(screen.getByText(/none declared/i)).toBeInTheDocument();
    expect(screen.getByText(/plain git/i)).toBeInTheDocument();
  });

  it('shows the github forge settings, the token as a reference only', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () =>
        jsonResponse({
          repo: '/home/me/app',
          base_ref: 'HEAD',
          remote: 'origin',
          base_branch: 'main',
          secrets: [],
          forge: 'github',
          slug: 'me/app',
          token: 'env://GITHUB_TOKEN',
          api: 'https://github.example.com/api/v3',
          reviewers: ['alice'],
          config_file: '/home/me/config.toml',
        }),
      ),
    );

    render(Projects);

    await screen.findByText(/GitHub — me\/app/);
    expect(screen.getByText(/github\.example\.com/)).toBeInTheDocument();
    expect(screen.getByText('env://GITHUB_TOKEN')).toBeInTheDocument();
    expect(screen.getByText('alice')).toBeInTheDocument();
    expect(screen.getByText(/opens a PR/i)).toBeInTheDocument();
  });

  it('shows the gitea forge settings', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () =>
        jsonResponse({
          repo: null,
          base_ref: 'HEAD',
          remote: 'origin',
          base_branch: 'main',
          secrets: [],
          forge: 'gitea',
          slug: 'me/app',
          token: 'env://GITEA_TOKEN',
          api: 'https://codeberg.org/api/v1',
          reviewers: [],
          config_file: null,
        }),
      ),
    );

    render(Projects);

    await screen.findByText(/Gitea — me\/app/);
    expect(screen.getByText(/codeberg\.org\/api\/v1/)).toBeInTheDocument();
    expect(screen.getByText('env://GITEA_TOKEN')).toBeInTheDocument();
    expect(screen.getByText(/any reviewer but the bot/i)).toBeInTheDocument();
  });
});

describe('Data settings', () => {
  it('shows where the daemon keeps its files', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async (path: string) =>
        path === '/api/data'
          ? jsonResponse({
              data_dir: '/home/me/.local/share/harness-useful-kanban',
              database: '/home/me/.local/share/harness-useful-kanban/kanban.sqlite3',
              token_file: '/home/me/.local/share/harness-useful-kanban/token',
              config_file: null,
            })
          : jsonResponse({ error: 'not-found', message: 'no stub' }, 404),
      ),
    );

    render(Data);

    await waitFor(() => expect(screen.getByText('/home/me/.local/share/harness-useful-kanban/kanban.sqlite3')).toBeInTheDocument());
    expect(screen.getByText('/home/me/.local/share/harness-useful-kanban/token')).toBeInTheDocument();
    expect(screen.getByText(/append-only/i)).toBeInTheDocument();
  });
});
