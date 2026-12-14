<script lang="ts">
  import Search from '@lucide/svelte/icons/search';
  import X from '@lucide/svelte/icons/x';

  import { api } from '$lib/api/client';
  import type { StationId } from '$lib/api/types';
  import { filterViews, parseFilter } from '$lib/boardFilter';
  import { groupStations } from '$lib/columns';
  import { board } from '$lib/stores/board.svelte';
  import { boardFilter } from '$lib/stores/boardFilter.svelte';

  import { nextTicketId } from './boardNavigation';
  import ViewSwitch from './ViewSwitch.svelte';
  import StationColumn from './StationColumn.svelte';

  let root: HTMLElement | undefined = $state();
  let focusedId: number | null = $state(null);
  let moveError: string | null = $state(null);

  let filterField: HTMLInputElement | undefined = $state();

  const filtering = $derived(parseFilter(boardFilter.query).length > 0);
  const views = $derived(filterViews(groupStations(board.stations), boardFilter.query));
  const columns = $derived(views.map((view) => view.tickets.map((ticket) => ticket.id)));
  const matching = $derived(columns.reduce((sum, ids) => sum + ids.length, 0));

  // Roving tabindex: one card is in the tab order, the one last focused or else the first on the board.
  const tabbableId = $derived.by(() => {
    // The last focused card counts only while the filter shows it, so the board stays reachable with Tab.
    if (focusedId !== null && columns.some((ids) => ids.includes(focusedId!))) {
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

  function onFilterKeydown(event: KeyboardEvent): void {
    if (event.key === 'Escape' && boardFilter.query !== '') {
      event.preventDefault();
      boardFilter.query = '';
    }
  }

  function clearFilter(): void {
    boardFilter.query = '';
    filterField?.focus();
  }

  /** A card dropped on a column: move the ticket like the Move control does, unchecked on the board. */
  async function moveDropped(ticketId: number, station: StationId): Promise<void> {
    const current = board.find(ticketId);

    // Dropping the card where it already sits changes nothing and writes no row.
    if (!current || current.station === station) {
      return;
    }

    moveError = null;

    try {
      board.upsert(await api.moveTicket(ticketId, station));
    } catch (failure) {
      moveError = failure instanceof Error ? failure.message : 'Could not move the ticket.';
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
  <div class="flex h-full flex-col">
    <div class="flex items-center gap-3 px-gutter pt-3">
    <div role="search" class="min-w-0 flex-1">
      <div class="relative">
        <Search size={16} class="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-fg-3" aria-hidden="true" />
        <input
          bind:this={filterField}
          bind:value={boardFilter.query}
          type="search"
          class="field pr-9 pl-9 [&::-webkit-search-cancel-button]:hidden"
          placeholder="Filter by keyword or by field (status:, role:, state:, has:pr)"
          aria-label="Filter tickets"
          autocomplete="off"
          spellcheck="false"
          onkeydown={onFilterKeydown}
        />
        {#if boardFilter.query !== ''}
          <button
            type="button"
            class="absolute top-1/2 right-1.5 flex size-7 -translate-y-1/2 items-center justify-center rounded-sm text-fg-3 hover:bg-hover hover:text-fg"
            aria-label="Clear the filter"
            onclick={clearFilter}
          >
            <X size={16} aria-hidden="true" />
          </button>
        {/if}
      </div>

      <p role="status" class="sr-only">
        {#if filtering}{matching} {matching === 1 ? 'ticket matches' : 'tickets match'} the filter{/if}
      </p>
    </div>
    <ViewSwitch />
    </div>

    {#if moveError}
      <p role="alert" class="notice-error mx-gutter mt-2 w-fit">{moveError}</p>
    {/if}

    <!-- The key and focus handlers sit on the container and only react to events from the cards inside it. -->
    <div
      bind:this={root}
      role="presentation"
      class="flex min-h-0 flex-1 gap-3 overflow-x-auto px-gutter pt-3 pb-gutter"
      onfocusin={onFocusIn}
      onkeydown={onKeydown}
    >
      {#each views as view (view.column.id)}
        <StationColumn {view} {tabbableId} total={filtering ? view.total : undefined} onmove={moveDropped} />
      {/each}
    </div>
  </div>
{/if}
