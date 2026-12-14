import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { projects } from '$lib/stores/projects.svelte';
import { board } from '$lib/stores/board.svelte';
import { jsonResponse, project, ticket } from '$lib/testing/fixtures';
import PrChecks from './PrChecks.svelte';

afterEach(() => {
  cleanup();
  projects.reset();
  board.reset();
  vi.unstubAllGlobals();
});

function show(state: string, solo = false, compact = false) {
  projects.set([project(14, { forge: 'github', solo_approval: solo })]);
  const card = ticket(2, 'awaiting_approval', { project: 14, pr: { number: 1, url: 'https://github.com/o/r/pull/1' } });
  const actions: unknown[] = [];
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init?: RequestInit) => {
    if (init?.method === 'POST') {
      actions.push(JSON.parse(String(init.body)));
      return jsonResponse(card);
    }
    const failures = state === 'failed' ? [{ name: 'Windows', job: 42 }] : [];
    return jsonResponse({ head: '123456789', state, failures });
  }));
  render(PrChecks, { ticket: card, compact });
  return actions;
}

it('asks for confirmation before merging the reviewed commit', async () => {
  const calls = show('passed', true);
  await fireEvent.click(await screen.findByText('Approve & merge'));
  expect(calls).toEqual([]);
  await fireEvent.click(screen.getByText('Confirm merge'));
  await waitFor(() => expect(calls).toEqual([{ action: 'approve', head: '123456789' }]));
});

it('shows green checks without granting team projects approval', async () => {
  show('passed');
  expect(await screen.findByText('CI passed')).toBeVisible();
  expect(screen.queryByText('Approve & merge')).toBeNull();
});

it('shows failures on compact cards without nested buttons', async () => {
  show('failed', true, true);
  expect(await screen.findByText('CI failed')).toBeVisible();
  expect(screen.queryByRole('button')).toBeNull();
});

it('retries only the selected check', async () => {
  const calls = show('failed');
  await fireEvent.click(await screen.findByRole('button', { name: 'Retry Windows' }));
  await waitFor(() => expect(calls).toEqual([{ action: 'retry', head: '123456789', job: 42 }]));
});

it('queues the repair with user diagnostics and no move', async () => {
  const calls = show('failed', true);
  await fireEvent.click(await screen.findByText('Fix CI'));
  await fireEvent.input(screen.getByLabelText(/Error details/), { target: { value: 'unused mut' } });
  await fireEvent.click(screen.getByText('Queue fix'));
  await waitFor(() => expect(calls).toEqual([{ action: 'fix', head: '123456789', details: 'unused mut' }]));
});

it('reuses failed checks across board → ticket → board and still allows manual refresh', async () => {
  show('failed', true, true);
  await screen.findByText('CI failed');
  const card = ticket(2, 'awaiting_approval', { project: 14, pr: { number: 1, url: 'https://github.com/o/r/pull/1' } });
  cleanup();
  render(PrChecks, { ticket: card });
  expect(screen.getByText('CI failed')).toBeVisible();
  expect(fetch).toHaveBeenCalledTimes(1);
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(2));
  cleanup();
  render(PrChecks, { ticket: card, compact: true });
  expect(screen.getByText('CI failed')).toBeVisible();
  expect(fetch).toHaveBeenCalledTimes(2);
});

it('keeps the form open when GitHub has no actionable diagnostics', async () => {
  show('failed');
  await fireEvent.click(await screen.findByText('Fix CI'));
  vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ error: 'conflict', message: 'Paste the failing log.' }, 409)));
  await fireEvent.click(screen.getByText('Queue fix'));
  expect(await screen.findByRole('alert')).toHaveTextContent('Paste the failing log.');
  expect(screen.getByLabelText(/Error details/)).toBeVisible();
  expect(screen.queryByText(/repair queued/i)).toBeNull();
});
