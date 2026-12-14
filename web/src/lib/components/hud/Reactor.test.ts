import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { board } from '$lib/stores/board.svelte';
import { boardFilter } from '$lib/stores/boardFilter.svelte';
import { preferences } from '$lib/stores/preferences.svelte';
import { badge, job, jsonResponse, preferences as preferencesFixture, snapshot, squadStatus, ticket } from '$lib/testing/fixtures';

import Reactor from './Reactor.svelte';
import ViewSwitch from '../ViewSwitch.svelte';

const tickets = [
  ticket(1, 'backlog'),
  ticket(2, 'backlog'),
  ticket(3, 'dev', { job: badge(job(1, { state: 'running', seat: 'backend-1' })) }),
  ticket(4, 'awaiting_approval'),
  ticket(5, 'done', { round: 2 }),
];

function stubApi(overrides: Record<string, () => Response> = {}): void {
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string, init?: RequestInit) => {
      const path = String(input).split('?')[0];

      if (overrides[path]) {
        return overrides[path]();
      }
      if (path === '/api/board') return jsonResponse(snapshot(tickets, 4));
      if (path === '/api/squad') return jsonResponse(squadStatus());
      if (path === '/api/activity') return jsonResponse({ items: [], next_before: null });
      if (path === '/api/preferences') return jsonResponse(preferencesFixture({ board_view: init?.method === 'PUT' ? 'classic' : 'reactor' }));

      return jsonResponse({});
    }),
  );
}

beforeEach(() => {
  localStorage.clear();
  preferences.boardView = 'classic';
});

afterEach(() => {
  board.reset();
  boardFilter.query = '';
  vi.unstubAllGlobals();
});

describe('Reactor', () => {
  it('shows every ticket as a focusable link in its sector, with the right counts', async () => {
    stubApi();
    await board.load();
    render(Reactor);

    expect(document.querySelectorAll('a.node')).toHaveLength(tickets.length);
    expect(screen.getByRole('button', { name: /^Backlog: 2 tickets/ })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /^Awaiting approval: 1 ticket\./ })).toBeInTheDocument();
    expect(document.querySelector('a.node[data-ticket-id="3"]')).toHaveAttribute('href', '#/tickets/3');
  });

  it('lists the focused column\'s tickets as cards and switches with a sector click', async () => {
    stubApi();
    await board.load();
    render(Reactor);

    // Without a pick, the first column that holds tickets is focused.
    expect(document.querySelectorAll('#hud-focus a.card')).toHaveLength(2);

    await fireEvent.click(screen.getByRole('button', { name: /^Development: 1 ticket/ }));

    const cards = document.querySelectorAll('#hud-focus a.card');

    expect(cards).toHaveLength(1);
    expect(cards[0]).toHaveAttribute('data-ticket-id', '3');
  });

  it('applies the board filter and says so when nothing matches', async () => {
    stubApi();
    await board.load();
    boardFilter.query = 'nothing-like-this';
    render(Reactor);

    expect(document.querySelectorAll('a.node')).toHaveLength(0);
    expect(screen.getByText('No ticket matches the filter.')).toBeInTheDocument();
  });

  it('shows an empty state, and an error with a retry when the squad cannot load', async () => {
    stubApi({ '/api/board': () => jsonResponse(snapshot([], 0)), '/api/squad': () => jsonResponse({ error: 'x' }, 500) });
    await board.load();
    render(Reactor);

    expect(screen.getByText(/No tickets yet/)).toBeInTheDocument();
    expect(await screen.findByText(/The squad could not be loaded/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Retry' })).toBeInTheDocument();
  });

  it('shows a loading state before the board has loaded', () => {
    stubApi();
    render(Reactor);

    expect(screen.getByText('Powering up the reactor…')).toBeInTheDocument();
  });

  it('labels the tokens tile honestly: a dash until usage has been received', async () => {
    stubApi();
    await board.load();
    render(Reactor);

    expect(screen.getByText('Tokens · since open')).toBeInTheDocument();
    expect(screen.getByText('Tokens · since open').parentElement).toHaveTextContent('—');
  });

  it('switches back to Classic from the top bar', async () => {
    stubApi();
    preferences.boardView = 'reactor';
    await board.load();
    render(Reactor);

    await fireEvent.click(screen.getByRole('button', { name: /Classic/ }));

    expect(preferences.boardView).toBe('classic');
  });
});

describe('ViewSwitch', () => {
  it('is a radiogroup of Classic and Reactor, Classic checked by default', () => {
    render(ViewSwitch);

    expect(screen.getByRole('radiogroup', { name: 'Board view' })).toBeInTheDocument();
    expect(screen.getByRole('radio', { name: 'Classic' })).toBeChecked();
    expect(screen.getByRole('radio', { name: 'Reactor' })).not.toBeChecked();
  });

  it('saves the choice and moves it with the arrow keys', async () => {
    stubApi();
    render(ViewSwitch);

    await fireEvent.click(screen.getByRole('radio', { name: 'Reactor' }));
    expect(preferences.boardView).toBe('reactor');

    await fireEvent.keyDown(screen.getByRole('radio', { name: 'Reactor' }), { key: 'ArrowLeft' });
    await waitFor(() => expect(preferences.boardView).toBe('classic'));
  });
});
