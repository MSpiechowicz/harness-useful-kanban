<script lang="ts">
  import { api } from '$lib/api/client';
  import type { DataInfo } from '$lib/api/types';

  import CopyValue from '../ui/CopyValue.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsGroup from './SettingsGroup.svelte';
  import SettingsHeader from './SettingsHeader.svelte';

  let data = $state<DataInfo | null>(null);
  let error = $state<string | null>(null);

  $effect(() => {
    if (data === null) {
      void load();
    }
  });

  async function load(): Promise<void> {
    try {
      data = await api.data();
    } catch (loadError) {
      error = loadError instanceof Error ? loadError.message : 'Could not load the data locations.';
    }
  }
</script>

<section aria-labelledby="data-heading" class="flex flex-col gap-6">
  <SettingsHeader id="data-heading" title="Data" description="Where the daemon keeps its files." />

  {#if error}
    <p role="alert" class="notice-error">{error}</p>
  {:else if data === null}
    <p class="text-sm text-fg-3">Loading…</p>
  {:else}
    <SettingsGroup>
      <SettingRow label="Data directory" description="Holds all the files below." control={false} layout="value">
        <CopyValue value={data.data_dir} label="data directory" />
      </SettingRow>

      <SettingRow label="Database" description="Tickets, jobs and activity." control={false} layout="value">
        <CopyValue value={data.database} label="database path" />
      </SettingRow>

      <SettingRow label="Token file" description="The sign-in token, owner-only." control={false} layout="value">
        <CopyValue value={data.token_file} label="token file path" />
      </SettingRow>

      <SettingRow label="Config file" description="Optional overrides." control={false} layout="value">
        {#if data.config_file}
          <CopyValue value={data.config_file} label="config file path" />
        {:else}
          <span class="text-sm text-fg-3">none — the defaults apply</span>
        {/if}
      </SettingRow>
    </SettingsGroup>

    <p class="text-xs text-fg-3">
      The token file is 0600 on Unix; <code class="font-mono">harness-useful-kanban token</code> prints the token.
      The activity log is append-only — retention and export are not available yet.
    </p>
  {/if}
</section>
