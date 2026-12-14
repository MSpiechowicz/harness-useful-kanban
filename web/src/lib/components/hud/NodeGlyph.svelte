<svelte:options namespace="svg" />

<script lang="ts">
  import type { NodeTone } from '$lib/hud/reactorLayout';

  interface Props {
    tone: NodeTone;
    scale?: number;
    focusRing?: boolean;
    /** The ticket number, shown inside the diamond. */
    label?: string | number | null;
    /** Force the halo on (a ticket in flight); otherwise only a running ticket glows. */
    glow?: boolean;
  }

  let { tone, scale = 1, focusRing = false, label = null, glow = false }: Props = $props();
</script>

<!-- A diamond: the rotation sits on the rect itself and nothing animates that transform. Halos are round gradients. -->
<g class="glyph tone-{tone}" transform="scale({scale})">
  {#if glow || tone === 'running'}
    <circle class="halo" r="24" fill="url(#halo-{tone})" />
  {/if}
  {#if tone === 'running'}
    <circle class="ping" r="13" />
  {/if}
  <rect class="diamond" x="-9" y="-9" width="18" height="18" transform="rotate(45)" />
  {#if label === null}
    <circle class="dot" r="2.6" />
  {:else}
    <text class="num" y="4" text-anchor="middle">{label}</text>
  {/if}
  {#if focusRing}
    <circle class="focus-ring" r="21" />
  {/if}
</g>

<style>
  .diamond {
    fill: var(--tone-fill);
    stroke: var(--tone);
    stroke-width: 1.4;
    transition: fill 0.3s;
  }
  .dot {
    fill: var(--tone);
  }
  .num {
    fill: #d6f7ff;
    font: 11px var(--font-code);
    pointer-events: none;
  }
  .halo {
    pointer-events: none;
    opacity: 0.9;
    transform-box: fill-box;
    transform-origin: center;
  }
  .tone-running .halo {
    animation: breathe 2.4s ease-in-out infinite;
  }
  .ping {
    fill: none;
    stroke: var(--tone);
    opacity: 0;
    transform-box: fill-box;
    transform-origin: center;
    animation: ping 1.8s ease-out infinite;
  }
  .focus-ring {
    fill: none;
    stroke: #fff;
    stroke-width: 2;
    stroke-dasharray: 4 3;
  }
  /* The mockup's node classes: plain, .run, .q, .done and .cx. */
  .tone-idle {
    --tone: #33e1ff;
    --tone-fill: #03131d;
  }
  .tone-running {
    --tone: #33e1ff;
    --tone-fill: rgb(51 225 255 / 0.35);
  }
  .tone-queued,
  .tone-waiting {
    --tone: #ffb547;
    --tone-fill: #03131d;
  }
  .tone-failed {
    --tone: #ff5468;
    --tone-fill: #03131d;
  }
  .tone-done {
    --tone: #3f7b8a;
    --tone-fill: #031018;
  }
  .tone-cancelled {
    --tone: #5a3a44;
    --tone-fill: #03131d;
  }
  @keyframes breathe {
    50% {
      transform: scale(1.25);
      opacity: 0.55;
    }
  }
  @keyframes ping {
    from {
      transform: scale(1);
      opacity: 0.9;
    }
    to {
      transform: scale(2.6);
      opacity: 0;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .tone-running .halo,
    .ping {
      animation: none;
    }
  }
</style>
