import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { BOARD_COLUMNS } from '$lib/columns';
import { preferences as preferencesFixture, jsonResponse } from '$lib/testing/fixtures';
import { preferences } from '$lib/stores/preferences.svelte';

import Board from './Board.svelte';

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

describe('Board settings', () => {
  it('lists every board column with its icon and colour controls', () => {
    vi.stubGlobal('fetch', vi.fn());
    render(Board);

    for (const column of BOARD_COLUMNS) {
      expect(screen.getByRole('combobox', { name: column.label })).toBeInTheDocument();
      expect(screen.getByRole('radiogroup', { name: `${column.label} colour` })).toBeInTheDocument();
    }

    expect(screen.getByRole('combobox', { name: 'Development' })).toHaveTextContent('Circle');
    expect(screen.getByRole('button', { name: 'Reset Development to default' })).toBeDisabled();
  });

  it('saves a new colour for one column and can reset it', async () => {
    const fetchMock = vi.fn(async () => jsonResponse(preferencesFixture()));
    vi.stubGlobal('fetch', fetchMock);
    render(Board);

    const colours = within(screen.getByRole('radiogroup', { name: 'Done colour' }));
    await fireEvent.click(colours.getByRole('radio', { name: 'Pink' }));

    expect(lastBody(fetchMock)).toEqual({ theme: 'dark', columns: { done: { icon: 'circle', color: 'pink' } } });

    await fireEvent.click(screen.getByRole('button', { name: 'Reset Done to default' }));

    expect(lastBody(fetchMock)).toEqual({ theme: 'dark', columns: {} });
  });

  it('saves a new icon for one column, keeping its colour', async () => {
    const fetchMock = vi.fn(async () => jsonResponse(preferencesFixture()));
    vi.stubGlobal('fetch', fetchMock);
    render(Board);

    await fireEvent.click(screen.getByRole('combobox', { name: 'Test' }));
    await fireEvent.click(await screen.findByRole('option', { name: 'Eye' }));

    expect(lastBody(fetchMock)).toEqual({ theme: 'dark', columns: { test: { icon: 'eye', color: 'orange' } } });
  });
});
