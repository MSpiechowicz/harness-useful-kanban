import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse } from '$lib/testing/fixtures';
import { preferences } from '$lib/stores/preferences.svelte';
import { theme } from '$lib/stores/theme.svelte';

import Appearance from './Appearance.svelte';

let stopTheme: () => void;

beforeEach(() => {
  localStorage.clear();
  preferences.theme = 'system';
  vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ theme: 'dark' })));
  stopTheme = theme.start();
});

afterEach(() => {
  stopTheme();
  vi.unstubAllGlobals();
  delete document.documentElement.dataset.theme;
});

describe('Appearance', () => {
  it('sets data-theme when a theme is chosen', async () => {
    render(Appearance);

    await fireEvent.click(screen.getByRole('radio', { name: /dark/i }));
    await waitFor(() => expect(document.documentElement.dataset.theme).toBe('dark'));

    await fireEvent.click(screen.getByRole('radio', { name: /light/i }));
    await waitFor(() => expect(document.documentElement.dataset.theme).toBe('light'));
  });

  it('caches the choice for the next first paint and saves it to the daemon', async () => {
    render(Appearance);

    await fireEvent.click(screen.getByRole('radio', { name: /dark/i }));

    expect(localStorage.getItem('harness-kanban:theme')).toBe('dark');
    expect(fetch).toHaveBeenCalledWith('/api/preferences', expect.objectContaining({ method: 'PUT' }));
  });

  it('puts the previous choice back when saving fails', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'internal', message: 'boom' }, 500)));
    render(Appearance);

    await fireEvent.click(screen.getByRole('radio', { name: /dark/i }));

    await waitFor(() => expect(preferences.theme).toBe('system'));
    expect(screen.getByRole('alert')).toBeInTheDocument();
  });
});
