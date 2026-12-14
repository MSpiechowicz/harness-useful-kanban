import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { board } from '$lib/stores/board.svelte';
import { jsonResponse, snapshot, ticket } from '$lib/testing/fixtures';
import MoveControl from './MoveControl.svelte';

afterEach(() => {
  cleanup();
  board.reset();
  vi.unstubAllGlobals();
});

async function show(answer: (station: string) => Response) {
  const moves: string[] = [];
  vi.stubGlobal('fetch', vi.fn(async (path: string, init?: RequestInit) => {
    if (init?.method === 'POST' && path.endsWith('/move')) {
      const { station } = JSON.parse(String(init.body)) as { station: string };
      moves.push(station);
      return answer(station);
    }
    return jsonResponse(snapshot([ticket(3, 'dev')], 1));
  }));
  await board.load();
  render(MoveControl, { ticketId: 3, current: 'dev' });
  return moves;
}

async function pick(label: string) {
  await fireEvent.click(screen.getByRole('combobox', { name: 'Move to' }));
  await fireEvent.click(screen.getByRole('option', { name: label }));
}

it('shows the current station and moves as soon as another one is picked', async () => {
  const moves = await show((station) => jsonResponse(ticket(3, station as never)));
  expect(screen.getByRole('combobox', { name: 'Move to' })).toHaveTextContent('Dev');
  expect(screen.queryByRole('button', { name: 'Move' })).toBeNull();
  await pick('Backlog');
  await waitFor(() => expect(moves).toEqual(['backlog']));
});

it('goes back to the current station when the move fails', async () => {
  await show(() => jsonResponse({ error: 'conflict', message: 'Not allowed.' }, 409));
  await pick('Backlog');
  expect(await screen.findByRole('alert')).toHaveTextContent('Not allowed.');
  expect(screen.getByRole('combobox', { name: 'Move to' })).toHaveTextContent('Dev');
});
