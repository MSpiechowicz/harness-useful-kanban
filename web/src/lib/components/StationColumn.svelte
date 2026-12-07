<script lang="ts">
  import { ROLE_LABELS } from '$lib/jobs';
  import type { ColumnView } from '$lib/columns';

  import TicketCard from './TicketCard.svelte';

  let { view, tabbableId }: { view: ColumnView; tabbableId: number | null } = $props();

  // In a column that groups several stations, the card carries its station as a tag.
  const multiStation = $derived(view.column.stations.length > 1);
</script>

<section
  aria-labelledby="column-{view.column.id}"
  class="flex min-h-0 max-w-(--column-max) min-w-(--column-min) flex-1 basis-0 flex-col rounded-md border border-line bg-surface-1"
>
  <header class="flex flex-wrap items-baseline gap-x-2 px-3 pt-3 pb-2">
    <h2 id="column-{view.column.id}" class="text-sm text-fg-2">{view.column.label}</h2>
    {#each view.column.roles as role (role)}
      <span class="rounded-sm border border-line px-1 text-[10px] text-fg-3">{ROLE_LABELS[role]}</span>
    {/each}
    {#if view.tickets.length > 0}
      <span class="ml-auto text-xs text-fg-3">{view.tickets.length}</span>
    {/if}
  </header>

  <ul class="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto px-2 pb-2">
    {#each view.tickets as ticket (ticket.id)}
      <li>
        <TicketCard {ticket} tabbable={ticket.id === tabbableId} stationLabel={multiStation ? view.stationLabels[ticket.station] : undefined} />
      </li>
    {/each}
  </ul>
</section>
