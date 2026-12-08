import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse, preferences as preferencesFixture } from '$lib/testing/fixtures';
import { chooseOption } from '$lib/testing/select';
import { preferences } from '$lib/stores/preferences.svelte';

import ColumnStyleEditor from './ColumnStyleEditor.svelte';

function lastBody(fetchMock: ReturnType<typeof vi.fn>): unknown {
  const [, init] = fetchMock.mock.calls.at(-1)!;

  return JSON.parse(init.body);
}

beforeEach(() => {
  localStorage.clear();
  preferences.theme = 'dark';
  preferences.resetColumns();
  preferences.error = null;
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('ColumnStyleEditor', () => {
  it('shows the default style of an unstyled column and offers no reset', () => {
    vi.stubGlobal('fetch', vi.fn());
    render(ColumnStyleEditor, { columnId: 'dev' });

    expect(screen.getByRole('combobox', { name: 'Icon' })).toHaveTextContent('Circle');
    expect(screen.getByRole('radio', { name: 'Yellow' })).toBeChecked();
    expect(screen.getByRole('button', { name: 'Reset to default' })).toBeDisabled();
  });

  it('saves the whole columns map when the icon changes, keeping the colour', async () => {
    const fetchMock = vi.fn(async () => jsonResponse(preferencesFixture()));
    vi.stubGlobal('fetch', fetchMock);
    preferences.columns = { backlog: { icon: 'inbox', color: 'blue' } };
    render(ColumnStyleEditor, { columnId: 'dev' });

    await chooseOption('Icon', 'Eye');

    expect(fetchMock).toHaveBeenCalledWith('/api/preferences', expect.objectContaining({ method: 'PUT' }));
    expect(lastBody(fetchMock)).toEqual({
      theme: 'dark',
      columns: { backlog: { icon: 'inbox', color: 'blue' }, dev: { icon: 'eye', color: 'yellow' } },
    });
    expect(screen.getByRole('combobox', { name: 'Icon' })).toHaveTextContent('Eye');
  });

  it('saves a new colour, keeping the icon', async () => {
    const fetchMock = vi.fn(async () => jsonResponse(preferencesFixture()));
    vi.stubGlobal('fetch', fetchMock);
    render(ColumnStyleEditor, { columnId: 'done' });

    await fireEvent.click(screen.getByRole('radio', { name: 'Pink' }));

    expect(lastBody(fetchMock)).toEqual({ theme: 'dark', columns: { done: { icon: 'circle', color: 'pink' } } });
    expect(screen.getByRole('radio', { name: 'Pink' })).toBeChecked();
  });

  it('puts the default back with Reset', async () => {
    const fetchMock = vi.fn(async () => jsonResponse(preferencesFixture()));
    vi.stubGlobal('fetch', fetchMock);
    preferences.columns = { dev: { icon: 'eye', color: 'blue' } };
    render(ColumnStyleEditor, { columnId: 'dev' });

    await fireEvent.click(screen.getByRole('button', { name: 'Reset to default' }));

    expect(lastBody(fetchMock)).toEqual({ theme: 'dark', columns: {} });
    expect(screen.getByRole('radio', { name: 'Yellow' })).toBeChecked();
    expect(screen.getByRole('button', { name: 'Reset to default' })).toBeDisabled();
  });

  it('shows the style as before and says so when saving fails', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'internal', message: 'boom' }, 500)));
    render(ColumnStyleEditor, { columnId: 'dev' });

    await fireEvent.click(screen.getByRole('radio', { name: 'Red' }));

    await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent('boom'));
    expect(screen.getByRole('radio', { name: 'Yellow' })).toBeChecked();
  });
});
