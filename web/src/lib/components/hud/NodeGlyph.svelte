<svelte:options namespace="svg" />

<script lang="ts">
  import type { NodeTone } from '$lib/hud/reactorLayout';

  let { tone, scale = 1, focusRing = false }: { tone: NodeTone; scale?: number; focusRing?: boolean } = $props();
</script>

<!-- A diamond: the rotation sits on the rect itself and nothing animates that transform. Halos are round gradients. -->
<g class="glyph tone-{tone}" transform="scale({scale})">
  <circle class="halo" r="22" fill="url(#halo-{tone})" />
  {#if tone === 'running'}
    <circle class="ping" r="13" />
  {/if}
  <rect class="diamond" x="-8.5" y="-8.5" width="17" height="17" rx="2" transform="rotate(45)" />
  <circle class="dot" r="2.6" />
  {#if focusRing}
    <circle class="focus-ring" r="21" />
  {/if}
</g>

<style>
  .diamond {
    fill: var(--tone-fill);
    stroke: var(--tone);
    stroke-width: 1.6;
  }
  .dot {
    fill: var(--tone);
  }
  .halo {
    pointer-events: none;
  }
  .ping {
    fill: none;
    stroke: var(--tone);
    stroke-width: 1.4;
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
  .tone-running {
    --tone: #38e1ff;
    --tone-fill: rgb(56 225 255 / 0.35);
  }
  .tone-queued {
    --tone: #ffb84d;
    --tone-fill: rgb(255 184 77 / 0.2);
  }
  .tone-waiting {
    --tone: #ffb84d;
    --tone-fill: rgb(255 184 77 / 0.32);
  }
  .tone-failed {
    --tone: #ff7a7a;
    --tone-fill: rgb(255 122 122 / 0.25);
  }
  .tone-idle {
    --tone: #6fd3e8;
    --tone-fill: rgb(56 225 255 / 0.12);
  }
  .tone-dim {
    --tone: #4a7584;
    --tone-fill: rgb(74 117 132 / 0.1);
    opacity: 0.7;
  }
  @keyframes ping {
    from {
      transform: scale(0.8);
      opacity: 0.9;
    }
    to {
      transform: scale(2.2);
      opacity: 0;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .ping {
      animation: none;
      opacity: 0.5;
    }
  }
</style>
