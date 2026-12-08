<script lang="ts">
  import Palette from '@lucide/svelte/icons/palette';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';

  import type { ColumnView } from '$lib/columns';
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
  }: {
    view: ColumnView;
    tabbableId: number | null;
    /** While the board is filtered, how many tickets the column holds in all; the counter then reads "shown / total". */
    total?: number;
  } = $props();

  let editing = $state(false);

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
