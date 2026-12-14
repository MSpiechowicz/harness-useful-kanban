<script lang="ts">
  import type { TicketSummary } from '$lib/api/types';
  import { BOARD_COLUMNS } from '$lib/columns';
  import type { FlightEngine } from '$lib/hud/flights.svelte';
  import {
    arcPath,
    CENTER,
    easeOut,
    labelPath,
    nodeTone,
    pointOnArc,
    polar,
    R_INNER,
    R_OUTER,
    sectorPath,
    type NodeTone,
    type SectorLayout,
  } from '$lib/hud/reactorLayout';
  import { ticketHref } from '$lib/stores/route.svelte';

  import NodeGlyph from './NodeGlyph.svelte';

  interface Props {
    sectors: SectorLayout[];
    tickets: Map<number, TicketSummary>;
    focused: number | null;
    engine: FlightEngine;
    engaged: number | null;
    share: number | null;
    onFocus: (index: number) => void;
  }

  let { sectors, tickets, focused, engine, engaged, share, onFocus }: Props = $props();

  const SEGMENTS = 48;
  /** The long column names would overrun their sector's arc. */
  const SHORT_LABELS: Record<string, string> = { awaiting_approval: 'Approval' };
  const TONES: NodeTone[] = ['running', 'queued', 'waiting', 'failed', 'idle', 'dim'];
  const HALO: Record<NodeTone, string> = {
    running: '56 225 255',
    queued: '255 184 77',
    waiting: '255 184 77',
    failed: '255 122 122',
    idle: '56 225 255',
    dim: '74 117 132',
  };

  const segments = Array.from({ length: SEGMENTS }, (_, i) => {
    const angle = (i / SEGMENTS) * 360;

    return { a: polar(138, angle), b: polar(166, angle) };
  });
  const lit = $derived(share === null ? 0 : Math.round(share * SEGMENTS));
  const ticks = Array.from({ length: 72 }, (_, i) => ({ a: polar(R_OUTER + 62, i * 5), b: polar(R_OUTER + (i % 6 === 0 ? 80 : 72), i * 5) }));
  const ticksInner = Array.from({ length: 90 }, (_, i) => ({ a: polar(R_INNER - 38, i * 4), b: polar(R_INNER - (i % 5 === 0 ? 54 : 46), i * 4) }));

  function onSectorKey(event: KeyboardEvent, index: number): void {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      onFocus(index);
    }
  }

  function describe(ticket: TicketSummary | undefined, id: number): string {
    return ticket ? `#${id} ${ticket.title}${ticket.job ? `, ${ticket.job.state}` : ''}` : `#${id}`;
  }
</script>

<svg class="stage-svg" viewBox="0 0 1000 1000" preserveAspectRatio="xMidYMid meet" role="group" aria-label="Reactor: one sector per board column">
  <defs>
    {#each TONES as tone (tone)}
      <radialGradient id="halo-{tone}">
        <stop offset="0" stop-color="rgb({HALO[tone]})" stop-opacity="0.5" />
        <stop offset="1" stop-color="rgb({HALO[tone]})" stop-opacity="0" />
      </radialGradient>
    {/each}
    <radialGradient id="core-glow">
      <stop offset="0" stop-color="#38e1ff" stop-opacity="0.22" />
      <stop offset="1" stop-color="#38e1ff" stop-opacity="0" />
    </radialGradient>
  </defs>

  <circle class="backdrop" cx={CENTER.x} cy={CENTER.y} r="470" fill="url(#core-glow)" />

  <g class="spin slow" aria-hidden="true">
    {#each ticks as tick, i (i)}
      <line x1={tick.a.x} y1={tick.a.y} x2={tick.b.x} y2={tick.b.y} class="tick" />
    {/each}
  </g>
  <g class="spin reverse" aria-hidden="true">
    {#each ticksInner as tick, i (i)}
      <line x1={tick.a.x} y1={tick.a.y} x2={tick.b.x} y2={tick.b.y} class="tick faint" />
    {/each}
  </g>
  <circle class="ring" cx={CENTER.x} cy={CENTER.y} r={R_OUTER + 50} aria-hidden="true" />
  <circle class="ring faint" cx={CENTER.x} cy={CENTER.y} r={R_INNER - 30} aria-hidden="true" />

  <!-- The light pulse travelling the pipeline ring. -->
  <g class="spin pulse-orbit" aria-hidden="true">
    <circle cx={CENTER.x} cy={CENTER.y - (R_OUTER + 50)} r="11" fill="url(#halo-running)" />
    <circle cx={CENTER.x} cy={CENTER.y - (R_OUTER + 50)} r="3.2" class="pulse-dot" />
  </g>

  {#each sectors as sector (sector.index)}
    {@const column = BOARD_COLUMNS[sector.index]}
    {@const approval = column.id === 'awaiting_approval'}
    <path
      d={sectorPath(sector.start, sector.end)}
      class="sector"
      class:focused={focused === sector.index}
      class:flash={engine.flashing.has(sector.index)}
      class:approval
      role="button"
      tabindex="0"
      aria-pressed={focused === sector.index}
      aria-label="{column.label}: {sector.count} {sector.count === 1 ? 'ticket' : 'tickets'}. Focus this column"
      onclick={() => onFocus(sector.index)}
      onkeydown={(event) => onSectorKey(event, sector.index)}
    />
    <path id="reactor-label-{sector.index}" d={labelPath(sector.start + 2, sector.end - 2, sector.mid)} fill="none" aria-hidden="true" />
    <text class="label" class:on={focused === sector.index} aria-hidden="true">
      <textPath href="#reactor-label-{sector.index}" startOffset="50%" text-anchor="middle">{(SHORT_LABELS[column.id] ?? column.label).toUpperCase()} · {sector.count}</textPath>
    </text>
    {#if sector.overflow > 0}
      {@const at = polar(R_INNER - 8, sector.mid)}
      <text class="overflow" x={at.x} y={at.y} text-anchor="middle" dominant-baseline="middle">+{sector.overflow}</text>
    {/if}

    {#each sector.nodes as node (node.id)}
      {#if !engine.isFlying(node.id)}
        {@const ticket = tickets.get(node.id)}
        <g class="slot" style="transform: translate({node.x}px, {node.y}px)">
          <a href={ticketHref(node.id)} class="node" data-ticket-id={node.id} aria-label={describe(ticket, node.id)}>
            <title>{describe(ticket, node.id)}</title>
            <NodeGlyph tone={ticket ? nodeTone(ticket) : 'idle'} />
            <circle class="hit" r="15" />
          </a>
        </g>
      {/if}
    {/each}
  {/each}

  <!-- The inner gauge: the done share, lit segment by segment. -->
  <g aria-hidden="true">
    {#each segments as segment, i (i)}
      <line x1={segment.a.x} y1={segment.a.y} x2={segment.b.x} y2={segment.b.y} class="seg" class:lit={i < lit} />
    {/each}
  </g>

  <g class="core" aria-label="A.R.I.A. core">
    <circle class="core-pulse" cx={CENTER.x} cy={CENTER.y} r="108" />
    <circle class="core-disc" cx={CENTER.x} cy={CENTER.y} r="108" />
    <text class="core-title" x={CENTER.x} y={CENTER.y + 4} text-anchor="middle" textLength="140" lengthAdjust="spacingAndGlyphs">A.R.I.A.</text>
    <text class="core-sub" x={CENTER.x} y={CENTER.y + 34} text-anchor="middle" textLength="116" lengthAdjust="spacingAndGlyphs">
      {engaged === null ? 'AGENTS —' : `${engaged} ${engaged === 1 ? 'AGENT' : 'AGENTS'} ENGAGED`}
    </text>
  </g>

  <!-- Transitions: only a moved ticket flies. -->
  {#each engine.flights as flight (flight.id)}
    {@const frame = flight.frame}
    {@const arc = flight.arc}
    {@const lock = frame.phase === 'lock'}
    {@const fade = frame.phase === 'land' ? 1 - frame.progress : 1}
    {@const drawn = lock ? easeOut(frame.progress) : 1}
    {@const at = pointOnArc(arc, frame.along)}
    {@const scale = frame.phase === 'lock' ? 1 : frame.phase === 'lift' ? 1 + 0.6 * easeOut(frame.progress) : frame.phase === 'flight' ? 1.6 : 1.6 - 0.6 * easeOut(frame.progress)}
    <g class="flight" aria-hidden="true" pointer-events="none">
      <path d={arcPath(arc, 0, Math.max(drawn, 0.001))} class="guide" opacity={fade} />
      <g transform="translate({arc.to.x} {arc.to.y})" opacity={fade}>
        <g transform="rotate({frame.phase === 'lock' ? frame.progress * 270 : 270 + flight.elapsed * 0.05})">
          <circle r={lock ? 46 - 30 * easeOut(frame.progress) : 16} class="reticle" />
          {#each [0, 90, 180, 270] as angle (angle)}
            <line x1="0" y1={lock ? -52 + 30 * easeOut(frame.progress) : -22} x2="0" y2={lock ? -40 + 30 * easeOut(frame.progress) : -13} class="reticle-tick" transform="rotate({angle})" />
          {/each}
        </g>
      </g>

      {#if frame.phase === 'lift'}
        <circle cx={arc.from.x} cy={arc.from.y} r={10 + 50 * easeOut(frame.progress)} class="shock" opacity={1 - frame.progress} />
      {/if}

      {#if frame.phase === 'flight'}
        {@const tail = Math.max(0, frame.along - 0.3)}
        {#if frame.along > 0.005}
          <path d={arcPath(arc, tail, frame.along)} class="comet glow" />
          <path d={arcPath(arc, tail, frame.along)} class="comet mid" />
          <path d={arcPath(arc, tail, frame.along)} class="comet core" />
        {/if}
        {#each Array.from({ length: 20 }, (_, k) => k + 1) as k (k)}
          {@const t = frame.along - k * 0.011}
          {#if t >= 0}
            {@const spark = pointOnArc(arc, t)}
            <circle cx={spark.x} cy={spark.y} r={4.2 * (1 - k / 21)} class="spark" opacity={0.85 * (1 - k / 21)} />
          {/if}
        {/each}
        {#each flight.debris as piece, i (i)}
          {@const age = Math.min(1, (flight.startedAt + flight.elapsed - piece.born) / 750)}
          <circle cx={piece.x + piece.vx * age} cy={piece.y + piece.vy * age} r={piece.size * (1 - age * 0.6)} class="spark" opacity={0.8 * (1 - age)} />
        {/each}
      {/if}

      {#if frame.phase === 'land'}
        <circle cx={arc.to.x} cy={arc.to.y} r={14 + 56 * easeOut(frame.progress)} class="shock" opacity={1 - frame.progress} />
        <circle cx={arc.to.x} cy={arc.to.y} r={14 + 56 * easeOut(Math.max(0, frame.progress - 0.25) / 0.75)} class="shock" opacity={frame.progress < 0.25 ? 0 : 1 - frame.progress} />
        <circle cx={arc.to.x} cy={arc.to.y} r="30" fill="url(#halo-running)" opacity={(1 - frame.progress) * 1.6} />
      {/if}

      <g transform="translate({at.x} {at.y})">
        <NodeGlyph tone={flight.tone} {scale} />
      </g>
    </g>
  {/each}
</svg>

<style>
  .stage-svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    display: block;
    overflow: visible;
  }
  .tick {
    stroke: rgb(56 225 255 / 0.45);
    stroke-width: 1.4;
  }
  .tick.faint {
    stroke: rgb(56 225 255 / 0.25);
  }
  .ring {
    fill: none;
    stroke: rgb(56 225 255 / 0.3);
    stroke-width: 1.2;
  }
  .ring.faint {
    stroke: rgb(56 225 255 / 0.18);
  }
  .spin {
    transform-box: view-box;
    transform-origin: 500px 500px;
    animation: spin 120s linear infinite;
  }
  .spin.slow {
    animation-duration: 160s;
  }
  .spin.reverse {
    animation-duration: 110s;
    animation-direction: reverse;
  }
  .spin.pulse-orbit {
    animation-duration: 9s;
  }
  .pulse-dot {
    fill: #fff;
  }
  .sector {
    fill: rgb(56 225 255 / 0.05);
    stroke: rgb(56 225 255 / 0.32);
    stroke-width: 1.2;
    cursor: pointer;
    transition: fill 160ms;
    outline: none;
  }
  .sector:hover {
    fill: rgb(56 225 255 / 0.1);
  }
  .sector.focused {
    fill: rgb(56 225 255 / 0.16);
    stroke: #38e1ff;
  }
  .sector.approval {
    fill: rgb(255 184 77 / 0.06);
    stroke: rgb(255 184 77 / 0.5);
  }
  .sector.approval.focused {
    fill: rgb(255 184 77 / 0.16);
    stroke: #ffb84d;
  }
  .sector:focus-visible {
    stroke: #fff;
    stroke-width: 3;
  }
  .sector.flash {
    animation: sector-flash 700ms ease-out;
  }
  .label {
    fill: #8fd8e8;
    font: 600 19px var(--font-ui);
    letter-spacing: 0.1em;
    pointer-events: none;
  }
  .label.on {
    fill: #e6fbff;
  }
  .overflow {
    fill: #ffb84d;
    font: 700 22px var(--font-code);
    pointer-events: none;
  }
  .slot {
    transition: transform 650ms cubic-bezier(0.16, 1, 0.3, 1);
  }
  .node {
    cursor: pointer;
    outline: none;
  }
  .hit {
    fill: transparent;
  }
  .node:focus-visible .hit {
    stroke: #fff;
    stroke-width: 2;
    stroke-dasharray: 4 3;
  }
  .seg {
    stroke: rgb(56 225 255 / 0.2);
    stroke-width: 4;
  }
  .seg.lit {
    stroke: #38e1ff;
  }
  .core-disc {
    fill: rgb(3 20 29 / 0.9);
    stroke: #38e1ff;
    stroke-width: 1.5;
  }
  .core-pulse {
    fill: none;
    stroke: rgb(56 225 255 / 0.5);
    stroke-width: 2;
    transform-box: fill-box;
    transform-origin: center;
    animation: core-pulse 3.2s ease-in-out infinite;
  }
  .core-title {
    fill: #e6fbff;
    font: 700 30px var(--font-ui);
    letter-spacing: 0.12em;
  }
  .core-sub {
    fill: #8fd8e8;
    font: 600 12px var(--font-ui);
    letter-spacing: 0.12em;
  }
  .guide {
    fill: none;
    stroke: rgb(56 225 255 / 0.8);
    stroke-width: 1.5;
    stroke-dasharray: 5 6;
  }
  .reticle {
    fill: none;
    stroke: #38e1ff;
    stroke-width: 1.5;
    stroke-dasharray: 5 4;
  }
  .reticle-tick {
    stroke: #fff;
    stroke-width: 2;
  }
  .shock {
    fill: none;
    stroke: #8ff0ff;
    stroke-width: 2;
  }
  .comet {
    fill: none;
    stroke-linecap: round;
  }
  .comet.glow {
    stroke: rgb(56 225 255 / 0.14);
    stroke-width: 18;
  }
  .comet.mid {
    stroke: rgb(56 225 255 / 0.3);
    stroke-width: 8;
  }
  .comet.core {
    stroke: #d9fbff;
    stroke-width: 2.6;
  }
  .spark {
    fill: #aaf3ff;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  @keyframes core-pulse {
    0%,
    100% {
      transform: scale(1);
      opacity: 0.8;
    }
    50% {
      transform: scale(1.07);
      opacity: 0.2;
    }
  }
  @keyframes sector-flash {
    0% {
      fill: rgb(143 240 255 / 0.5);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .spin,
    .core-pulse,
    .sector.flash {
      animation: none;
    }
    .slot,
    .sector {
      transition: none;
    }
    .pulse-orbit {
      display: none;
    }
  }
</style>
