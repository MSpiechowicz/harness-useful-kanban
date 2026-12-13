import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { board } from '$lib/stores/board.svelte';
import { boardFilter } from '$lib/stores/boardFilter.svelte';
import { preferences } from '$lib/stores/preferences.svelte';
import { projects } from '$lib/stores/projects.svelte';
import { badge, job, jsonResponse, preferences as preferencesFixture, project, snapshot, ticket } from '$lib/testing/fixtures';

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
  boardFilter.query = '';
  projects.reset();
  preferences.resetColumns();
  preferences.error = null;
  vi.unstubAllGlobals();
});

function card(id: number): HTMLElement {
  return document.querySelector<HTMLElement>(`[data-ticket-id="${id}"]`)!;
}

describe('Board', () => {
  it('keeps a card in the tab order when the last focused card is filtered out, and announces the matches', async () => {
    render(Board);

    card(3).focus();
    const field = screen.getByRole('searchbox', { name: 'Filter tickets' });
    await fireEvent.input(field, { target: { value: 'status:backlog' } });

    expect(card(1)).toHaveAttribute('tabindex', '0');
    expect(screen.getByRole('status')).toHaveTextContent('2 tickets match the filter');
  });

  it('filters the cards from the filter bar, counts "shown / total", and clears with Escape', async () => {
    render(Board);

    const field = screen.getByRole('searchbox', { name: 'Filter tickets' });
    await fireEvent.input(field, { target: { value: 'status:backlog -#2' } });

    expect(card(1)).not.toBeNull();
    expect(card(2)).toBeNull();
    expect(card(3)).toBeNull();

    const backlog = screen.getByRole('heading', { name: 'Backlog' }).closest('section')!;
    expect(backlog.querySelector('.counter')).toHaveTextContent('1 / 2');

    const dev = screen.getByRole('heading', { name: 'Development' }).closest('section')!;
    expect(dev).toHaveTextContent('No matching tickets');

    await fireEvent.keyDown(field, { key: 'Escape' });

    expect(field).toHaveValue('');
    expect(card(3)).not.toBeNull();
    expect(backlog.querySelector('.counter')).toHaveTextContent('2');
  });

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

  it('keeps the column headers to the icon, the name and the count, without the roles that work them', () => {
    render(Board);

    const spec = screen.getByRole('heading', { name: 'Spec' }).closest('section')!;
    expect(spec).not.toHaveTextContent('Planner');

    const dev = screen.getByRole('heading', { name: 'Development' }).closest('section')!;
    expect(dev).not.toHaveTextContent('Frontend');
  });

  it('counts the tickets of each column, also when there are none, and says when a column is empty', () => {
    render(Board);

    const backlog = screen.getByRole('heading', { name: 'Backlog' }).closest('section')!;
    expect(backlog.querySelector('.counter')).toHaveTextContent('2');

    const test = screen.getByRole('heading', { name: 'Test' }).closest('section')!;
    expect(test.querySelector('.counter')).toHaveTextContent('0');
    expect(test).toHaveTextContent('No tickets');
    expect(backlog).not.toHaveTextContent('No tickets');
  });

  it('draws a column header with the default icon and colour, and with the chosen ones once restyled', () => {
    preferences.columns = { dev: { icon: 'eye', color: 'blue' } };
    render(Board);

    const header = (name: string) => screen.getByRole('heading', { name }).closest('section')!.querySelector('[data-icon]')!;

    expect(header('Backlog')).toHaveAttribute('data-icon', 'circle');
    expect(header('Backlog')).toHaveAttribute('data-color', 'gray');
    expect(header('Development')).toHaveAttribute('data-icon', 'eye');
    expect(header('Development')).toHaveAttribute('data-color', 'blue');
  });

  describe('column menu', () => {
    it('edits the icon and colour of the column in a dialog and saves them', async () => {
      const fetchMock = vi.fn(async () => jsonResponse(preferencesFixture()));
      vi.stubGlobal('fetch', fetchMock);
      render(Board);

      await fireEvent.click(screen.getByRole('button', { name: 'Backlog column options' }));
      await fireEvent.click(screen.getByRole('menuitem', { name: 'Edit icon and colour' }));

      const dialog = screen.getByRole('dialog', { name: 'Backlog column' });
      expect(dialog).toBeInTheDocument();

      await fireEvent.click(within(dialog).getByRole('radio', { name: 'Pink' }));

      const [path, init] = fetchMock.mock.calls.at(-1) as unknown as [string, RequestInit];
      expect(path).toBe('/api/preferences');
      expect(init.method).toBe('PUT');
      expect(JSON.parse(init.body as string)).toEqual({
        theme: preferences.theme,
        columns: { backlog: { icon: 'circle', color: 'pink' } },
      });

      const backlog = screen.getByRole('heading', { name: 'Backlog' }).closest('section')!;
      expect(backlog.querySelector('[data-icon]')).toHaveAttribute('data-color', 'pink');

      await fireEvent.click(within(dialog).getByRole('button', { name: 'Done' }));
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });

    it('offers the reset only for a restyled column, and puts the default back', async () => {
      const fetchMock = vi.fn(async () => jsonResponse(preferencesFixture()));
      vi.stubGlobal('fetch', fetchMock);
      preferences.columns = { dev: { icon: 'eye', color: 'blue' } };
      render(Board);

      await fireEvent.click(screen.getByRole('button', { name: 'Backlog column options' }));
      expect(screen.getByRole('menuitem', { name: 'Reset to default' })).toHaveAttribute('aria-disabled', 'true');
      await fireEvent.keyDown(screen.getByRole('menu'), { key: 'Escape' });

      await fireEvent.click(screen.getByRole('button', { name: 'Development column options' }));
      await fireEvent.click(screen.getByRole('menuitem', { name: 'Reset to default' }));

      const [, init] = fetchMock.mock.calls.at(-1) as unknown as [string, RequestInit];
      expect(JSON.parse(init.body as string)).toEqual({ theme: preferences.theme, columns: {} });
    });

    it('keeps its arrow keys out of the board navigation', async () => {
      render(Board);
      card(1).focus();

      await fireEvent.click(screen.getByRole('button', { name: 'Backlog column options' }));
      await fireEvent.keyDown(screen.getByRole('menuitem', { name: 'Edit icon and colour' }), { key: 'ArrowDown' });

      expect(card(2)).not.toHaveFocus();
      expect(screen.getByRole('menuitem', { name: 'Reset to default' })).toHaveFocus();
    });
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
    expect(card(4)).toHaveTextContent('Round 2');
  });

  it('shows the ticket number and its own state, not the column icon, on a card that has no job', () => {
    preferences.columns = { done: { icon: 'archive', color: 'blue' } };
    render(Board);

    expect(card(1)).toHaveTextContent('#1');
    expect(card(1).querySelector('[data-icon]')).toHaveAttribute('data-icon', 'circle-dot');
    expect(card(1).querySelector('[data-icon]')).toHaveAttribute('data-color', 'green');
    expect(card(4).querySelector('[data-icon]')).toHaveAttribute('data-icon', 'circle-check');
    expect(card(4).querySelector('[data-icon]')).toHaveAttribute('data-color', 'green');
  });

  it('shows the icon of the job state on a card that has a job', () => {
    render(Board);

    expect(card(3).querySelector('[data-icon]')).toHaveAttribute('data-icon', 'circle-play');
    expect(card(3).querySelector('[data-icon]')).toHaveAttribute('data-color', 'blue');
  });

  it('names the project on a card only when the board has several projects', () => {
    board.upsert(ticket(1, 'backlog', { project: 2, updated_at: '2026-12-07T11:00:00Z' }));
    projects.set([project(1, { name: 'app' })]);
    const { unmount } = render(Board);

    expect(card(1)).not.toHaveTextContent('docs');

    unmount();
    projects.set([project(1, { name: 'app' }), project(2, { name: 'docs' })]);
    render(Board);

    expect(card(1)).toHaveTextContent('docs');
    expect(card(2)).not.toHaveTextContent('app');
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
  it('shows the PR number on the card when the ticket has one, opening the PR in a new tab without opening the ticket', async () => {
    board.stations = snapshot([
      ticket(1, 'awaiting_approval', { pr: { number: 7, url: 'https://github.com/o/r/pull/7' } }),
    ]).stations;
    const open = vi.fn();
    vi.stubGlobal('open', open);
    render(Board);

    const link = card(1).querySelector('[role="link"]');
    expect(link).not.toBeNull();
    expect(link).toHaveTextContent('#7');

    // `fireEvent` returns false when a handler called preventDefault: the card's own link did not follow.
    const followed = await fireEvent.click(link!);

    expect(followed).toBe(false);
    expect(open).toHaveBeenCalledWith('https://github.com/o/r/pull/7', '_blank', 'noopener');
  });

  it('opens the PR from the keyboard too', async () => {
    board.stations = snapshot([
      ticket(1, 'awaiting_approval', { pr: { number: 7, url: 'https://github.com/o/r/pull/7' } }),
    ]).stations;
    const open = vi.fn();
    vi.stubGlobal('open', open);
    render(Board);

    await fireEvent.keyDown(card(1).querySelector('[role="link"]')!, { key: 'Enter' });

    expect(open).toHaveBeenCalledWith('https://github.com/o/r/pull/7', '_blank', 'noopener');
  });

  it('does not open a PR address that is not a web address', async () => {
    board.stations = snapshot([
      ticket(1, 'awaiting_approval', { pr: { number: 7, url: 'javascript:alert(1)' } }),
    ]).stations;
    const open = vi.fn();
    vi.stubGlobal('open', open);
    render(Board);

    expect(card(1)).toHaveTextContent('#7');
    expect(card(1).querySelector('[role="link"]')).toBeNull();

    await fireEvent.click(card(1).querySelector('.chip svg')!.parentElement!);

    expect(open).not.toHaveBeenCalled();
  });

  it('shows no PR badge when the ticket has none', () => {
    board.stations = snapshot([ticket(1, 'dev')]).stations;
    render(Board);

    expect(card(1).querySelector('[role="link"]')).toBeNull();
  });

  describe('drag and drop', () => {
    /** One dataTransfer for a whole drag: the drag-start writes the ticket id, the drop reads it. */
    function mockDataTransfer(): DataTransfer {
      const data = new Map<string, string>();

      return {
        get types() {
          return [...data.keys()];
        },
        setData(type: string, value: string) {
          data.set(type, value);
        },
        getData(type: string) {
          return data.get(type) ?? '';
        },
        effectAllowed: 'move',
        dropEffect: 'none',
      } as unknown as DataTransfer;
    }

    function column(name: string): HTMLElement {
      return screen.getByRole('heading', { name }).closest('section')!;
    }

    type MoveAnswer = (id: number, station: string) => Response;

    async function loadWithMoves(list: typeof tickets, answer: MoveAnswer) {
      const moves: { path: string; body: { station: string } }[] = [];

      vi.stubGlobal(
        'fetch',
        vi.fn(async (path: string, init?: RequestInit) => {
          if (init?.method === 'POST' && path.endsWith('/move')) {
            const body = JSON.parse(init.body as string) as { station: string };
            const id = Number(path.split('/')[3]);
            moves.push({ path, body });
            return answer(id, body.station);
          }

          return jsonResponse(snapshot(list, 4));
        }),
      );
      await board.load();

      return moves;
    }

    const moved = (id: number, station: string): Response => jsonResponse(ticket(id, station as never));

    it('makes the cards draggable and moves a card dropped on another column', async () => {
      const moves = await loadWithMoves(tickets, moved);
      render(Board);

      expect(card(3)).toHaveAttribute('draggable', 'true');

      const dt = mockDataTransfer();
      fireEvent.dragStart(card(3), { dataTransfer: dt });

      const backlog = column('Backlog');
      fireEvent.dragOver(backlog, { dataTransfer: dt });
      expect(backlog.classList.contains('border-accent')).toBe(true);

      fireEvent.drop(backlog, { dataTransfer: dt });

      await waitFor(() => expect(moves).toEqual([{ path: '/api/tickets/3/move', body: { station: 'backlog' } }]));
      await waitFor(() => expect(column('Backlog').querySelector('[data-ticket-id="3"]')).not.toBeNull());
      expect(column('Development').querySelector('[data-ticket-id="3"]')).toBeNull();
    });

    it('drops on a card of a multi-station column to that card\'s station', async () => {
      const list = [...tickets, ticket(5, 'spec'), ticket(6, 'design')];
      const moves = await loadWithMoves(list, moved);
      render(Board);

      const dt = mockDataTransfer();
      fireEvent.dragStart(card(3), { dataTransfer: dt });
      fireEvent.drop(card(6), { dataTransfer: dt });

      await waitFor(() => expect(moves).toEqual([{ path: '/api/tickets/3/move', body: { station: 'design' } }]));
    });

    it('dropping a card where it already sits sends no move', async () => {
      const moves = await loadWithMoves(tickets, moved);
      render(Board);

      const dt = mockDataTransfer();
      fireEvent.dragStart(card(1), { dataTransfer: dt });
      fireEvent.drop(column('Backlog'), { dataTransfer: dt });

      await new Promise((resolve) => setTimeout(resolve, 50));
      expect(moves).toEqual([]);
    });

    it('ignores drags that carry no ticket and shows the daemon\'s refusal', async () => {
      const moves = await loadWithMoves(tickets, () =>
        jsonResponse({ error: 'conflict', message: 'round 3 of at most 3' }, 409),
      );
      render(Board);

      // A foreign drag (no ticket id) is not accepted.
      fireEvent.dragOver(column('Backlog'), { dataTransfer: mockDataTransfer() });
      expect(column('Backlog').classList.contains('border-accent')).toBe(false);

      const dt = mockDataTransfer();
      fireEvent.dragStart(card(3), { dataTransfer: dt });
      fireEvent.drop(column('Done'), { dataTransfer: dt });

      await waitFor(() => expect(moves).toEqual([{ path: '/api/tickets/3/move', body: { station: 'done' } }]));
      expect(await screen.findByRole('alert')).toHaveTextContent('round 3 of at most 3');
      // The card stays where it was.
      expect(column('Development').querySelector('[data-ticket-id="3"]')).not.toBeNull();
    });
  });
});
