<script lang="ts">
  import type { ThemePref } from '$lib/api/types';
  import { preferences } from '$lib/stores/preferences.svelte';

  const OPTIONS: { value: ThemePref; label: string; hint: string }[] = [
    { value: 'system', label: 'System', hint: 'Follow the operating system.' },
    { value: 'light', label: 'Light', hint: 'Always use the light theme.' },
    { value: 'dark', label: 'Dark', hint: 'Always use the dark theme.' },
  ];
</script>

<section aria-labelledby="appearance-heading">
  <h1 id="appearance-heading" class="text-xl">Appearance</h1>

  <fieldset class="mt-6 flex flex-col gap-2">
    <legend class="label">Theme</legend>

    {#each OPTIONS as option (option.value)}
      <label class="choice">
        <input
          type="radio"
          name="theme"
          class="mt-0.5 accent-accent-fill"
          value={option.value}
          checked={preferences.theme === option.value}
          onchange={() => void preferences.setTheme(option.value)}
        />
        <span>
          <span class="block text-sm text-fg">{option.label}</span>
          <span class="block text-xs text-fg-3">{option.hint}</span>
        </span>
      </label>
    {/each}
  </fieldset>

  {#if preferences.error}
    <p role="alert" class="notice-error mt-4">{preferences.error}</p>
  {/if}
</section>
