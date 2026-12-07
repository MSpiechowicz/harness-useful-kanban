<script lang="ts">
  import { groupStations } from '$lib/columns';
  import { board } from '$lib/stores/board.svelte';

  import { nextTicketId } from './boardNavigation';
  import StationColumn from './StationColumn.svelte';

  let root: HTMLElement | undefined = $state();
  let focusedId: number | null = $state(null);

  const views = $derived(groupStations(board.stations));
  const columns = $derived(views.map((view) => view.tickets.map((ticket) => ticket.id)));

  // Roving tabindex: one card is in the tab order, the one last focused or else the first on the board.
  const tabbableId = $derived.by(() => {
    if (focusedId !== null && board.find(focusedId)) {
      return focusedId;
    }

    return columns.flat()[0] ?? null;
  });

  function onFocusIn(event: FocusEvent): void {
    const card = (event.target as HTMLElement).closest<HTMLElement>('[data-ticket-id]');

    if (card) {
      focusedId = Number(card.dataset.ticketId);
    }
  }

  function onKeydown(event: KeyboardEvent): void {
    const card = (event.target as HTMLElement).closest<HTMLElement>('[data-ticket-id]');

    if (!card) {
      return;
    }

    const next = nextTicketId(columns, Number(card.dataset.ticketId), event.key);

    if (next === null) {
      return;
    }

    event.preventDefault();
    root?.querySelector<HTMLElement>(`[data-ticket-id="${next}"]`)?.focus();
  }
</script>

{#if board.loaded}
  <!-- The key and focus handlers sit on the container and only react to events from the cards inside it. -->
  <div
    bind:this={root}
    role="presentation"
    class="flex h-full gap-4 overflow-x-auto px-gutter pt-4 pb-gutter"
    onfocusin={onFocusIn}
    onkeydown={onKeydown}
  >
    {#each views as view (view.column.id)}
      <StationColumn {view} {tabbableId} />
    {/each}
  </div>
{/if}
