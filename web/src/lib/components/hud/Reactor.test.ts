import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { MAX_NODES } from '$lib/hud/reactorLayout';
import { board } from '$lib/stores/board.svelte';
import { boardFilter } from '$lib/stores/boardFilter.svelte';
import { preferences } from '$lib/stores/preferences.svelte';
import { activity, badge, job, jsonResponse, preferences as preferencesFixture, snapshot, squadStatus, ticket } from '$lib/testing/fixtures';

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
  it.each([
    ['design', /^Spec:/],
    ['dev', /^Development:/],
  ] as const)('flashes the current sector after a second move to %s during flight', async (station, destination) => {
    stubApi();
    await board.load();
    vi.stubGlobal('matchMedia', () => ({ matches: false }));
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => frames.push(callback));
    const { container } = render(Reactor);
    let now = 1000;
    vi.stubGlobal('performance', { now: () => now });

    const move = async (id: number, target: 'spec' | 'design' | 'dev') => {
      board.apply({
        activity: activity(id, { kind: 'ticket.moved', ticket_id: 1, station: target }),
        ticket: ticket(1, target),
      });
      await tick();
    };

    await move(5, 'spec');
    now += 900;
    frames.shift()!(now);
    await tick();
    expect(container.querySelector('.comet.core')).toBeInTheDocument();
    await move(6, station);
    expect(container.querySelectorAll('.flight')).toHaveLength(1);

    // Allow either a redirected flight or a fresh flight from the intermediate station.
    for (let elapsed = 0; elapsed <= 3000 && frames.length; elapsed += 100) {
      frames.shift()!(now + elapsed);
      await tick();
      if (container.querySelector('.sector.flash')) break;
    }
    expect(container.querySelectorAll('.sector.flash')).toHaveLength(1);
    expect(container.querySelector('.sector.flash')).toHaveAccessibleName(destination);
  });

  it('lands concurrent arrivals at the final slots when a second move reflows the destination', async () => {
    stubApi();
    await board.load();
    vi.stubGlobal('matchMedia', () => ({ matches: false }));
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => frames.push(callback));
    const { container } = render(Reactor);
    vi.stubGlobal('performance', { now: () => 1000 });

    for (const id of [1, 2]) {
      board.apply({
        activity: activity(4 + id, { kind: 'ticket.moved', ticket_id: id, station: 'spec' }),
        ticket: ticket(id, 'spec'),
      });
      await tick();
    }

    frames.shift()!(3200);
    await tick();
    const landings = Array.from(container.querySelectorAll('.flight'), (flight) => {
      const shock = flight.querySelector('.shock')!;
      return [Number(shock.getAttribute('cx')), Number(shock.getAttribute('cy'))];
    });
    expect(landings).toHaveLength(2);

    frames.shift()!(4500);
    await tick();
    const slots = [1, 2].map((id) => {
      const slot = container.querySelector(`a.node[data-ticket-id="${id}"]`)!.parentElement!;
      return slot.getAttribute('style')!.match(/[\d.]+/g)!.map(Number);
    });
    expect(landings).toEqual(expect.arrayContaining(slots));
  });

  it('shares one frame loop across concurrent moves and cancels it on unmount', async () => {
    stubApi();
    await board.load();
    vi.stubGlobal('matchMedia', () => ({ matches: false }));
    const request = vi.fn(() => 42);
    const cancel = vi.fn();
    vi.stubGlobal('requestAnimationFrame', request);
    vi.stubGlobal('cancelAnimationFrame', cancel);
    const { container, unmount } = render(Reactor);

    for (const id of [1, 2]) {
      board.apply({
        activity: activity(4 + id, { kind: 'ticket.moved', ticket_id: id, station: 'spec' }),
        ticket: ticket(id, 'spec'),
      });
      await tick();
    }

    expect(container.querySelectorAll('.flight')).toHaveLength(2);
    expect(container.querySelectorAll('a.node')).toHaveLength(tickets.length - 2);
    expect(screen.getByRole('button', { name: /^Spec: 2 tickets/ })).toBeInTheDocument();
    expect(request).toHaveBeenCalledTimes(1);
    await unmount();
    expect(cancel).toHaveBeenCalledWith(42);
  });

  it('keeps overflow reachable through the keyboard-selected grouped column and recomputes it on filtering', async () => {
    const crowded = Array.from({ length: MAX_NODES }, (_, i) => ticket(i + 1, 'review'));
    const extra = ticket(100, 'security_review', { title: 'Audit' });
    stubApi({ '/api/board': () => jsonResponse(snapshot([ticket(101), ...crowded, extra])) });
    await board.load();
    render(Reactor);

    expect(document.querySelector('.overflow')).toHaveTextContent('+1');
    expect(document.querySelectorAll('a.node')).toHaveLength(MAX_NODES + 1);
    const review = screen.getByRole('button', { name: new RegExp(`^Review: ${MAX_NODES + 1} tickets`) });
    await fireEvent.keyDown(review, { key: 'Enter' });
    expect(review).toHaveAttribute('aria-pressed', 'true');
    expect(document.querySelectorAll('#hud-focus a.card')).toHaveLength(MAX_NODES + 1);
    expect(document.querySelector('a.card[data-ticket-id="100"]')).toHaveAttribute('href', '#/tickets/100');

    await fireEvent.input(screen.getByLabelText(/Ask A.R.I.A./), { target: { value: 'Audit' } });
    expect(document.querySelector('.overflow')).toBeNull();
    expect(document.querySelectorAll('a.node')).toHaveLength(1);
    expect(document.querySelector('a.node')).toHaveAttribute('data-ticket-id', '100');
    expect(document.querySelectorAll('#hud-focus a.card')).toHaveLength(1);
    expect(review).toHaveAccessibleName(/^Review: 1 ticket\./);
  });

  it.each([false, true])('handles a move and its replay once (reduced motion = %s)', async (reduce) => {
    stubApi();
    await board.load();
    vi.stubGlobal('matchMedia', () => ({ matches: reduce }));
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => frames.push(callback));
    const { container } = render(Reactor);
    const find = (selector: string) => container.querySelector(selector);
    expect(find('.flight')).toBeNull();

    const move = {
      activity: activity(5, { kind: 'ticket.moved', station: 'spec', summary: 'Moved to Spec' }),
      ticket: ticket(1, 'spec'),
    };
    const start = 1000;
    vi.stubGlobal('performance', { now: () => start });
    board.apply(move);
    board.apply(move);
    await tick();
    expect(container.querySelectorAll('#hud-activity li')).toHaveLength(1);
    expect(find('#hud-activity')).toHaveTextContent('Moved to Spec');
    expect(find('#hud-focus a.card')).toHaveAttribute('data-ticket-id', '2');
    expect(screen.getByRole('button', { name: /^Spec: 1 ticket\./ })).toBeInTheDocument();
    expect(find('a.node[data-ticket-id="2"]')).toBeInTheDocument();

    if (!reduce) {
      const advance = async (ms: number) => {
        expect(frames).toHaveLength(1);
        frames.shift()!(start + ms);
        await tick();
      };
      expect(find('a.node[data-ticket-id="1"]')).toBeNull();
      expect(container.querySelectorAll('.flight')).toHaveLength(1);
      expect(find('.guide')).toBeInTheDocument();
      expect(container.querySelectorAll('.reticle-tick')).toHaveLength(4);
      await advance(500);
      expect(container.querySelectorAll('.shock')).toHaveLength(1);
      await advance(1300);
      expect(find('.comet.core')).toBeInTheDocument();
      expect(container.querySelectorAll('.spark').length).toBeGreaterThan(20);
      await advance(2200);
      expect(container.querySelectorAll('.shock')).toHaveLength(2);
      expect(find('.sector.flash')).toHaveAccessibleName(/^Spec:/);
      await advance(3500);
    }
    expect(frames).toHaveLength(0);
    expect(find('.flight')).toBeNull();
    expect(find('.sector.flash')).toBeNull();
    expect(find('a.node[data-ticket-id="1"]')).toBeInTheDocument();

    stubApi({ '/api/board': () => jsonResponse(snapshot([ticket(1, 'done')], 6)) });
    await board.load();
    expect(screen.getByRole('button', { name: /^Done: 1 ticket\./ })).toBeInTheDocument();
    expect(container.querySelectorAll('a.node')).toHaveLength(1);
    expect(find('a.node')).toHaveAttribute('data-ticket-id', '1');
    expect(find('.flight')).toBeNull();
    expect(frames).toHaveLength(0);
  });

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
  it('restores the checked radio and tab stop after the server rejects the switch', async () => {
    let finish!: (response: Response) => void;
    const save = new Promise<Response>((resolve) => (finish = resolve));
    vi.stubGlobal('fetch', vi.fn(() => save));
    render(ViewSwitch);
    const classic = screen.getByRole('radio', { name: 'Classic' });
    const reactor = screen.getByRole('radio', { name: 'Reactor' });

    await fireEvent.click(reactor);
    expect(reactor).toBeChecked();
    expect(reactor.tabIndex).toBe(0);
    finish(jsonResponse({ error: 'unavailable' }, 503));
    await waitFor(() => expect(classic).toBeChecked());
    expect(classic.tabIndex).toBe(0);
    expect(reactor).not.toBeChecked();
    expect(reactor.tabIndex).toBe(-1);
    expect(localStorage.getItem('board-view')).toBe('classic');
  });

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
