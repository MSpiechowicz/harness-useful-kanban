<script lang="ts">
  import { api } from '$lib/api/client';
  import type { StationId } from '$lib/api/types';
  import { board } from '$lib/stores/board.svelte';

  let { ticketId, current }: { ticketId: number; current: StationId } = $props();

  let target: StationId | '' = $state('');
  let error: string | null = $state(null);
  let busy = $state(false);

  async function move(event: SubmitEvent): Promise<void> {
    event.preventDefault();

    if (target === '' || target === current) {
      return;
    }

    busy = true;
    error = null;

    try {
      board.upsert(await api.moveTicket(ticketId, target));
      target = '';
    } catch (failure) {
      error = failure instanceof Error ? failure.message : 'Could not move the ticket.';
    } finally {
      busy = false;
    }
  }
</script>

<form class="flex items-end gap-2" onsubmit={move}>
  <div class="flex-1">
    <label class="label" for="move-to">Move to</label>
    <select id="move-to" class="field" bind:value={target}>
      <option value="" disabled>Choose a station</option>
      {#each board.stations as station (station.id)}
        <option value={station.id} disabled={station.id === current}>{station.label}</option>
      {/each}
    </select>
  </div>

  <button type="submit" class="btn" disabled={busy || target === '' || target === current}>Move</button>
</form>

{#if error}
  <p role="alert" class="notice-error mt-2">{error}</p>
{/if}
