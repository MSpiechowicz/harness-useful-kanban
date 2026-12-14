<script lang="ts">
  import HudPanel from './HudPanel.svelte';

  import type { Metric } from '$lib/hud/metrics';

  let { metrics }: { metrics: Metric[] } = $props();
</script>

<HudPanel title="System status" id="hud-system">
  {#if metrics.length === 0}
    <p class="note">No data yet.</p>
  {:else}
    <ul>
      {#each metrics as metric (metric.label)}
        <li title={metric.title}>
          <div class="line"><span class="label">{metric.label}</span><span class="value">{metric.value}</span></div>
          {#if metric.ratio !== undefined && metric.ratio !== null}
            <div class="bar" role="img" aria-label="{Math.round(metric.ratio * 100)}%"><span style="width: {Math.round(metric.ratio * 100)}%"></span></div>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</HudPanel>

<style>
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 9px;
  }
  .note {
    margin: 0;
    color: var(--hud-muted);
    font-size: 13px;
  }
  .line {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    font: 600 12px var(--font-ui);
    letter-spacing: 0.1em;
    text-transform: uppercase;
  }
  .label {
    color: var(--hud-muted);
  }
  .value {
    color: #e6fbff;
    font-family: var(--font-code);
  }
  .bar {
    margin-top: 4px;
    height: 5px;
    background: rgb(56 225 255 / 0.15);
  }
  .bar span {
    display: block;
    height: 100%;
    background: #38e1ff;
  }
</style>
