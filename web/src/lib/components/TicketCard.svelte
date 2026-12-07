<script lang="ts">
  import type { TicketSummary } from '$lib/api/types';
  import { ticketHref } from '$lib/stores/route.svelte';

  let { ticket, tabbable }: { ticket: TicketSummary; tabbable: boolean } = $props();
</script>

<a class="card" href={ticketHref(ticket.id)} data-ticket-id={ticket.id} tabindex={tabbable ? 0 : -1}>
  <span class="flex items-center justify-between text-xs text-fg-3">
    <span class="font-mono">#{ticket.id}</span>
    {#if ticket.round > 0}
      <span>Round {ticket.round}</span>
    {/if}
  </span>
  <span class="mt-1 line-clamp-3 block text-sm text-fg">{ticket.title}</span>
</a>
