<script lang="ts">
  import { api } from '$lib/api/client';
  import type { DataInfo } from '$lib/api/types';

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

<section aria-labelledby="data-heading">
  <h1 id="data-heading" class="text-xl">Data</h1>
  <p class="mt-1 text-sm text-fg-3">Where the daemon keeps its files.</p>

  {#if error}
    <p role="alert" class="notice-error mt-4">{error}</p>
  {:else if data === null}
    <p class="mt-6 text-sm text-fg-3">Loading…</p>
  {:else}
    <dl class="card mt-6 flex flex-col gap-3">
      <div>
        <dt class="label">Data directory</dt>
        <dd class="font-mono text-sm text-fg">{data.data_dir}</dd>
      </div>
      <div>
        <dt class="label">Database (tickets, jobs, the squad, the activity log)</dt>
        <dd class="font-mono text-sm text-fg">{data.database}</dd>
      </div>
      <div>
        <dt class="label">Token file</dt>
        <dd class="font-mono text-sm text-fg">{data.token_file}</dd>
      </div>
      <div>
        <dt class="label">Config file</dt>
        <dd class="font-mono text-sm text-fg">{data.config_file ?? 'none — the defaults apply'}</dd>
      </div>
    </dl>

    <p class="mt-4 text-xs text-fg-3">
      The token file is 0600 on Unix; <code class="font-mono">harness-useful-kanban token</code> prints the token.
      The activity log is append-only — retention and export are not available yet.
    </p>
  {/if}
</section>
