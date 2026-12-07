<script lang="ts">
  import type { TicketSummary } from '$lib/api/types';
  import { ROLE_LABELS, STATE_LABELS } from '$lib/jobs';
  import { ticketHref } from '$lib/stores/route.svelte';

  import JobStateDot from './JobStateDot.svelte';

  let { ticket, tabbable, stationLabel }: { ticket: TicketSummary; tabbable: boolean; stationLabel?: string } = $props();
</script>

<a class="card" href={ticketHref(ticket.id)} data-ticket-id={ticket.id} tabindex={tabbable ? 0 : -1}>
  <span class="flex items-center justify-between text-xs text-fg-3">
    <span class="font-mono">#{ticket.id}</span>
    <span class="flex items-center gap-1">
      {#if stationLabel}
        <span class="rounded-sm border border-line px-1 text-[10px] text-fg-3">{stationLabel}</span>
      {/if}
      {#if ticket.round > 0}
        <span>Round {ticket.round}</span>
      {/if}
    </span>
  </span>
  <span class="mt-1 line-clamp-3 block text-sm text-fg">{ticket.title}</span>
  {#if ticket.job}
    <span class="mt-2 flex items-center gap-2 text-xs text-fg-2" data-job-state={ticket.job.state}>
      <JobStateDot state={ticket.job.state} />
      <span>{ROLE_LABELS[ticket.job.role]}</span>
      <span class="sr-only">job {STATE_LABELS[ticket.job.state].toLowerCase()}</span>
    </span>
  {/if}
</a>
