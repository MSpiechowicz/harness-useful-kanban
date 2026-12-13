<script lang="ts">
  import { api } from '$lib/api/client';

  import SettingRow from './SettingRow.svelte';
  import SettingsGroup from './SettingsGroup.svelte';

  let enabled = $state(false);
  let busy = $state(true);
  let error = $state<string | null>(null);

  $effect(() => {
    void update();
  });

  async function update(value?: boolean): Promise<void> {
    busy = true;
    error = null;

    try {
      const setting = await (value === undefined ? api.autopilot() : api.setAutopilot(value));
      enabled = setting.enabled;
    } catch (reason) {
      error = reason instanceof Error ? reason.message : 'Could not reach the autopilot.';
    } finally {
      busy = false;
    }
  }
</script>

<SettingsGroup label="Autopilot">
  <SettingRow
    label="Autopilot"
    description="The PM takes the oldest backlog ticket when nothing is in progress, answers questions, reviews results and dispatches the next role. Approval stays yours."
  >
    {#snippet children({ id, labelId })}
      <button
        {id}
        type="button"
        role="switch"
        aria-labelledby={labelId}
        aria-checked={enabled}
        disabled={busy}
        class="flex h-6 w-11 items-center rounded-full bg-line p-1 aria-checked:bg-accent-fill disabled:opacity-50 sm:ml-auto"
        onclick={() => update(!enabled)}
      >
        <span class="size-4 rounded-full bg-white transition-transform" class:translate-x-5={enabled}></span>
      </button>
    {/snippet}
  </SettingRow>

  {#if error}
    <p role="alert" class="notice-error">{error}</p>
  {/if}
</SettingsGroup>
