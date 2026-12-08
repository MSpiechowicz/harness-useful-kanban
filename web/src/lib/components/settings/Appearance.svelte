<script lang="ts">
  import Monitor from '@lucide/svelte/icons/monitor';
  import Moon from '@lucide/svelte/icons/moon';
  import Sun from '@lucide/svelte/icons/sun';

  import type { ThemePref } from '$lib/api/types';
  import { preferences } from '$lib/stores/preferences.svelte';

  import SettingRow from './SettingRow.svelte';
  import SettingsGroup from './SettingsGroup.svelte';
  import SettingsHeader from './SettingsHeader.svelte';

  const OPTIONS: { value: ThemePref; label: string; icon: typeof Sun }[] = [
    { value: 'system', label: 'System', icon: Monitor },
    { value: 'light', label: 'Light', icon: Sun },
    { value: 'dark', label: 'Dark', icon: Moon },
  ];
</script>

<section aria-labelledby="appearance-heading" class="flex flex-col gap-6">
  <SettingsHeader id="appearance-heading" title="Appearance" description="How the board looks on this machine." />

  <SettingsGroup>
    <SettingRow label="Theme" description="System follows your computer." control={false} layout="value">
      {#snippet children({ labelId })}
        <div role="radiogroup" aria-labelledby={labelId} class="segmented">
          {#each OPTIONS as option (option.value)}
            <label class="segment">
              <input
                type="radio"
                name="theme"
                class="sr-only"
                value={option.value}
                checked={preferences.theme === option.value}
                onchange={() => void preferences.setTheme(option.value)}
              />
              <option.icon size={14} aria-hidden="true" />
              {option.label}
            </label>
          {/each}
        </div>
      {/snippet}
    </SettingRow>
  </SettingsGroup>

  {#if preferences.error}
    <p role="alert" class="notice-error">{preferences.error}</p>
  {/if}
</section>
