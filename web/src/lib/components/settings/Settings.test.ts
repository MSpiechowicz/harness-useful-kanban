import { render, screen, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse } from '$lib/testing/fixtures';

import Settings from './Settings.svelte';

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('Settings', () => {
  it('offers a way back to the board from every settings page', () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ theme: 'system', columns: {} })));
    render(Settings, { page: 'appearance' });

    expect(screen.getByRole('link', { name: 'Back to the board' })).toHaveAttribute('href', '#/');
  });

  it('links every page and marks the current one', () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ theme: 'system', columns: {} })));
    render(Settings, { page: 'board' });

    const nav = within(screen.getByRole('navigation', { name: 'Settings' }));

    for (const [name, href] of [
      ['Squad', '#/settings/squad'],
      ['MCP servers', '#/settings/mcp'],
      ['Projects', '#/settings/projects'],
      ['Board', '#/settings/board'],
      ['Data', '#/settings/data'],
      ['Appearance', '#/settings/appearance'],
    ]) {
      expect(nav.getByRole('link', { name })).toHaveAttribute('href', href);
    }

    // Every item carries a decorative icon of the same size.
    for (const link of nav.getAllByRole('link')) {
      const icon = link.querySelector('svg');

      expect(icon).not.toBeNull();
      expect(icon).toHaveAttribute('aria-hidden', 'true');
      expect(icon).toHaveAttribute('width', '16');
    }

    expect(nav.getByRole('link', { name: 'Board' })).toHaveAttribute('aria-current', 'page');
    expect(nav.getByRole('link', { name: 'Squad' })).not.toHaveAttribute('aria-current');
    expect(screen.getByRole('heading', { level: 1, name: 'Board' })).toBeInTheDocument();
  });
});
