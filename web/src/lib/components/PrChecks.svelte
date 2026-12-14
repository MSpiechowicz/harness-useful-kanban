<script lang="ts">
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import CircleDashed from '@lucide/svelte/icons/circle-dashed';
  import CircleX from '@lucide/svelte/icons/circle-x';
  import GitMerge from '@lucide/svelte/icons/git-merge';
  import LoaderCircle from '@lucide/svelte/icons/loader-circle';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Wrench from '@lucide/svelte/icons/wrench';
  import { api } from '$lib/api/client';
  import type { PrAction, PrStatus, TicketSummary } from '$lib/api/types';
  import { checksFor, prChecks } from '$lib/stores/prChecks';
  import { projects } from '$lib/stores/projects.svelte';
  import { board } from '$lib/stores/board.svelte';

  let { ticket, compact = false }: { ticket: TicketSummary; compact?: boolean } = $props();
  const project = $derived(ticket.project == null ? projects.list[0] : projects.list.find(p => p.id === ticket.project));
  const key = $derived(JSON.stringify([project?.id, project?.slug, ticket.pr?.number, ticket.pr?.url, ticket.job?.id, ticket.job?.state]));
  const repairing = $derived(ticket.job && ['queued', 'running', 'parked'].includes(ticket.job.state));
  const labels = { passed: 'CI passed', failed: 'CI failed', pending: 'CI pending', none: 'No checks' };
  const tones = { passed: 'tone-green', failed: 'tone-red', pending: 'tone-yellow', none: '' };
  const icons = { passed: CircleCheck, failed: CircleX, pending: LoaderCircle, none: CircleDashed };
  let status = $state.raw<PrStatus | null>(null);
  const failedCount = $derived(status?.failures.length ?? 0);
  let error = $state('');
  let message = $state('');
  let busy = $state(false);
  let loading = $state(false);
  let details = $state('');
  let panel = $state<'approve' | 'fix' | null>(null);
  let request = 0;

  async function refresh(id: number) {
    const current = ++request;
    loading = true;
    try {
      const result = await checksFor(id, key).load(id);
      if (current !== request) return;
      if (result.head !== status?.head || result.state !== status?.state) {
        panel = null;
        details = '';
      }
      status = result;
      error = '';
    } catch (e) {
      if (current !== request) return;
      status = null;
      error = e instanceof Error ? e.message : 'Unable to load checks.';
    } finally {
      if (current === request) loading = false;
    }
  }

  $effect(() => {
    if (project?.forge !== 'github') return;
    // Refresh immediately when the runner publishes its repair.
    const id = ticket.id;
    const jobState = ticket.job?.state;
    const interval = jobState === 'running' ? 15000 : compact ? 60000 : 30000;
    const entry = checksFor(id, key);
    status = entry.status;
    loading = false;
    error = message = '';
    panel = null;
    const remaining = entry.updated + interval - Date.now();
    const immediate = !entry.status || entry.pending || remaining <= 0;
    if (immediate) void refresh(id);

    function poll() {
      if (!document.hidden && !busy && !loading) void refresh(id);
      timer = setTimeout(poll, interval);
    }
    let timer = setTimeout(poll, immediate ? interval : remaining);
    return () => {
      request++;
      clearTimeout(timer);
    };
  });

  async function act(body: PrAction) {
    if (busy || loading || repairing) return;
    busy = true;
    error = message = '';
    try {
      const updated = await api.prAction(ticket.id, body);
      prChecks.delete(ticket.id);
      board.upsert(updated);
      panel = null;
      if (body.action !== 'approve') {
        if (body.action === 'retry') message = 'Retry requested on GitHub.';
        await refresh(ticket.id);
      }
    } catch (e) {
      prChecks.delete(ticket.id);
      error = e instanceof Error ? e.message : 'Action failed.';
      if (body.action !== 'fix') {
        panel = null;
        status = null;
      }
    } finally {
      busy = false;
    }
  }
</script>

{#if project?.forge === 'github'}
  {#snippet badge()}
    {#if status}
      <span class="chip {tones[status.state]}" title={status.failures.map(f => f.name).join(', ') || status.head}>
        {labels[status.state]}
      </span>
    {:else}
      <span class="chip">{loading ? 'Checking CI…' : 'CI unavailable'}</span>
    {/if}
  {/snippet}
  {#if compact}
    {@render badge()}
  {:else}
    <!-- One grid for every row of the card: [status icon | text | action]. Rows without a status icon start at the edge. -->
    <section class="mt-5" aria-labelledby="checks-heading">
      <h2 id="checks-heading" class="mb-2 text-xs font-semibold text-fg-2">Checks</h2>
      <div class="overflow-hidden rounded-md border border-line-strong bg-surface-1 text-sm" role="group" aria-label="Pull request checks">
        {#snippet refreshButton()}
          <button type="button" class="btn btn-icon btn-sm" aria-label="Refresh" title="Refresh checks"
            disabled={busy || loading} onclick={() => refresh(ticket.id)}>
            <RefreshCw size={14} class={loading ? 'animate-spin' : ''} aria-hidden="true" />
          </button>
        {/snippet}
        <div class="checks-row">
          {#if status}
            {@const Icon = repairing ? LoaderCircle : icons[status.state]}
            <span class="{repairing ? 'tone-yellow' : tones[status.state] || 'text-fg-3'} flex">
              <Icon size={16} class={repairing || status.state === 'pending' ? 'animate-spin' : ''} aria-hidden="true" />
            </span>
            <span class="flex min-w-0 items-baseline gap-2">
              <span class="font-semibold {repairing ? 'tone-yellow' : tones[status.state]}" title={status.failures.map(f => f.name).join(', ') || undefined}>
                {repairing ? 'Fixing CI' : labels[status.state]}
              </span>
              <code class="text-xs text-fg-3">{status.head.slice(0, 7)}</code>
            </span>
          {:else}
            <span class="flex text-fg-3"><CircleDashed size={16} aria-hidden="true" /></span>
            <span class="text-fg-2">{loading ? 'Checking CI…' : 'CI unavailable'}</span>
          {/if}
          {@render refreshButton()}
        </div>

        {#if status}
          {@const head = status.head}
          {#each status.failures as failure}
            <div class="checks-row border-t border-line">
              <span class="tone-red flex"><CircleX size={16} aria-hidden="true" /></span>
              <span class="min-w-0 break-words text-fg">{failure.name}</span>
              {#if failure.job !== null}
                {@const job = failure.job}
                <button type="button" class="btn btn-icon btn-sm" aria-label={'Retry ' + failure.name} title="Retry this check"
                  disabled={busy || loading || !!repairing} onclick={() => act({ action: 'retry', head, job })}>
                  <RotateCcw size={14} aria-hidden="true" />
                </button>
              {:else}
                <span></span>
              {/if}
            </div>
          {/each}

          {#if message}
            <p role="status" class="checks-row checks-row-plain border-t border-line text-fg-2">{message}</p>
          {/if}

          {#if repairing}
            <p role="status" class="checks-row checks-row-plain border-t border-line font-medium text-fg-2">
              {ticket.job?.state === 'queued' ? 'Repair queued' : 'Backend is fixing'}
            </p>
          {:else if status.state === 'failed'}
            {#if panel === 'fix'}
              <div class="space-y-2 border-t border-line px-3 pt-3 pb-3">
                <label class="block text-xs font-medium text-fg-2">Error details <span class="font-normal text-fg-3">(optional)</span>
                  <textarea class="field mt-1.5 block resize-y" rows="3" maxlength="4000" placeholder="Add context or paste an error…" bind:value={details}></textarea>
                </label>
                <div class="flex justify-end gap-2">
                  <button type="button" class="btn btn-ghost btn-sm" disabled={busy} onclick={() => { panel = null; error = ''; }}>Cancel</button>
                  <button type="button" class="btn btn-primary btn-sm" disabled={busy || loading} onclick={() => act({ action: 'fix', head, details })}>
                    <Wrench size={14} aria-hidden="true" />{busy ? 'Preparing…' : 'Queue fix'}
                  </button>
                </div>
              </div>
            {:else}
              <div class="checks-row checks-row-plain border-t border-line">
                <span class="truncate font-medium text-fg-2">{failedCount === 1 ? '1 check failed' : `${failedCount} checks failed`}</span>
                <button type="button" class="btn btn-primary btn-sm" disabled={busy}
                  title="Backend reads the failed logs and pushes a fix to PR #{ticket.pr?.number}"
                  onclick={() => { panel = 'fix'; message = ''; }}>
                  <Wrench size={14} aria-hidden="true" />Fix CI
                </button>
              </div>
            {/if}
          {:else if project.solo_approval && status.state === 'passed'}
            {#if panel === 'approve'}
              <div class="space-y-2 border-t border-line p-3">
                <p class="leading-5 text-fg-2">Merge PR #{ticket.pr?.number} at {head.slice(0, 7)} into {project.base_branch} and mark this ticket done?</p>
                <div class="flex justify-end gap-2">
                  <button type="button" class="btn btn-ghost btn-sm" disabled={busy} onclick={() => panel = null}>Cancel</button>
                  <button type="button" class="btn btn-primary btn-sm" disabled={busy || loading} onclick={() => act({ action: 'approve', head })}>Confirm merge</button>
                </div>
              </div>
            {:else}
              <div class="checks-row checks-row-plain border-t border-line">
                <span class="truncate font-medium text-fg-2">All checks passed</span>
                <button type="button" class="btn btn-primary btn-sm" disabled={busy} onclick={() => panel = 'approve'}>
                  <GitMerge size={14} aria-hidden="true" />Approve &amp; merge
                </button>
              </div>
            {/if}
          {/if}
        {/if}
      </div>
      {#if error}<p role="alert" class="notice-error mt-2">{error}</p>{/if}
    </section>
  {/if}
{/if}

<style>
  .checks-row {
    display: grid;
    grid-template-columns: 16px minmax(0, 1fr) auto;
    column-gap: 10px;
    align-items: center;
    min-height: 44px;
    padding: 6px 8px 6px 12px;
  }

  .checks-row-plain {
    grid-template-columns: minmax(0, 1fr) auto;
  }
</style>
