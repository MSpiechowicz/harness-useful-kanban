<script lang="ts">
  import type { Activity } from '$lib/api/types';

  import HudPanel from './HudPanel.svelte';

  interface Props {
    items: Activity[];
    loading: boolean;
    failed: boolean;
    onRetry: () => void;
  }

  let { items, loading, failed, onRetry }: Props = $props();

  function clock(iso: string): string {
    return new Date(iso).toLocaleTimeString('en-GB');
  }
</script>

<HudPanel title="Activity" subtitle="LIVE" id="hud-activity">
  {#if failed && items.length === 0}
    <p class="note" role="alert">The activity could not be loaded. <button type="button" class="retry" onclick={onRetry}>Retry</button></p>
  {:else if loading && items.length === 0}
    <p class="note" role="status">Loading the activity…</p>
  {:else if items.length === 0}
    <p class="note">Nothing has happened yet.</p>
  {:else}
    <ol aria-live="polite" aria-relevant="additions">
      {#each items as item (item.id)}
        <li><time datetime={item.at}>{clock(item.at)}</time> {item.summary}</li>
      {/each}
    </ol>
  {/if}
</HudPanel>

<style>
  ol {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 7px;
    font: 500 12px/1.4 var(--font-code);
    color: #bfeaf5;
  }
  li {
    overflow-wrap: anywhere;
  }
  time {
    color: #38e1ff;
  }
  .note {
    margin: 0;
    color: var(--hud-muted);
    font-size: 13px;
  }
  .retry {
    color: #38e1ff;
    text-decoration: underline;
    background: none;
    border: 0;
    cursor: pointer;
  }
</style>
