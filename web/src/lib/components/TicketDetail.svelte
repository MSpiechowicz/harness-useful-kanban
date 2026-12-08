<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { onMount } from 'svelte';

  import { api, ApiError } from '$lib/api/client';
  import type { Activity, Ticket, TicketSummary } from '$lib/api/types';
  import { board } from '$lib/stores/board.svelte';

  import ActivityTimeline from './ActivityTimeline.svelte';
  import MoveControl from './MoveControl.svelte';
  import TicketJobs from './TicketJobs.svelte';

  let { id, onClose }: { id: number; onClose: () => void } = $props();

  let panel: HTMLElement | undefined = $state();
  let ticket: Ticket | null = $state(null);
  let failure: 'not-found' | 'failed' | null = $state(null);
  let activity: Activity[] = $state([]);
  let nextBefore: number | null = $state(null);
  let activityRequest = 0;

  // The board keeps station and round live; the fetched ticket adds the description.
  const summary = $derived(board.find(id));
  const shown: TicketSummary | null = $derived(summary ?? ticket);
  const stationLabel = $derived(board.stations.find((station) => station.id === shown?.station)?.label);

  onMount(() => {
    panel?.focus();
    void loadTicket();
  });

  // Reload the newest activity whenever the ticket changes on the board.
  $effect(() => {
    void summary?.updated_at;
    void loadActivity();
  });

  async function loadTicket(): Promise<void> {
    try {
      ticket = await api.ticket(id);
    } catch (error) {
      failure = error instanceof ApiError && error.status === 404 ? 'not-found' : 'failed';
    }
  }

  async function loadActivity(): Promise<void> {
    const request = ++activityRequest;

    try {
      const page = await api.ticketActivity(id);

      if (request === activityRequest) {
        activity = page.items;
        nextBefore = page.next_before;
      }
    } catch {
      // The timeline is secondary; the ticket itself already shows its own error.
    }
  }

  async function loadOlder(): Promise<void> {
    if (nextBefore === null) {
      return;
    }

    const request = ++activityRequest;
    const page = await api.ticketActivity(id, nextBefore);

    if (request === activityRequest) {
      activity = [...activity, ...page.items];
      nextBefore = page.next_before;
    }
  }
</script>

<aside
  bind:this={panel}
  tabindex="-1"
  aria-label="Ticket #{id}"
  class="absolute inset-y-0 right-0 z-10 flex w-full max-w-(--side-panel) flex-col border-l border-line bg-surface-1 shadow-pop"
>
  <header class="flex items-start gap-3 border-b border-line p-gutter">
    <div class="min-w-0 flex-1">
      <p class="font-mono text-xs text-fg-3">#{id}</p>
      {#if shown}
        <h2 class="mt-1 text-lg break-words">{shown.title}</h2>
        {#if shown.pr}
          <a
            href={shown.pr.url}
            target="_blank"
            rel="noreferrer"
            class="mt-1 inline-block font-mono text-xs text-accent-text underline-offset-2 hover:underline"
          >
            PR #{shown.pr.number}
          </a>
        {/if}
      {/if}
    </div>

    <button type="button" class="btn btn-ghost btn-icon" aria-label="Close" onclick={onClose}>
      <X size={18} aria-hidden="true" />
    </button>
  </header>

  <div class="flex flex-1 flex-col gap-6 overflow-y-auto p-gutter">
    {#if failure === 'not-found'}
      <p role="alert" class="notice-error">There is no ticket #{id}.</p>
    {:else if failure === 'failed'}
      <p role="alert" class="notice-error">Could not load the ticket.</p>
    {/if}

    {#if shown}
      <p class="flex gap-2 text-sm text-fg-2">
        <span>{stationLabel}</span>
        {#if shown.round > 0}
          <span class="text-fg-3">Round {shown.round}</span>
        {/if}
      </p>

      {#if ticket && ticket.description !== ''}
        <p class="text-sm break-words whitespace-pre-wrap text-fg">{ticket.description}</p>
      {/if}

      {#if ticket && ticket.spec !== ''}
        <p class="text-xs uppercase tracking-wide text-fg-3">Spec</p>
        <p class="text-sm break-words whitespace-pre-wrap text-fg">{ticket.spec}</p>
      {/if}

      {#if ticket && ticket.acceptance !== ''}
        <p class="text-xs uppercase tracking-wide text-fg-3">Acceptance</p>
        <p class="text-sm break-words whitespace-pre-wrap text-fg">{ticket.acceptance}</p>
      {/if}

      <MoveControl ticketId={id} current={shown.station} />

      <TicketJobs ticketId={id} station={shown.station} badge={summary?.job ?? null} updatedAt={summary?.updated_at} />
    {/if}

    <ActivityTimeline items={activity} hasMore={nextBefore !== null} onLoadMore={() => void loadOlder()} />
  </div>
</aside>
