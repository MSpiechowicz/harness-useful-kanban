<script lang="ts">
  import { untrack } from 'svelte';

  import { api } from '$lib/api/client';
  import type { Job, JobBadge, StationId } from '$lib/api/types';
  import { jobStateIcon } from '$lib/columnStyle';
  import { formatTime } from '$lib/format';
  import { isOpen, ROLE_LABELS, roleForStation, STATE_LABELS } from '$lib/jobs';
  import { queue } from '$lib/stores/queue.svelte';
  import { formatRelative } from '$lib/timeline';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';

  import ColumnIcon from './ColumnIcon.svelte';
  import JobLog from './JobLog.svelte';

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
  const hasOpenJob = $derived(
    jobs.some((job) => job.role !== 'pm' && isOpen(job.state)) || (badge !== null && isOpen(badge.state)),
  );
  let answer = $state('');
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
      answer = '';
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

  function sendAnswer(): Promise<void> {
    return run(async () => {
      await api.answerQuestion(ticketId, answer.trim());
      answer = '';
    }, 'Could not answer the PM.');
  }

  function cancel(job: Job): Promise<void> {
    return run(() => api.cancelJob(job.id), 'Could not cancel the job.');
  }

  // Whether a job's row is open is decided once, when the row first shows: open while the job is in flight. After
  // that the user owns it, so a job that finishes does not fold away under someone reading its log.
  const openAtFirstSight = new Map<number, boolean>();

  function startsOpen(job: Job): boolean {
    if (!openAtFirstSight.has(job.id)) {
      openAtFirstSight.set(job.id, isOpen(job.state));
    }

    return openAtFirstSight.get(job.id)!;
  }
</script>

<section aria-labelledby="jobs-heading">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <h2 id="jobs-heading" class="text-xs font-semibold text-fg-2">Jobs</h2>

    {#if canDispatch && role}
      <button type="button" class="btn btn-sm" disabled={busy} onclick={dispatch}>Dispatch to {ROLE_LABELS[role]}</button>
    {/if}
  </div>

  {#if error}
    <p role="alert" class="notice-error mt-2">{error}</p>
  {/if}

  {#if jobs.length > 0}
    <!-- One line per job; the details and the log open on click. A job still in flight starts open, to watch it. -->
    <ul class="mt-3 flex flex-col overflow-hidden rounded-md border border-line bg-surface-1">
      {#each jobs as job (job.id)}
        {@const lastAt = job.finished_at ?? job.started_at ?? job.created_at}
        {@const waiting = job.state === 'queued' ? (queue.reasonFor(job.id) ?? job.waiting) : undefined}

        <li class="border-line not-last:border-b" data-job-id={job.id}>
          <details class="group" open={startsOpen(job)}>
            <summary
              class="flex cursor-pointer list-none items-center gap-2.5 px-3 py-2.5 hover:bg-hover [&::-webkit-details-marker]:hidden"
            >
              <ColumnIcon {...jobStateIcon(job.state)} size={16} label={STATE_LABELS[job.state]} />

              <span class="min-w-0 flex-1">
                <span class="block truncate font-mono text-xs text-fg">{job.key}</span>
                <span class="block truncate text-xs text-fg-3">
                  {ROLE_LABELS[job.role]} ·
                  {#if job.role === 'pm' && job.trigger}<span>Trigger: {job.trigger}</span> · {/if} {STATE_LABELS[job.state]} ·
                  <time datetime={lastAt} title={formatTime(lastAt)}>{formatRelative(lastAt)}</time>
                </span>
              </span>

              <ChevronRight size={16} class="shrink-0 text-fg-3 transition-transform group-open:rotate-90" aria-hidden="true" />
            </summary>

            <div class="flex flex-col gap-3 border-t border-line bg-surface-2 px-3 py-3 [overflow-wrap:anywhere]">
              <dl class="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1 text-xs">
                <dt class="text-fg-3">Agent</dt>
                <dd class="text-fg-2">{job.harness}{job.model ? ` · ${job.model}` : ''}</dd>

                {#if job.effort}
                  <dt class="text-fg-3">Effort</dt>
                  <dd class="text-fg-2">{job.effort}</dd>
                {/if}

                {#if job.seat}
                  <dt class="text-fg-3">Seat</dt>
                  <dd class="text-fg-2">{job.seat}</dd>
                {/if}

                <dt class="text-fg-3">Runtime</dt>
                <dd class="text-fg-2">{job.runtime}</dd>

                {#if job.image}
                  <dt class="text-fg-3">Image</dt>
                  <dd class="font-mono text-fg-2">{job.image}</dd>
                {/if}

                {#if job.branch}
                  <dt class="text-fg-3">Branch</dt>
                  <dd class="font-mono text-fg-2">{job.branch}</dd>
                {/if}

                {#if job.head}
                  <dt class="text-fg-3">Head</dt>
                  <dd class="font-mono text-fg-2" title={job.head}>{job.head.slice(0, 7)}</dd>
                {/if}

                <dt class="text-fg-3">Queued</dt>
                <dd class="text-fg-2"><time datetime={job.created_at}>{formatTime(job.created_at)}</time></dd>

                {#if waiting}
                  <dt class="text-fg-3">Waiting</dt>
                  <dd class="text-fg-2" data-waiting={waiting.kind}>{waiting.message}</dd>
                {/if}

                {#if job.started_at}
                  <dt class="text-fg-3">Started</dt>
                  <dd class="text-fg-2"><time datetime={job.started_at}>{formatTime(job.started_at)}</time></dd>
                {/if}

                {#if job.finished_at}
                  <dt class="text-fg-3">Finished</dt>
                  <dd class="text-fg-2"><time datetime={job.finished_at}>{formatTime(job.finished_at)}</time></dd>
                {/if}
              </dl>

              {#if job.state === 'done' && job.verdict}
                <p class="text-xs font-semibold text-fg">Verdict: {job.verdict === 'pass' ? 'Pass' : 'Changes requested'}</p>
              {/if}

              {#if job.result}
                <p class="rounded-sm border border-line bg-surface-1 px-2.5 py-2 text-xs break-words whitespace-pre-wrap text-fg">{job.result}</p>
              {/if}

              {#if job.state !== 'queued'}
                <JobLog {job} />
              {/if}

              {#if job.role === 'pm' && job.state === 'parked'}
                <label class="text-sm text-fg">
                  Answer the PM
                  <textarea class="block w-full rounded border border-line p-2" bind:value={answer} maxlength="20000"></textarea>
                </label>
                <button
                  type="button"
                  class="btn btn-sm"
                  disabled={busy || !answer.trim()}
                  onclick={sendAnswer}
                >Send answer</button>
              {/if}

              {#if isOpen(job.state)}
                <div>
                  <button
                    type="button"
                    class="btn btn-sm"
                    disabled={busy}
                    aria-label="Cancel job {job.key}"
                    onclick={() => void cancel(job)}
                  >
                    Cancel
                  </button>
                </div>
              {/if}
            </div>
          </details>
        </li>
      {/each}
    </ul>
  {:else if loaded}
    <p class="mt-2 text-sm text-fg-3">No jobs yet.</p>
  {/if}

  {#if nextBefore !== null}
    <button type="button" class="btn btn-ghost btn-sm mt-2" disabled={busy || loadingMore} onclick={() => void loadMore()}>
      Load more
    </button>
  {/if}
</section>
