<script lang="ts">
  import { api } from '$lib/api/client';
  import type { StationId } from '$lib/api/types';
  import { columnIcon } from '$lib/columnStyle';
  import { board } from '$lib/stores/board.svelte';
  import { preferences } from '$lib/stores/preferences.svelte';
  import { columnIdOf } from '$lib/stationStyle';

  import Select, { type SelectOption } from './ui/Select.svelte';

  let { ticketId, current }: { ticketId: number; current: StationId } = $props();

  let error: string | null = $state(null);
  let busy = $state(false);
  // The station shown: follows the ticket, and goes back to it when a move fails.
  let selected = $derived<string>(current);

  const options: SelectOption[] = $derived(
    board.stations.map((station) => {
      const style = preferences.styleOf(columnIdOf(station.id));

      return {
        value: station.id,
        label: station.label,
        description: station.id === current ? 'Current station' : undefined,
        icon: columnIcon(style.icon),
        tone: style.color,
        disabled: station.id === current,
      };
    }),
  );

  /** Moves as soon as another station is picked: the select shows where the ticket is. */
  async function move(target: string): Promise<void> {
    if (busy || target === current) {
      return;
    }

    busy = true;
    error = null;

    try {
      board.upsert(await api.moveTicket(ticketId, target as StationId));
    } catch (failure) {
      error = failure instanceof Error ? failure.message : 'Could not move the ticket.';
      selected = current;
    } finally {
      busy = false;
    }
  }
</script>

<Select label="Move to" bind:value={selected} {options} disabled={busy} onchange={move} />

{#if error}
  <p role="alert" class="notice-error mt-2">{error}</p>
{/if}
