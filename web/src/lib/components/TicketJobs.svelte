<script lang="ts">
  import { untrack } from 'svelte';

  import { api } from '$lib/api/client';
  import type { Job, JobBadge, StationId } from '$lib/api/types';
  import { formatTime } from '$lib/format';
  import { isOpen, ROLE_LABELS, roleForStation, STATE_LABELS } from '$lib/jobs';

  import JobLog from './JobLog.svelte';
  import JobStateDot from './JobStateDot.svelte';

  let {
    ticketId,
    station,
    badge,
    updatedAt,
  }: {
    ticketId: number;
    station: StationId;
    /** The card's live job badge; any change to it, or to the ticket, reloads the list. */
    badge: JobBadge | null;
    updatedAt: string | undefined;
  } = $props();

  let jobs: Job[] = $state([]);
  let loaded = $state(false);
  let error: string | null = $state(null);
  let busy = $state(false);
  let loadingMore = $state(false);
  /** The `next_before` of the last page loaded; null when there are no more jobs. */
  let nextBefore: number | null = $state(null);
  let request = 0;
  let previousTicket = $state(untrack(() => ticketId));

  const role = $derived(roleForStation(station));
  const hasOpenJob = $derived(jobs.some((job) => isOpen(job.state)) || (badge !== null && isOpen(badge.state)));
  const canDispatch = $derived(loaded && role !== undefined && !hasOpenJob);

  // The daemon bumps the ticket's `updated_at` on every job transition, and the badge carries the newest
  // job's id and state, so a job event for this ticket reaches here as one of these changing. Navigating to
  // another ticket drops the previous list at once instead of showing it until the new load returns.
  $effect(() => {
    void ticketId;
    void updatedAt;
    void badge?.id;
    void badge?.state;

    if (ticketId !== untrack(() => previousTicket)) {
      previousTicket = ticketId;
      jobs = [];
      loaded = false;
      error = null;
      nextBefore = null;
    }

    void load();
  });

  async function load(): Promise<void> {
    const current = ++request;

    try {
      const page = await api.jobs({ ticket: ticketId });

      if (current === request) {
        // Merge the fresh first page with the older pages already loaded ("Load more"); jobs are append-only,
        // so an id never appears twice.
        const fresh = new Set(page.items.map((job) => job.id));
        jobs = [...page.items, ...jobs.filter((job) => !fresh.has(job.id))];
        nextBefore = page.next_before;
        loaded = true;
      }
    } catch {
      // The list is secondary; the ticket itself already shows its own error.
    }
  }

  async function loadMore(): Promise<void> {
    if (nextBefore === null || loadingMore) {
      return;
    }

    loadingMore = true;
    error = null;

    try {
      const page = await api.jobs({ ticket: ticketId, before: nextBefore });
      jobs = [...jobs, ...page.items];
      nextBefore = page.next_before;
    } catch {
      error = 'Could not load more jobs.';
    } finally {
      loadingMore = false;
    }
  }

  async function run(action: () => Promise<unknown>, fallback: string): Promise<void> {
    busy = true;
    error = null;

    try {
      await action();
    } catch (failure) {
      error = failure instanceof Error ? failure.message : fallback;
    } finally {
      busy = false;
    }

    await load();
  }

  function dispatch(): Promise<void> {
    return run(() => api.dispatchJob(ticketId), 'Could not dispatch the job.');
  }

  function cancel(job: Job): Promise<void> {
    return run(() => api.cancelJob(job.id), 'Could not cancel the job.');
  }
</script>

<section aria-labelledby="jobs-heading">
  <div class="flex items-center justify-between gap-3">
    <h3 id="jobs-heading" class="text-sm text-fg-2">Jobs</h3>

    {#if canDispatch && role}
      <button type="button" class="btn" disabled={busy} onclick={dispatch}>Dispatch to {ROLE_LABELS[role]}</button>
    {/if}
  </div>

  {#if error}
    <p role="alert" class="notice-error mt-2">{error}</p>
  {/if}

  {#if jobs.length > 0}
    <ul class="mt-3 flex flex-col gap-2">
      {#each jobs as job (job.id)}
        <li class="rounded-md border border-line bg-surface-2 p-3" data-job-id={job.id}>
          <div class="flex items-center justify-between gap-2">
            <span class="font-mono text-xs text-fg">{job.key}</span>

            <span class="flex items-center gap-2 text-xs text-fg-2">
              <JobStateDot state={job.state} />
              {STATE_LABELS[job.state]}
            </span>
          </div>

          <p class="mt-1 text-xs text-fg-3">
            {ROLE_LABELS[job.role]}{job.seat ? ` · ${job.seat}` : ''} · {job.harness}{job.model ? ` · ${job.model}` : ''}
          </p>

          <p class="text-xs text-fg-3">
            {#if job.effort}Effort {job.effort} · {/if}Runtime {job.runtime}{job.image ? ` ${job.image}` : ''}
            {#if job.branch}
              · Branch <span class="font-mono">{job.branch}</span>
            {/if}
            {#if job.head}
              · Head <span class="font-mono" title={job.head}>{job.head.slice(0, 7)}</span>
            {/if}
          </p>

          <p class="text-xs text-fg-3">
            Queued <time datetime={job.created_at}>{formatTime(job.created_at)}</time>
            {#if job.started_at}
              · Started <time datetime={job.started_at}>{formatTime(job.started_at)}</time>
            {/if}
            {#if job.finished_at}
              · Finished <time datetime={job.finished_at}>{formatTime(job.finished_at)}</time>
            {/if}
          </p>

          {#if job.result}
            <p class="mt-2 text-sm break-words whitespace-pre-wrap text-fg">{job.result}</p>
          {/if}

          {#if job.state !== 'queued'}
            <JobLog {job} />
          {/if}

          {#if isOpen(job.state)}
            <button
              type="button"
              class="btn btn-ghost mt-2"
              disabled={busy}
              aria-label="Cancel job {job.key}"
              onclick={() => void cancel(job)}
            >
              Cancel
            </button>
          {/if}
        </li>
      {/each}
    </ul>
  {:else if loaded}
    <p class="mt-2 text-sm text-fg-3">No jobs yet.</p>
  {/if}

  {#if nextBefore !== null}
    <button type="button" class="btn btn-ghost mt-2" disabled={busy || loadingMore} onclick={() => void loadMore()}>
      Load more
    </button>
  {/if}
</section>
