<script lang="ts">
  import type { Snippet } from 'svelte';

  /** A subtitle up to this long sits on the right of the title; a longer one gets its own line below it. */
  const SHORT_SUBTITLE = 10;

  interface Props {
    title: string;
    subtitle?: string;
    id?: string;
    children: Snippet;
    class?: string;
  }

  let { title, subtitle, id, children, class: className = '' }: Props = $props();

  const short = $derived(subtitle !== undefined && subtitle.length <= SHORT_SUBTITLE);
  const headingId = $derived(`${id ?? title.toLowerCase().replaceAll(' ', '-')}-title`);
</script>

<section {id} class="panel {className}" aria-labelledby={headingId} tabindex="-1">
  <header>
    <div class="row">
      <h2 id={headingId}>{title}</h2>
      {#if subtitle && short}
        <span class="sub short">{subtitle}</span>
      {/if}
    </div>
    {#if subtitle && !short}
      <p class="sub long">{subtitle}</p>
    {/if}
  </header>
  <div class="body">
    {@render children()}
  </div>
</section>

<style>
  .panel {
    position: relative;
    display: flex;
    flex-direction: column;
    min-height: 0;
    padding: 12px 14px 14px;
    border: 1px solid rgb(56 225 255 / 0.28);
    background: rgb(4 24 34 / 0.78);
    color: var(--hud-text);
    outline: none;
  }
  .panel:focus-visible {
    border-color: #fff;
  }
  .panel::before,
  .panel::after {
    content: '';
    position: absolute;
    width: 14px;
    height: 14px;
    border: 2px solid #38e1ff;
    pointer-events: none;
  }
  .panel::before {
    top: -1px;
    right: -1px;
    border-left: 0;
    border-bottom: 0;
  }
  .panel::after {
    bottom: -1px;
    left: -1px;
    border-right: 0;
    border-top: 0;
  }
  .row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }
  h2 {
    margin: 0;
    font: 700 12px var(--font-ui);
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: #38e1ff;
    white-space: nowrap;
  }
  .sub {
    font: 600 11px var(--font-ui);
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: var(--hud-muted);
  }
  .sub.long {
    margin: 4px 0 0;
    overflow-wrap: anywhere;
  }
  .body {
    margin-top: 10px;
    min-height: 0;
    flex: 1;
    overflow-y: auto;
    scrollbar-width: thin;
    scrollbar-color: rgb(56 225 255 / 0.4) transparent;
  }
</style>
