export type Route = { name: 'board' } | { name: 'ticket'; id: number } | { name: 'settings'; page: 'appearance' };

/** Maps a location hash (`#/tickets/12`) to a route; anything unknown is the board. */
export function parseRoute(hash: string): Route {
  const path = hash.replace(/^#\/?/, '');
  const ticket = /^tickets\/(\d+)$/.exec(path);

  if (ticket) {
    return { name: 'ticket', id: Number(ticket[1]) };
  }
  if (path === 'settings' || path === 'settings/appearance') {
    return { name: 'settings', page: 'appearance' };
  }

  return { name: 'board' };
}

export function ticketHref(id: number): string {
  return `#/tickets/${id}`;
}

export const BOARD_HREF = '#/';
export const APPEARANCE_HREF = '#/settings/appearance';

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
