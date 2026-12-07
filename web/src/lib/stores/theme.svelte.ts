import { MediaQuery, resolveTheme, type ResolvedTheme } from '$lib/design/theme.svelte';
import type { ThemePref } from '$lib/api/types';

import { preferences } from './preferences.svelte';

export class ThemeStore {
  private readonly systemDark: MediaQuery;

  constructor(
    private readonly preference: () => ThemePref,
    systemDark: MediaQuery = new MediaQuery('(prefers-color-scheme: dark)'),
    private readonly root: HTMLElement = document.documentElement,
  ) {
    this.systemDark = systemDark;
  }

  /** The theme actually applied: the preference with `system` resolved against the OS. */
  get resolved(): ResolvedTheme {
    return resolveTheme(this.preference(), this.systemDark.matches);
  }

  /** Writes the resolved theme to `<html data-theme>` once, synchronously (used before the first paint). */
  apply(): void {
    this.root.dataset.theme = this.resolved;
  }

  /** Keeps `<html data-theme>` in step with the preference and the OS; returns a disposer. */
  start(): () => void {
    return $effect.root(() => {
      $effect(() => {
        this.root.dataset.theme = this.resolved;
      });
    });
  }
}

export const theme = new ThemeStore(() => preferences.theme);
