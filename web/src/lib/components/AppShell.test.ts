import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { board } from '$lib/stores/board.svelte';
import { session } from '$lib/stores/session.svelte';
import { jsonResponse, snapshot, ticket } from '$lib/testing/fixtures';

import AppShell from './AppShell.svelte';

class QuietEventSource {
  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  addEventListener(): void {}
  close(): void {}
}

function stubDaemon(boardStatus: number): void {
  vi.stubGlobal('EventSource', QuietEventSource);
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path: string) => {
      if (path === '/api/board') {
        return boardStatus === 200
          ? jsonResponse(snapshot([ticket(1)], 1))
          : jsonResponse({ error: 'unauthorized', message: 'no' }, boardStatus);
      }

      return jsonResponse({ theme: 'system' });
    }),
  );
}

beforeEach(() => {
  session.state = 'unknown';
});

afterEach(() => {
  board.reset();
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
});
