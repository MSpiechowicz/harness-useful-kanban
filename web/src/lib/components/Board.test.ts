import { fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { board } from '$lib/stores/board.svelte';
import { jsonResponse, snapshot, ticket } from '$lib/testing/fixtures';

import Board from './Board.svelte';
import { nextTicketId } from './boardNavigation';

const tickets = [ticket(1, 'backlog'), ticket(2, 'backlog'), ticket(3, 'dev'), ticket(4, 'done', { round: 2 })];

beforeEach(async () => {
  vi.stubGlobal('fetch', vi.fn(async () => jsonResponse(snapshot(tickets, 4))));
  await board.load();
});

afterEach(() => {
  board.reset();
  vi.unstubAllGlobals();
});

function card(id: number): HTMLElement {
  return document.querySelector<HTMLElement>(`[data-ticket-id="${id}"]`)!;
}

describe('Board', () => {
  it('renders the nine station columns', () => {
    render(Board);

    expect(screen.getAllByRole('region')).toHaveLength(9);
  });

  it('shows a round only when it is above zero', () => {
    render(Board);

    expect(card(1)).not.toHaveTextContent(/round/i);
    expect(card(4)).toHaveTextContent('2');
    expect(card(4)).toHaveTextContent(/round/i);
  });

  it('moves focus with the arrow keys', async () => {
    render(Board);
    card(1).focus();

    await fireEvent.keyDown(card(1), { key: 'ArrowDown' });
    expect(card(2)).toHaveFocus();

    await fireEvent.keyDown(card(2), { key: 'ArrowRight' });
    expect(card(3)).toHaveFocus();

    await fireEvent.keyDown(card(3), { key: 'ArrowRight' });
    expect(card(4)).toHaveFocus();

    await fireEvent.keyDown(card(4), { key: 'ArrowLeft' });
    expect(card(3)).toHaveFocus();
  });

  it('keeps a single card in the tab order', () => {
    render(Board);

    const tabbable = document.querySelectorAll('[data-ticket-id]:not([tabindex="-1"])');
    expect(tabbable).toHaveLength(1);
  });
});

describe('nextTicketId', () => {
  it('skips empty columns and clamps the row', () => {
    const columns = [[1, 2, 3], [], [4]];

    expect(nextTicketId(columns, 3, 'ArrowRight')).toBe(4);
    expect(nextTicketId(columns, 4, 'ArrowLeft')).toBe(1);
    expect(nextTicketId(columns, 3, 'ArrowDown')).toBeNull();
    expect(nextTicketId(columns, 4, 'ArrowRight')).toBeNull();
  });
});
