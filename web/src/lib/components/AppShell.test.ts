import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { board } from '$lib/stores/board.svelte';
import { projects } from '$lib/stores/projects.svelte';
import { router } from '$lib/stores/route.svelte';
import { session } from '$lib/stores/session.svelte';
import { activity, jsonResponse, project, snapshot, ticket } from '$lib/testing/fixtures';

import AppShell from './AppShell.svelte';

class QuietEventSource {
  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  addEventListener(): void {}
  close(): void {}
}

function stubDaemon(boardStatus: number, board_view = 'classic'): void {
  vi.stubGlobal('EventSource', QuietEventSource);
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path: string) => {
      if (path === '/api/board') {
        return boardStatus === 200
          ? jsonResponse(snapshot([ticket(1)], 1))
          : jsonResponse({ error: 'unauthorized', message: 'no' }, boardStatus);
      }

      if (path === '/api/projects') {
        return jsonResponse([project(1, { name: 'app' }), project(2, { name: 'docs' })]);
      }

      if (path === '/api/tickets/1') {
        return jsonResponse({
          ...ticket(1),
          description: 'Slow login',
          spec: '',
          acceptance: '',
          route: [],
          created_at: '2026-12-07T09:00:00Z',
        });
      }
      if (path.includes('/activity')) {
        return jsonResponse({ items: [], next_before: null });
      }
      if (path.includes('/comments')) {
        return jsonResponse({ items: [], next_after: null });
      }
      if (path.startsWith('/api/jobs')) {
        return jsonResponse({ items: [], next_before: null });
      }

      if (path === '/api/squad') return jsonResponse({ roles: [] });
      if (path === '/api/queue') return jsonResponse({ waiting: [] });
      return jsonResponse({ theme: 'system', columns: {}, board_view });
    }),
  );
}

beforeEach(() => {
  session.state = 'unknown';
});

afterEach(async () => {
  // The router follows the hash through an event, so let it settle before the next test sets its own.
  window.location.hash = '';
  await new Promise((resolve) => setTimeout(resolve, 10));
  board.reset();
  projects.reset();
  vi.unstubAllGlobals();
});

describe('AppShell', () => {
  it('asks for the token when the board answers 401', async () => {
    stubDaemon(401);
    render(AppShell);

    expect(await screen.findByLabelText('Token')).toBeInTheDocument();
  });

  it('opens the new-ticket form with n, but not while typing, and closes it with Escape', async () => {
    stubDaemon(200);
    render(AppShell);
    await screen.findByRole('button', { name: /new ticket/i });

    await fireEvent.keyDown(window, { key: 'n' });
    const title = await screen.findByLabelText('Title');
    expect(screen.getByRole('dialog')).toBeInTheDocument();

    await fireEvent.keyDown(title, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());

    const search = document.createElement('input');
    document.body.append(search);
    await fireEvent.keyDown(search, { key: 'n' });
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    search.remove();
  });

  it('loads the projects once signed in and again on a project event', async () => {
    stubDaemon(200);
    render(AppShell);

    await waitFor(() => expect(projects.list).toHaveLength(2));
    expect(screen.getByRole('link', { name: 'harness-useful-kanban 2 projects' })).toBeInTheDocument();

    const reads = () => vi.mocked(fetch).mock.calls.filter(([path]) => path === '/api/projects').length;
    const before = reads();

    board.apply({ activity: activity(50, { ticket_id: null, kind: 'comment.created' }), ticket: null });
    expect(reads()).toBe(before);

    board.apply({ activity: activity(51, { ticket_id: null, kind: 'project.created' }), ticket: null });
    await waitFor(() => expect(reads()).toBe(before + 1));
  });

  describe('ticket page', () => {
    it('returns focus to the Reactor card that opened the detail when its diamond is also visible', async () => {
      stubDaemon(200, 'reactor');
      render(AppShell);
      const card = await waitFor(() => {
        const link = document.querySelector<HTMLAnchorElement>('#hud-focus a.card[data-ticket-id="1"]');
        expect(link).toBeInTheDocument();
        return link!;
      });
      card.focus();
      expect(card).toHaveFocus();
      await fireEvent.click(card);
      await screen.findByRole('heading', { level: 1, name: /Ticket 1/ });
      expect(document.querySelector('.reactor')).toHaveAttribute('inert');
      expect(await screen.findByRole('textbox', { name: 'Add a comment' })).toBeInTheDocument();

      await fireEvent.keyDown(window, { key: 'Escape' });
      await waitFor(() => expect(router.route.name).toBe('board'));
      expect(document.querySelector('.reactor')).not.toHaveAttribute('inert');
      expect(card).toHaveFocus();
    });

    async function openTicket(): Promise<void> {
      stubDaemon(200);
      window.location.hash = '#/tickets/1';
      await waitFor(() => expect(router.route).toEqual({ name: 'ticket', id: 1 }));
      render(AppShell);
      await screen.findByRole('heading', { level: 1, name: /Ticket 1/ });
    }

    it('replaces the board instead of overlaying it', async () => {
      await openTicket();

      expect(document.querySelector('[data-ticket-id]')).toBeNull();
      expect(screen.getByRole('link', { name: 'Board' })).toBeInTheDocument();
    });

    it('returns to the board with Escape and focuses the ticket card', async () => {
      await openTicket();

      await fireEvent.keyDown(window, { key: 'Escape' });

      await waitFor(() => expect(document.activeElement).toBe(document.querySelector('[data-ticket-id="1"]')));
      expect(screen.queryByRole('heading', { level: 1, name: /Ticket 1/ })).not.toBeInTheDocument();
    });

    it('takes focus when it opens, so keyboard and screen-reader users land on it', async () => {
      await openTicket();

      await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('article', { name: 'Ticket #1' })));
    });

    it('leaves n to a Select that uses it for typeahead', async () => {
      await openTicket();

      const trigger = screen.getByRole('combobox', { name: 'Move to' });

      trigger.focus();
      await fireEvent.keyDown(trigger, { key: 'n' });

      expect(screen.queryByRole('dialog', { name: 'New ticket' })).not.toBeInTheDocument();
    });

    it('still returns with Escape from a closed Select', async () => {
      await openTicket();

      const trigger = screen.getByRole('combobox', { name: 'Move to' });

      trigger.focus();
      await fireEvent.keyDown(trigger, { key: 'Escape' });

      await waitFor(() => expect(document.querySelector('[data-ticket-id="1"]')).not.toBeNull());
    });

    it('returns to the board from the breadcrumb', async () => {
      await openTicket();

      await fireEvent.click(screen.getByRole('link', { name: 'Board' }));

      await waitFor(() => expect(document.querySelector('[data-ticket-id="1"]')).not.toBeNull());
    });

    it('keeps the page when Escape is used while typing or was already handled', async () => {
      await openTicket();

      const field = await screen.findByRole('textbox', { name: 'Add a comment' });

      await fireEvent.keyDown(field, { key: 'Escape' });
      await new Promise((resolve) => setTimeout(resolve, 30));
      expect(screen.getByRole('heading', { level: 1, name: /Ticket 1/ })).toBeInTheDocument();

      const handled = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });

      handled.preventDefault();
      window.dispatchEvent(handled);
      // Leaving the page goes through a hashchange event, so give a wrong navigation time to show.
      await new Promise((resolve) => setTimeout(resolve, 30));

      expect(screen.getByRole('heading', { level: 1, name: /Ticket 1/ })).toBeInTheDocument();
    });
  });
});
