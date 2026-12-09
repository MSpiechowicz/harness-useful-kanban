<script lang="ts">
  import { api } from '$lib/api/client';
  import type { DataInfo } from '$lib/api/types';

  import CopyValue from '../ui/CopyValue.svelte';
  import Select, { type SelectOption } from '../ui/Select.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsGroup from './SettingsGroup.svelte';
  import SettingsHeader from './SettingsHeader.svelte';

  const RETENTION_OPTIONS: SelectOption[] = [
    { value: '', label: 'Keep forever' },
    { value: '7', label: '7 days' },
    { value: '30', label: '30 days' },
    { value: '90', label: '90 days' },
    { value: '365', label: '365 days' },
  ];

  let data = $state<DataInfo | null>(null);
  let error = $state<string | null>(null);
  let saving = $state(false);

  const retentionValue = $derived(data === null || data.retention_days === null ? '' : String(data.retention_days));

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

  async function saveRetention(value: string): Promise<void> {
    if (data === null || saving) {
      return;
    }

    const days = value === '' ? null : Number(value);

    if (data.retention_days === days) {
      return;
    }

    saving = true;
    error = null;

    try {
      data = await api.updateData({ retention_days: days });
    } catch (saveError) {
      error = saveError instanceof Error ? saveError.message : 'Could not save the retention.';
    } finally {
      saving = false;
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

      <SettingRow
        label="Database"
        description={data.database_kind === 'libsql' ? 'The libSQL team database — tickets, jobs and activity.' : 'Tickets, jobs and activity.'}
        control={false}
        layout="value"
      >
        <CopyValue value={data.database} label="database location" />
        {#if data.database_kind === 'libsql'}
          <span class="text-sm {data.database_reachable ? 'text-fg-3' : 'notice-error'}">
            {data.database_reachable ? 'reachable' : 'unreachable'}
          </span>
        {/if}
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

    <SettingsGroup title="Retention">
      <SettingRow
        label="Activity log"
        description="Rows older than this are pruned by the daemon, at start and hourly."
      >
        {#snippet children({ id, labelId })}
          <Select
            {id}
            labelledby={labelId}
            options={RETENTION_OPTIONS}
            value={retentionValue}
            disabled={saving}
            onchange={saveRetention}
          />
        {/snippet}
      </SettingRow>
    </SettingsGroup>

    <SettingsGroup title="Export">
      <SettingRow label="Activity log" description="The whole log, oldest first, as a file download." control={false} layout="value">
        <div class="flex gap-2">
          <a class="btn btn-sm" href="/api/activity/export?format=json" download>JSON</a>
          <a class="btn btn-sm" href="/api/activity/export?format=csv" download>CSV</a>
        </div>
      </SettingRow>
    </SettingsGroup>

    <p class="text-xs text-fg-3">
      The token file is 0600 on Unix; <code class="font-mono">harness-useful-kanban token</code> prints the token.
      The activity log is append-only except for the retention prune above.
    </p>
  {/if}
</section>
