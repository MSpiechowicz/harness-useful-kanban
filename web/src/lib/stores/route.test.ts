import { describe, expect, it } from 'vitest';

import { parseRoute, settingsHref } from './route.svelte';

describe('parseRoute', () => {
  it('reads the routes', () => {
    expect(parseRoute('#/')).toEqual({ name: 'board' });
    expect(parseRoute('#/tickets/12')).toEqual({ name: 'ticket', id: 12 });
  });

  it('reads every settings page, and bare #/settings is appearance', () => {
    expect(parseRoute('#/settings')).toEqual({ name: 'settings', page: 'appearance' });
    expect(parseRoute('#/settings/appearance')).toEqual({ name: 'settings', page: 'appearance' });
    expect(parseRoute('#/settings/squad')).toEqual({ name: 'settings', page: 'squad' });
    expect(parseRoute('#/settings/mcp')).toEqual({ name: 'settings', page: 'mcp' });
    expect(parseRoute('#/settings/projects')).toEqual({ name: 'settings', page: 'projects' });
    expect(parseRoute('#/settings/board')).toEqual({ name: 'settings', page: 'board' });
    expect(parseRoute('#/settings/data')).toEqual({ name: 'settings', page: 'data' });
  });

  it('falls back to the board for anything else, and to appearance for an unknown settings page', () => {
    expect(parseRoute('')).toEqual({ name: 'board' });
    expect(parseRoute('#/tickets/abc')).toEqual({ name: 'board' });
    expect(parseRoute('#/settings/nope')).toEqual({ name: 'settings', page: 'appearance' });
  });

  it('builds the settings hrefs', () => {
    expect(settingsHref('squad')).toBe('#/settings/squad');
    expect(settingsHref('board')).toBe('#/settings/board');
    expect(settingsHref('data')).toBe('#/settings/data');
  });
});
