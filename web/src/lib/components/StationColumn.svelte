<script lang="ts">
  import Palette from '@lucide/svelte/icons/palette';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';

  import type { StationId } from '$lib/api/types';
  import type { ColumnView } from '$lib/columns';
  import { droppedTicketId, isTicketDrag } from '$lib/dragDrop';
  import { preferences } from '$lib/stores/preferences.svelte';

  import ColumnIcon from './ColumnIcon.svelte';
  import ColumnStyleEditor from './ColumnStyleEditor.svelte';
  import TicketCard from './TicketCard.svelte';
  import Dialog from './ui/Dialog.svelte';
  import Menu, { type MenuItem } from './ui/Menu.svelte';

  let {
    view,
    tabbableId,
    total,
    onmove,
  }: {
    view: ColumnView;
    tabbableId: number | null;
    /** While the board is filtered, how many tickets the column holds in all; the counter then reads "shown / total". */
    total?: number;
    /** Moves a dropped ticket to a station of this column. */
    onmove: (ticketId: number, station: StationId) => void;
  } = $props();

  let editing = $state(false);
  let dragOver = $state(false);

  function onDragOver(event: DragEvent): void {
    if (!isTicketDrag(event)) {
      return;
    }

    // Allowing the drop is what makes the column a target.
    event.preventDefault();

    if (event.dataTransfer) {
      event.dataTransfer.dropEffect = 'move';
    }

    dragOver = true;
  }

  function onDragLeave(event: DragEvent): void {
    const section = event.currentTarget as HTMLElement | null;

    if (!section?.contains(event.relatedTarget as Node | null)) {
      dragOver = false;
    }
  }

  function onDrop(event: DragEvent): void {
    dragOver = false;

    const ticketId = droppedTicketId(event);

    if (ticketId === null) {
      return;
    }

    event.preventDefault();

    // Dropping on a card of a multi-station column moves to that card's station; on the column body, to the
    // column's first station.
    const card = (event.target as HTMLElement).closest<HTMLElement>('[data-ticket-id]');
    const over = card ? view.tickets.find((ticket) => ticket.id === Number(card.dataset.ticketId)) : undefined;

    onmove(ticketId, over?.station ?? view.column.stations[0]);
  }

  const id = $derived(view.column.id);
  // In a column that groups several stations, the card carries its station as a tag.
  const multiStation = $derived(view.column.stations.length > 1);
  const customised = $derived(Object.hasOwn(preferences.columns, id));

  const menuItems: MenuItem[] = $derived([
    { label: 'Edit icon and colour', icon: Palette, onselect: () => (editing = true) },
    {
      label: 'Reset to default',
      icon: RotateCcw,
      disabled: !customised,
      onselect: () => void preferences.setColumnStyle(id, null),
    },
  ]);
</script>

<section
  aria-labelledby="column-{id}"
  class="flex min-h-0 max-w-(--column-max) min-w-(--column-min) flex-1 basis-0 flex-col rounded-lg border border-line bg-surface-1"
  class:border-accent={dragOver}
  class:bg-accent-wash={dragOver}
  ondragover={onDragOver}
  ondragleave={onDragLeave}
  ondrop={onDrop}
>
  <header class="px-3 pt-3 pb-2">
    <div class="flex items-center gap-2">
      <ColumnIcon {...preferences.styleOf(id)} />
      <h2 id="column-{id}" class="min-w-0 truncate text-sm font-semibold text-fg">{view.column.label}</h2>
      <span class="counter tabular-nums" title={total === undefined ? undefined : `${view.tickets.length} of ${total} match the filter`}>
        {total === undefined ? view.tickets.length : `${view.tickets.length} / ${total}`}
      </span>

      <div class="flex-1"></div>

      <Menu items={menuItems} label="{view.column.label} column options" />
    </div>
  </header>

  {#if view.tickets.length === 0}
    <p class="px-3 py-6 text-center text-sm text-fg-3">{total ? 'No matching tickets' : 'No tickets'}</p>
  {:else}
    <ul class="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto px-2 pb-2">
      {#each view.tickets as ticket (ticket.id)}
        <li>
          <TicketCard
            {ticket}
            tabbable={ticket.id === tabbableId}
            stationLabel={multiStation ? view.stationLabels[ticket.station] : undefined}
          />
        </li>
      {/each}
    </ul>
  {/if}
</section>

{#if editing}
  <Dialog title="{view.column.label} column" onClose={() => (editing = false)}>
    <ColumnStyleEditor columnId={id} />

    <div class="mt-5 flex justify-end">
      <button type="button" class="btn btn-primary" onclick={() => (editing = false)}>Done</button>
    </div>
  </Dialog>
{/if}
