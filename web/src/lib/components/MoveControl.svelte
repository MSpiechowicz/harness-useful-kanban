<script lang="ts">
  import { api } from '$lib/api/client';
  import type { StationId } from '$lib/api/types';
  import { columnIcon } from '$lib/columnStyle';
  import { board } from '$lib/stores/board.svelte';
  import { preferences } from '$lib/stores/preferences.svelte';
  import { columnIdOf } from '$lib/stationStyle';

  import Select, { type SelectOption } from './ui/Select.svelte';

  let { ticketId, current }: { ticketId: number; current: StationId } = $props();

  let target: string = $state('');
  let error: string | null = $state(null);
  let busy = $state(false);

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

  const canMove = $derived(!busy && target !== '' && target !== current);

  async function move(event: SubmitEvent): Promise<void> {
    event.preventDefault();

    if (!canMove) {
      return;
    }

    busy = true;
    error = null;

    try {
      board.upsert(await api.moveTicket(ticketId, target as StationId));
      target = '';
    } catch (failure) {
      error = failure instanceof Error ? failure.message : 'Could not move the ticket.';
    } finally {
      busy = false;
    }
  }
</script>

<form class="flex items-center gap-2" onsubmit={move}>
  <Select class="flex-1" label="Move to" placeholder="Move to…" {options} bind:value={target} />

  <button type="submit" class="btn" disabled={!canMove}>Move</button>
</form>

{#if error}
  <p role="alert" class="notice-error mt-2">{error}</p>
{/if}
