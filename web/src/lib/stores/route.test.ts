import { describe, expect, it } from 'vitest';

import { parseRoute } from './route.svelte';

describe('parseRoute', () => {
  it('reads the three routes', () => {
    expect(parseRoute('#/')).toEqual({ name: 'board' });
    expect(parseRoute('#/tickets/12')).toEqual({ name: 'ticket', id: 12 });
    expect(parseRoute('#/settings/appearance')).toEqual({ name: 'settings', page: 'appearance' });
  });

  it('falls back to the board for anything else', () => {
    expect(parseRoute('')).toEqual({ name: 'board' });
    expect(parseRoute('#/tickets/abc')).toEqual({ name: 'board' });
  });
});
