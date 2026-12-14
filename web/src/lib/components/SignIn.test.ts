import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse } from '$lib/testing/fixtures';

import SignIn from './SignIn.svelte';

afterEach(() => {
  vi.unstubAllGlobals();
});

function stubFetch() {
  const calls: { path: string; body: unknown }[] = [];
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path: string, init?: RequestInit) => {
      calls.push({ path, body: init?.body ? JSON.parse(init.body as string) : undefined });

      return jsonResponse({}, 204);
    }),
  );

  return calls;
}

describe('SignIn', () => {
  it('highlights only the selected sign-in method', async () => {
    render(SignIn);

    for (const name of ['Token', 'Password', 'Token']) {
      const selected = screen.getByRole('tab', { selected: true, name });
      expect(selected).toHaveClass('btn-primary');
      expect(selected).not.toHaveClass('btn-ghost');
      expect(screen.getByRole('tab', { selected: false })).not.toHaveClass('btn-primary');
      await fireEvent.click(screen.getByRole('tab', { selected: false }));
    }
  });

  it('signs in with the daemon token', async () => {
    const calls = stubFetch();
    render(SignIn);

    await fireEvent.input(screen.getByLabelText('Token'), { target: { value: 'the-token' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Sign in' }));

    await waitFor(() => expect(calls).toEqual([{ path: '/api/session', body: { token: 'the-token' } }]));
  });

  it('signs in with a username and password', async () => {
    const calls = stubFetch();
    render(SignIn);

    await fireEvent.click(screen.getByRole('tab', { name: 'Password' }));
    await fireEvent.input(screen.getByLabelText('Username'), { target: { value: 'alice' } });
    await fireEvent.input(screen.getByLabelText('Password'), { target: { value: 's3cret' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Sign in' }));

    await waitFor(() =>
      expect(calls).toEqual([{ path: '/api/session', body: { username: 'alice', password: 's3cret' } }]),
    );
  });

  it('shows the daemon\'s refusal when the credentials are wrong', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => jsonResponse({ error: 'unauthorized', message: 'a valid token is required' }, 401)),
    );
    render(SignIn);

    await fireEvent.input(screen.getByLabelText('Token'), { target: { value: 'wrong' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Sign in' }));

    expect(await screen.findByRole('alert')).toHaveTextContent(/not accepted/i);
  });
});
