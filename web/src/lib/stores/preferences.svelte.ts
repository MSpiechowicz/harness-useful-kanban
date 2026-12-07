import { api } from '$lib/api/client';
import type { ThemePref } from '$lib/api/types';
import { readCachedTheme, writeCachedTheme } from '$lib/design/theme.svelte';

class PreferencesStore {
  /** Starts from the localStorage cache so the first paint is right before the server answers. */
  theme = $state<ThemePref>(readCachedTheme());
  error = $state<string | null>(null);

  async load(): Promise<void> {
    const preferences = await api.preferences();

    this.theme = preferences.theme;
    writeCachedTheme(preferences.theme);
  }

  /** Applies the choice at once and saves it; a failed save puts the previous choice back. */
  async setTheme(theme: ThemePref): Promise<void> {
    const previous = this.theme;

    this.error = null;
    this.theme = theme;
    writeCachedTheme(theme);

    try {
      await api.setPreferences({ theme });
    } catch (error) {
      this.theme = previous;
      writeCachedTheme(previous);
      this.error = error instanceof Error ? error.message : 'Could not save the setting.';
    }
  }
}

export const preferences = new PreferencesStore();
