<script lang="ts">
  import ArrowLeft from '@lucide/svelte/icons/arrow-left';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import GitPullRequest from '@lucide/svelte/icons/git-pull-request';
  import { onMount, untrack } from 'svelte';

  import { api, ApiError } from '$lib/api/client';
  import type { Activity, ActivityPage, Comment, StreamEvent, Ticket, TicketSummary } from '$lib/api/types';
  import { jobStateIcon } from '$lib/columnStyle';
  import { formatTime } from '$lib/format';
  import { ROLE_LABELS, STATE_LABELS } from '$lib/jobs';
  import { safeWebHref } from '$lib/markdown';
  import { columnIdOf } from '$lib/stationStyle';
  import { board } from '$lib/stores/board.svelte';
  import { preferences } from '$lib/stores/preferences.svelte';
  import { projects } from '$lib/stores/projects.svelte';
  import { BOARD_HREF } from '$lib/stores/route.svelte';
  import { formatRelative, mergeActivity } from '$lib/timeline';

  import ActivityTimeline from './ActivityTimeline.svelte';
  import ColumnIcon from './ColumnIcon.svelte';
  import CommentComposer from './CommentComposer.svelte';
  import Markdown from './Markdown.svelte';
  import MoveControl from './MoveControl.svelte';
  import TicketJobs from './TicketJobs.svelte';

  /** A ticket with more comments than this many pages shows the oldest ones; the rest stay on the daemon. */
  const MAX_COMMENT_PAGES = 20;

  let { id, onBack }: { id: number; onBack: () => void } = $props();

  let page: HTMLElement | undefined = $state();
  let ticket: Ticket | null = $state(null);
  let failure: 'not-found' | 'failed' | null = $state(null);
  /** Oldest first. */
  let activity = $state.raw<Activity[]>([]);
  /** The `next_before` to ask older activity with; null when there is none. */
  let nextBefore: number | null = $state(null);
  let loadingOlder = $state(false);
  let timelineError: string | null = $state(null);
  let comments = $state.raw<Record<number, Comment>>({});
  let activityLoaded = false;
  /** The id of the newest comment a page of the daemon's answers has held; the next fetch asks after it. */
  let commentCursor: number | undefined;
  let previousStatus = untrack(() => board.status);

  // The board keeps station, round and the job badge live; the fetched ticket adds the text.
  const summary = $derived(board.find(id));
  const shown: TicketSummary | null = $derived(summary ?? ticket);
  // The forge sends the pull request address: it is linked only when it is a web address.
  const prHref = $derived(shown?.pr ? safeWebHref(shown.pr.url) : null);
  const stationLabel = $derived(board.stations.find((station) => station.id === shown?.station)?.label);
  const projectLabel = $derived(projects.labelOf(shown?.project));
  const status = $derived(shown ? preferences.styleOf(columnIdOf(shown.station)) : null);

  onMount(() => {
    page?.focus();
    void loadTicket();
    void loadActivity();
    void loadComments();
  });

  // Live: this ticket's new activity joins the timeline as it arrives.
  $effect(() => board.onActivity(onActivity));

  // Anything missed while the stream was down is read again once it is back.
  $effect(() => {
    const current = board.status;

    if (current === 'live' && previousStatus !== 'live') {
      untrack(() => {
        void loadTicket();
        void loadActivity();
        void loadComments();
      });
    }

    previousStatus = current;
  });

  function onActivity(event: StreamEvent): void {
    const row = event.activity;

    if (row.ticket_id !== id) {
      return;
    }

    activity = mergeActivity(activity, [row]);

    if (row.kind === 'comment.created') {
      void loadComments();
    } else if (row.kind === 'ticket.spec' || row.kind === 'ticket.routed') {
      void loadTicket();
    }
  }

  async function loadTicket(): Promise<void> {
    try {
      ticket = await api.ticket(id);
      failure = null;
    } catch (error) {
      failure = error instanceof ApiError && error.status === 404 ? 'not-found' : 'failed';
    }
  }

  /** Reads the newest activity and joins it with what is held. */
  async function loadActivity(): Promise<void> {
    try {
      absorbNewest(await api.ticketActivity(id));
    } catch {
      // The timeline is secondary; the ticket itself already shows its own error.
    }
  }

  function absorbNewest(fetched: ActivityPage): void {
    const newestHeld = activity.at(-1)?.id ?? 0;
    const oldestFetched = Math.min(...fetched.items.map((row) => row.id));
    // The newest page starts after everything held: rows in between were missed, so start over from the page.
    const gap = activityLoaded && fetched.next_before !== null && oldestFetched > newestHeld;

    if (!activityLoaded || gap) {
      nextBefore = fetched.next_before;
    }

    activity = gap ? mergeActivity([], fetched.items) : mergeActivity(activity, fetched.items);
    activityLoaded = true;
  }

  async function loadOlder(): Promise<void> {
    if (nextBefore === null || loadingOlder) {
      return;
    }

    loadingOlder = true;
    timelineError = null;

    try {
      const older = await api.ticketActivity(id, nextBefore);

      activity = mergeActivity(activity, older.items);
      nextBefore = older.next_before;
    } catch {
      timelineError = 'Could not load older activity.';
    } finally {
      loadingOlder = false;
    }
  }

  /** Reads the comments after the last one held, page by page, into the map. */
  async function loadComments(): Promise<void> {
    try {
      for (let pages = 0; pages < MAX_COMMENT_PAGES; pages += 1) {
        const batch = await api.comments(id, commentCursor);

        addComments(batch.items);
        commentCursor = batch.items.at(-1)?.id ?? commentCursor;

        if (batch.next_after === null) {
          return;
        }
      }
    } catch {
      // A comment row without its text still shows as an event.
    }
  }

  function addComments(incoming: Comment[]): void {
    if (incoming.length === 0) {
      return;
    }

    comments = { ...comments, ...Object.fromEntries(incoming.map((comment) => [comment.id, comment])) };
  }

  function posted(comment: Comment): void {
    addComments([comment]);
    void loadActivity();
  }

  function goBack(event: MouseEvent): void {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }

    event.preventDefault();
    onBack();
  }
</script>

{#snippet textBox(heading: string, headingId: string, source: string, note: string | null)}
  <section aria-labelledby={headingId} class="rounded-md border border-line bg-surface-1">
    <header class="flex flex-wrap items-baseline gap-x-1.5 rounded-t-md border-b border-line bg-surface-2 px-3 py-2 text-sm">
      <h2 id={headingId} class="font-semibold text-fg">{heading}</h2>
      {#if note}
        <span class="text-fg-3" aria-hidden="true">·</span>
        <span class="text-fg-3">{note}</span>
      {/if}
    </header>

    <div class="px-3 py-3">
      {#if source.trim() === ''}
        <p class="text-sm text-fg-3 italic">No {heading.toLowerCase()} provided.</p>
      {:else}
        <Markdown {source} />
      {/if}
    </div>
  </section>
{/snippet}

<article bind:this={page} tabindex="-1" aria-label="Ticket #{id}" class="absolute inset-0 overflow-y-auto outline-none">
  <div class="mx-auto w-full max-w-(--page-wide) px-gutter py-6">
    <nav aria-label="Breadcrumb" class="mb-4 -ml-2 flex items-center gap-1 text-sm">
      <a href={BOARD_HREF} class="btn btn-ghost btn-sm text-fg-2 hover:text-fg" onclick={goBack}>
        <ArrowLeft size={16} aria-hidden="true" />
        Board
      </a>
      <ChevronRight size={14} class="shrink-0 text-fg-3" aria-hidden="true" />
      <span class="px-1.5 font-medium text-fg tabular-nums" aria-current="page">#{id}</span>
    </nav>

    {#if failure === 'not-found'}
      <p role="alert" class="notice-error">There is no ticket #{id}.</p>
    {:else if failure === 'failed' && !shown}
      <p role="alert" class="notice-error">Could not load the ticket.</p>
    {:else if !shown}
      <p role="status" class="text-sm text-fg-3">Loading the ticket…</p>
    {/if}

    {#if shown && status}
      <header class="mb-6 border-b border-line pb-5">
        <h1 class="text-2xl font-semibold break-words text-fg sm:text-3xl">
          {shown.title}
          <span class="font-normal text-fg-3">#{id}</span>
        </h1>

        <div class="mt-3 flex flex-wrap items-center gap-2">
          <span class="chip chip-md tone-{status.color}" data-station={shown.station}>
            <ColumnIcon icon={status.icon} color={status.color} size={14} />
            {stationLabel ?? shown.station}
          </span>

          {#if shown.pr}
            {#if prHref}
              <a
                href={prHref}
                target="_blank"
                rel="noreferrer"
                class="chip chip-md tone-purple hover:underline"
              >
                <GitPullRequest size={14} aria-hidden="true" />
                PR #{shown.pr.number}
              </a>
            {:else}
              <span class="chip chip-md tone-purple">
                <GitPullRequest size={14} aria-hidden="true" />
                PR #{shown.pr.number}
              </span>
            {/if}
          {/if}

          {#if shown.round > 0}
            <span class="chip chip-md">Round {shown.round}</span>
          {/if}

          {#if projectLabel}
            <span class="text-sm text-fg-3" data-project={shown.project}>
              <span class="sr-only">Project{' '}</span>{projectLabel}
            </span>
          {/if}
        </div>
      </header>

      <div class="grid gap-8 lg:grid-cols-[minmax(0,1fr)_var(--ticket-sidebar)]">
        <div class="flex min-w-0 flex-col gap-6">
          {#if ticket}
            {@render textBox(
              'Description',
              'description-heading',
              ticket.description,
              `opened ${formatRelative(ticket.created_at)}`,
            )}

            {#if ticket.spec !== ''}
              {@render textBox('Spec', 'spec-heading', ticket.spec, null)}
            {/if}

            {#if ticket.acceptance !== ''}
              {@render textBox('Acceptance', 'acceptance-heading', ticket.acceptance, null)}
            {/if}
          {/if}

          <ActivityTimeline
            items={activity}
            {comments}
            hasMore={nextBefore !== null}
            loadingMore={loadingOlder}
            onLoadMore={() => void loadOlder()}
          />

          {#if timelineError}
            <p role="alert" class="notice-error">{timelineError}</p>
          {/if}

          <CommentComposer ticketId={id} onPosted={posted} />
        </div>

        <aside aria-label="Ticket details" class="min-w-0 lg:border-l lg:border-line lg:pl-6">
          <section aria-labelledby="status-heading" class="border-b border-line pb-4">
            <h2 id="status-heading" class="mb-2 text-xs font-semibold text-fg-2">Status</h2>
            <MoveControl ticketId={id} current={shown.station} />
          </section>

          <section aria-labelledby="round-heading" class="border-b border-line py-4">
            <h2 id="round-heading" class="mb-2 text-xs font-semibold text-fg-2">Round</h2>
            <p class="text-sm {shown.round > 0 ? 'text-fg' : 'text-fg-3'}">
              {shown.round > 0 ? `Round ${shown.round}` : 'Not started'}
            </p>
          </section>

          <section aria-labelledby="job-heading" class="border-b border-line py-4">
            <h2 id="job-heading" class="mb-2 text-xs font-semibold text-fg-2">Current job</h2>
            {#if summary?.job}
              {@const style = jobStateIcon(summary.job.state)}
              <p class="flex items-center gap-2 text-sm text-fg" data-job-state={summary.job.state}>
                <ColumnIcon icon={style.icon} color={style.color} />
                <span>{ROLE_LABELS[summary.job.role]}</span>
                <span class="text-fg-3">{STATE_LABELS[summary.job.state]}</span>
              </p>
            {:else}
              <p class="text-sm text-fg-3">No job.</p>
            {/if}
          </section>

          <section aria-labelledby="pr-heading" class="border-b border-line py-4">
            <h2 id="pr-heading" class="mb-2 text-xs font-semibold text-fg-2">Pull request</h2>
            {#if shown.pr}
              {#if prHref}
                <a
                  href={prHref}
                  target="_blank"
                  rel="noreferrer"
                  class="inline-flex items-center gap-1.5 text-sm text-accent-text underline-offset-2 hover:underline"
                >
                  <GitPullRequest size={14} aria-hidden="true" />
                  #{shown.pr.number}
                </a>
              {:else}
                <span class="inline-flex items-center gap-1.5 text-sm text-fg-2">
                  <GitPullRequest size={14} aria-hidden="true" />
                  #{shown.pr.number}
                </span>
              {/if}
            {:else}
              <p class="text-sm text-fg-3">None yet.</p>
            {/if}
          </section>

          {#if ticket}
            <section aria-labelledby="route-heading" class="border-b border-line py-4">
              <h2 id="route-heading" class="mb-2 text-xs font-semibold text-fg-2">Route</h2>
              {#if ticket.route.length > 0}
                <ol class="flex flex-wrap items-center gap-1.5">
                  {#each ticket.route as station, position (position)}
                    <li class="chip">
                      {board.stations.find((candidate) => candidate.id === station)?.label ?? station}
                    </li>
                  {/each}
                </ol>
              {:else}
                <p class="text-sm text-fg-3">The full train.</p>
              {/if}
            </section>
          {/if}

          <div class="pt-4">
            <TicketJobs
              ticketId={id}
              station={shown.station}
              badge={summary?.job ?? null}
              updatedAt={summary?.updated_at}
            />
          </div>
        </aside>
      </div>
    {/if}
  </div>
</article>
