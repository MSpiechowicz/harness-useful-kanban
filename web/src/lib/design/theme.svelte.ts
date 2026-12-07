import type { ThemePref } from '$lib/api/types';

export type ResolvedTheme = 'dark' | 'light';

const THEME_CACHE_KEY = 'harness-kanban:theme';

/** Reactive wrapper around a CSS media query (`prefers-color-scheme`). */
export class MediaQuery {
  matches = $state(false);

  private readonly list: MediaQueryList | null;
  private readonly onChange = (event: MediaQueryListEvent): void => {
    this.matches = event.matches;
  };

  constructor(query: string, source: Pick<Window, 'matchMedia'> = window) {
    this.list = typeof source.matchMedia === 'function' ? source.matchMedia(query) : null;
    this.matches = this.list?.matches ?? false;
    this.list?.addEventListener('change', this.onChange);
  }

  destroy(): void {
    this.list?.removeEventListener('change', this.onChange);
  }
}

export function isThemePref(value: unknown): value is ThemePref {
  return value === 'system' || value === 'light' || value === 'dark';
}

/** `system` follows the OS; explicit choices win. */
export function resolveTheme(preference: ThemePref, systemPrefersDark: boolean): ResolvedTheme {
  if (preference === 'system') {
    return systemPrefersDark ? 'dark' : 'light';
  }

  return preference;
}

/** The last theme preference seen, kept in localStorage so the first paint needs no network. */
export function readCachedTheme(): ThemePref {
  try {
    const cached = localStorage.getItem(THEME_CACHE_KEY);

    return isThemePref(cached) ? cached : 'system';
  } catch {
    return 'system';
  }
}

export function writeCachedTheme(preference: ThemePref): void {
  try {
    localStorage.setItem(THEME_CACHE_KEY, preference);
  } catch {
    // Storage can be blocked; the server copy still wins on the next sign-in.
  }
}
