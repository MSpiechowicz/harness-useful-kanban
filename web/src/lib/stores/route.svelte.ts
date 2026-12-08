export type SettingsPage = 'appearance' | 'squad' | 'mcp' | 'projects' | 'board' | 'data';

export type Route = { name: 'board' } | { name: 'ticket'; id: number } | { name: 'settings'; page: SettingsPage };

const SETTINGS_PAGES: SettingsPage[] = ['appearance', 'squad', 'mcp', 'projects', 'board', 'data'];

/** Maps a location hash (`#/tickets/12`) to a route; anything unknown is the board. */
export function parseRoute(hash: string): Route {
  const path = hash.replace(/^#\/?/, '');
  const ticket = /^tickets\/(\d+)$/.exec(path);

  if (ticket) {
    return { name: 'ticket', id: Number(ticket[1]) };
  }

  const settings = /^settings(?:\/([a-z]+))?$/.exec(path);

  if (settings) {
    const page = settings[1] as SettingsPage | undefined;

    return { name: 'settings', page: page && SETTINGS_PAGES.includes(page) ? page : 'appearance' };
  }

  return { name: 'board' };
}

export function ticketHref(id: number): string {
  return `#/tickets/${id}`;
}

export const BOARD_HREF = '#/';
export const SETTINGS_HREF = '#/settings';
export const APPEARANCE_HREF = '#/settings/appearance';

export function settingsHref(page: SettingsPage): string {
  return `#/settings/${page}`;
}

class Router {
  route = $state<Route>(parseRoute(window.location.hash));

  constructor() {
    window.addEventListener('hashchange', () => {
      this.route = parseRoute(window.location.hash);
    });
  }

  go(href: string): void {
    window.location.hash = href;
  }
}

export const router = new Router();
