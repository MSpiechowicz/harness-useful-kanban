<script lang="ts">
  import { tick } from 'svelte';

  import { api } from '$lib/api/client';
  import type { Job, JobEventRow } from '$lib/api/types';
  import { eventLine, LOG_LINES, mergeEvents } from '$lib/jobs';
  import { jobEvents } from '$lib/stores/jobEvents.svelte';

  let { job }: { job: Job } = $props();

  let rows = $state.raw<JobEventRow[]>([]);
  let loaded = $state(false);
  let failed = $state(false);
  let expanded = $state(false);
  let scroller: HTMLElement | undefined = $state();

  const running = $derived(job.state === 'running');
  // A running job shows its log at once; a finished one reads its history only when the person opens it.
  const wanted = $derived(running || expanded);

  $effect(() => {
    if (!wanted) {
      return;
    }

    void jobEvents.epoch;

    const id = job.id;
    let stale = false;
    const stop = jobEvents.subscribe(id, (event) => add([event]));

    void loadHistory(id, () => stale);

    return () => {
      stale = true;
      stop();
    };
  });

  async function loadHistory(id: number, isStale: () => boolean): Promise<void> {
    let after: number | undefined;
    const history: JobEventRow[] = [];

    try {
      // A job keeps at most 5000 events, 500 to a page, and only the last LOG_LINES are shown.
      do {
        const page = await api.jobEvents(id, { after, limit: 500 });

        history.push(...page.items);
        after = page.next_after ?? undefined;
      } while (after !== undefined && !isStale());
    } catch {
      if (!isStale()) {
        failed = true;
      }

      return;
    }

    if (!isStale()) {
      failed = false;
      loaded = true;
      add(history);
    }
  }

  function add(incoming: JobEventRow[]): void {
    rows = mergeEvents(rows, incoming);

    if (running) {
      void tick().then(() => scroller?.scrollTo({ top: scroller.scrollHeight }));
    }
  }
</script>

<details
  class="mt-2"
  open={running}
  ontoggle={(event) => {
    expanded = event.currentTarget.open;
  }}
>
  <summary class="cursor-pointer text-xs text-fg-2">Log</summary>

  {#if failed}
    <p role="alert" class="notice-error mt-2">Could not load the log.</p>
  {:else if !loaded}
    <p class="mt-2 text-xs text-fg-3">Loading the log…</p>
  {:else if rows.length === 0}
    <p class="mt-2 text-xs text-fg-3">No output yet.</p>
  {/if}

  {#if rows.length > 0}
    <ol
      bind:this={scroller}
      aria-label="Log of {job.key}"
      class="mt-2 max-h-64 overflow-auto rounded-md border border-line bg-surface-1 p-2 font-mono text-xs"
    >
      {#each rows as row (row.id)}
        <li class="break-words whitespace-pre-wrap text-fg-2" data-kind={row.kind}>{eventLine(row.data)}</li>
      {/each}
    </ol>
  {/if}

  {#if rows.length >= LOG_LINES}
    <p class="mt-1 text-xs text-fg-3">Showing the last {LOG_LINES} lines.</p>
  {/if}
</details>
