import { fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { board } from '$lib/stores/board.svelte';
import { badge, job, jsonResponse, snapshot, ticket } from '$lib/testing/fixtures';

import Board from './Board.svelte';
import { nextTicketId } from './boardNavigation';

const tickets = [
  ticket(1, 'backlog'),
  ticket(2, 'backlog'),
  ticket(3, 'dev', { job: badge(job(1, { state: 'running', seat: 'backend-1' })) }),
  ticket(4, 'done', { round: 2 }),
];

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
  it('renders the nine columns of the board, with the stations that share a team grouped', () => {
    render(Board);

    expect(screen.getAllByRole('region')).toHaveLength(9);
    expect(screen.getByRole('heading', { name: 'Backlog' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Spec' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Development' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Test' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Review' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Awaiting approval' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Merge' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Done' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Cancelled' })).toBeInTheDocument();
  });

  it('names the agents that work a column in its header', () => {
    render(Board);

    const spec = screen.getByRole('heading', { name: 'Spec' }).closest('section')!;
    expect(spec).toHaveTextContent('Scout');
    expect(spec).toHaveTextContent('Planner');
    expect(spec).toHaveTextContent('Designer');

    const dev = screen.getByRole('heading', { name: 'Development' }).closest('section')!;
    expect(dev).toHaveTextContent('Backend');
    expect(dev).toHaveTextContent('Frontend');

    const review = screen.getByRole('heading', { name: 'Review' }).closest('section')!;
    expect(review).toHaveTextContent('Reviewer');
    expect(review).toHaveTextContent('Security reviewer');
  });

  it('puts the spec and design tickets in the one Spec column, tagged by station', () => {
    board.stations = snapshot([ticket(1, 'backlog'), ticket(5, 'spec'), ticket(6, 'design'), ticket(7, 'security_review'), ticket(8, 'review')]).stations;
    render(Board);

    const spec = screen.getByRole('heading', { name: 'Spec' }).closest('section')!;
    expect(spec.querySelector('[data-ticket-id="5"]')).not.toBeNull();
    expect(spec.querySelector('[data-ticket-id="6"]')).not.toBeNull();
    expect(card(5)).toHaveTextContent('Spec');
    expect(card(6)).toHaveTextContent('Design');

    const review = screen.getByRole('heading', { name: 'Review' }).closest('section')!;
    expect(review.querySelector('[data-ticket-id="7"]')).not.toBeNull();
    expect(review.querySelector('[data-ticket-id="8"]')).not.toBeNull();
    expect(card(7)).toHaveTextContent('Security review');
    expect(card(8)).toHaveTextContent('Review');

    // A single-station column does not tag its cards.
    const backlog = screen.getByRole('heading', { name: 'Backlog' }).closest('section')!;
    expect(card(1).closest('section')).toBe(backlog);
    expect(card(1)).not.toHaveTextContent('Backlog');
  });

  it('shows a round only when it is above zero', () => {
    render(Board);

    expect(card(1)).not.toHaveTextContent(/round/i);
    expect(card(4)).toHaveTextContent('2');
    expect(card(4)).toHaveTextContent(/round/i);
  });

  it('shows the job role and state on a card that has a job, and nothing on one that has none', () => {
    render(Board);

    expect(card(3)).toHaveTextContent('Backend');
    expect(card(3)).toHaveTextContent(/job running/i);
    expect(card(1)).not.toHaveTextContent(/job/i);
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

describe('job badge', () => {
  it.each(['queued', 'running', 'parked', 'done', 'failed', 'cancelled'] as const)('names the %s state in text', (state) => {
    board.stations = snapshot([ticket(1, 'review', { job: badge(job(1, { role: 'reviewer', state })) })]).stations;
    render(Board);

    expect(card(1)).toHaveTextContent('Reviewer');
    expect(card(1)).toHaveTextContent(new RegExp(`job ${state}`, 'i'));
    expect(card(1).querySelector(`[data-job-state="${state}"]`)).not.toBeNull();
  });
});

describe('pr badge', () => {
  it('shows the PR number on the card when the ticket has one, opening the PR on click', async () => {
    board.stations = snapshot([
      ticket(1, 'awaiting_approval', { pr: { number: 7, url: 'https://github.com/o/r/pull/7' } }),
    ]).stations;
    const open = vi.fn();
    vi.stubGlobal('open', open);
    render(Board);

    const link = card(1).querySelector('[role="link"]');
    expect(link).not.toBeNull();
    expect(link).toHaveTextContent('PR #7');

    await fireEvent.click(link!);
    expect(open).toHaveBeenCalledWith('https://github.com/o/r/pull/7', '_blank', 'noopener');
  });

  it('shows no PR badge when the ticket has none', () => {
    board.stations = snapshot([ticket(1, 'dev')]).stations;
    render(Board);

    expect(card(1).querySelector('[role="link"]')).toBeNull();
  });
});
