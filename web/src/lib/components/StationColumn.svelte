<script lang="ts">
  import type { BoardStation } from '$lib/api/types';

  import TicketCard from './TicketCard.svelte';

  let { station, tabbableId }: { station: BoardStation; tabbableId: number | null } = $props();
</script>

<section
  aria-labelledby="station-{station.id}"
  class="flex min-h-0 max-w-(--column-max) min-w-(--column-min) flex-1 basis-0 flex-col rounded-md border border-line bg-surface-1"
>
  <header class="flex items-baseline justify-between px-3 pt-3 pb-2">
    <h2 id="station-{station.id}" class="text-sm text-fg-2">{station.label}</h2>
    {#if station.tickets.length > 0}
      <span class="text-xs text-fg-3">{station.tickets.length}</span>
    {/if}
  </header>

  <ul class="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto px-2 pb-2">
    {#each station.tickets as ticket (ticket.id)}
      <li>
        <TicketCard {ticket} tabbable={ticket.id === tabbableId} />
      </li>
    {/each}
  </ul>
</section>
