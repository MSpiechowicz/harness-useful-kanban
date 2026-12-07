import { afterEach, describe, expect, it, vi } from 'vitest';

import { api, ApiError, UnauthorizedError } from '$lib/api/client';

import { session } from './session.svelte';

afterEach(() => {
  vi.restoreAllMocks();
  session.state = 'unknown';
  session.error = null;
});

describe('signOut', () => {
  it('signs out when the session was already revoked', async () => {
    session.state = 'signed-in';
    vi.spyOn(api, 'deleteSession').mockRejectedValue(new UnauthorizedError('revoked'));

    await session.signOut();

    expect(session.state).toBe('signed-out');
    expect(session.error).toBeNull();
  });

  it('stays signed in and reports an error when the daemon fails', async () => {
    session.state = 'signed-in';
    vi.spyOn(api, 'deleteSession').mockRejectedValue(new ApiError(500, 'internal', 'broken'));

    await session.signOut();

    expect(session.state).toBe('signed-in');
    expect(session.error).not.toBeNull();
  });
});
