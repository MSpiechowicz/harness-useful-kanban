<script lang="ts">
  import type { TicketSummary } from '$lib/api/types';
  import { BOARD_COLUMNS } from '$lib/columns';
  import type { FlightEngine } from '$lib/hud/flights.svelte';
  import {
    arcPath,
    CENTER,
    easeInOut,
    easeOut,
    FLIGHT_MS,
    LAND_MS,
    LIFT_MS,
    LOCK_MS,
    labelPath,
    nodeTone,
    pointOnArc,
    polar,
    R_INNER,
    sectorPath,
    type Arc,
    type NodeTone,
    type Point,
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

  // The approved mockup's geometry (Option A), in viewBox units around CENTER. The sector band is R_INNER..R_OUTER.
  const R_TICKS = 484;
  const R_DOTTED = 496;
  const R_RIM_ACCENT = 500;
  const R_DASH_RING = 440;
  const R_DASHES = 450;
  const R_COUNT = R_INNER - 22;
  const R_PULSE = 296;
  const R_ACCENT = 282;
  const R_DOTS = 270;
  const R_GAUGE = 222;
  const GAUGE_WIDTH = 22;
  const GAUGE_NOTCHES = 60;
  const R_BRACKET_RING = 178;
  const R_BRACKET = 166;
  const R_HEART = 150;
  const R_CORE = 112;
  /** The long column names would overrun their sector's arc. */
  const SHORT_LABELS: Record<string, string> = { awaiting_approval: 'Approval' };
  const TONES: NodeTone[] = ['running', 'queued', 'waiting', 'failed', 'done', 'cancelled', 'idle'];
  /** The halo of a running or flying node: the mockup's haloG, tinted per tone. */
  const HALO: Record<NodeTone, [string, string]> = {
    running: ['124 240 255', '51 225 255'],
    idle: ['124 240 255', '51 225 255'],
    queued: ['255 207 140', '255 181 71'],
    waiting: ['255 207 140', '255 181 71'],
    failed: ['255 160 170', '255 84 104'],
    done: ['124 240 255', '51 225 255'],
    cancelled: ['255 160 170', '255 84 104'],
  };

  const notches = Array.from({ length: GAUGE_NOTCHES }, (_, i) => {
    const angle = (i / GAUGE_NOTCHES) * 360;

    return { a: polar(R_GAUGE - GAUGE_WIDTH / 2 - 2, angle), b: polar(R_GAUGE + GAUGE_WIDTH / 2 + 2, angle) };
  });
  /** The done share as a percentage of the gauge ring (pathLength 100). */
  const lit = $derived(share === null ? 0 : Math.max(0, Math.min(100, share * 100)));
  const ticks = Array.from({ length: 180 }, (_, i) => {
    const long = i % 5 === 0;

    return { long, a: polar(long ? R_TICKS - 16 : R_TICKS - 8, i * 2), b: polar(R_TICKS, i * 2) };
  });

  function ring(radius: number, from: number, to: number): string {
    const a = polar(radius, from);
    const b = polar(radius, to);

    return `M${a.x} ${a.y}A${radius} ${radius} 0 ${to - from > 180 ? 1 : 0} 1 ${b.x} ${b.y}`;
  }

  /** The comet trail: where the node was on each of the last TAIL frames (60 fps), newest first. */
  const TAIL = 22;
  const BURST_MS = 900;

  function tailOf(arc: Arc, flown: number): Point[] {
    const points: Point[] = [];

    for (let i = 0; i < TAIL; i += 1) {
      const when = flown - i * (1000 / 60);

      if (when < 0) {
        break;
      }

      points.push(pointOnArc(arc, easeInOut(Math.min(1, when / FLIGHT_MS))));
    }

    return points;
  }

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

<svg class="stage-svg" viewBox="-20 -20 1040 1040" preserveAspectRatio="xMidYMid meet" role="group" aria-label="Reactor: one sector per board column">
  {#snippet burst(at: Point, radius: number, age: number)}
    {#if age < BURST_MS}
      <circle cx={at.x} cy={at.y} r={radius * (0.3 + 2.1 * easeOut(age / BURST_MS))} class="shock" opacity={0.95 * (1 - age / BURST_MS)} />
    {/if}
  {/snippet}

  <defs>
    <filter id="tail-blur" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="3" /></filter>
    {#each TONES as tone (tone)}
      <radialGradient id="halo-{tone}">
        <stop offset="0" stop-color="rgb({HALO[tone][0]})" stop-opacity="0.75" />
        <stop offset="0.45" stop-color="rgb({HALO[tone][1]})" stop-opacity="0.25" />
        <stop offset="1" stop-color="rgb({HALO[tone][1]})" stop-opacity="0" />
      </radialGradient>
    {/each}
    <radialGradient id="core-heart">
      <stop offset="0" stop-color="#e9fdff" />
      <stop offset="0.25" stop-color="#5fe8ff" />
      <stop offset="0.6" stop-color="#38e1ff" stop-opacity="0.25" />
      <stop offset="1" stop-color="#38e1ff" stop-opacity="0" />
    </radialGradient>
    <filter id="core-glow-filter" x="-50%" y="-50%" width="200%" height="200%">
      <feGaussianBlur stdDeviation="4" result="blur" />
      <feMerge><feMergeNode in="blur" /><feMergeNode in="SourceGraphic" /></feMerge>
    </filter>
    <!-- Cuts the gauge band into notched cells; the lit arc glows through the same cuts. -->
    <mask id="gauge-notches" maskUnits="userSpaceOnUse" x="-20" y="-20" width="1040" height="1040">
      <rect x="-20" y="-20" width="1040" height="1040" fill="#fff" />
      {#each notches as notch, i (i)}
        <line x1={notch.a.x} y1={notch.a.y} x2={notch.b.x} y2={notch.b.y} stroke="#000" stroke-width="2.5" />
      {/each}
    </mask>
  </defs>

  <!-- The rim: a turning tick ring with a dotted circle and a cyan and an amber accent, then a counter-turning dash ring. -->
  <g class="spin rim" aria-hidden="true">
    {#each ticks as tick, i (i)}
      <line x1={tick.a.x} y1={tick.a.y} x2={tick.b.x} y2={tick.b.y} class="tick" class:long={tick.long} />
    {/each}
    <circle cx={CENTER.x} cy={CENTER.y} r={R_DOTTED} class="dotted" />
    <path d={ring(R_RIM_ACCENT, 20, 70)} class="rim-accent" />
    <path d={ring(R_RIM_ACCENT, 200, 232)} class="rim-accent amber" />
  </g>
  <g class="spin reverse" aria-hidden="true">
    <circle cx={CENTER.x} cy={CENTER.y} r={R_DASH_RING} class="dash-ring" />
    {#each Array.from({ length: 12 }, (_, i) => i * 30) as from (from)}
      <path d={ring(R_DASHES, from + 4, from + 22)} class="dash" />
    {/each}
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
    <text class="label" aria-hidden="true">
      <textPath href="#reactor-label-{sector.index}" startOffset="50%" text-anchor="middle">{(SHORT_LABELS[column.id] ?? column.label).toUpperCase()}</textPath>
    </text>
    {@const at = polar(R_COUNT, sector.mid)}
    <text class="count" x={at.x} y={at.y + 4} text-anchor="middle" aria-hidden="true"
      >{String(sector.count).padStart(2, '0')}{#if sector.overflow > 0}<tspan class="overflow"> +{sector.overflow}</tspan>{/if}</text
    >

    {#each sector.nodes as node (node.id)}
      {#if !engine.isFlying(node.id)}
        {@const ticket = tickets.get(node.id)}
        <g class="slot" style="transform: translate({node.x}px, {node.y}px)">
          <a href={ticketHref(node.id)} class="node" data-ticket-id={node.id} aria-label={describe(ticket, node.id)}>
            <title>{describe(ticket, node.id)}</title>
            <NodeGlyph tone={ticket ? nodeTone(ticket) : 'idle'} label={node.id} />
            <circle class="hit" r="15" />
          </a>
        </g>
      {/if}
    {/each}
  {/each}

  <!-- The core, from the outside in: a fast dashed ring with bright accents, the pipeline pulse, the notched done-share
       gauge, counter-spinning brackets, the glowing heart and the disc. -->
  <g class="spin fast" aria-hidden="true">
    <circle cx={CENTER.x} cy={CENTER.y} r={R_DOTS} class="dots" />
    <path d={ring(R_ACCENT, 0, 40)} class="accent" filter="url(#core-glow-filter)" />
    <path d={ring(R_ACCENT, 180, 205)} class="accent" />
  </g>

  <!-- The light pulse travelling the pipeline ring. -->
  <g class="spin pulse-orbit" aria-hidden="true">
    <circle cx={CENTER.x} cy={CENTER.y - R_PULSE} r="5" class="pulse-dot" filter="url(#core-glow-filter)" />
  </g>

  <!-- The done share: a thick band, lit clockwise from the top, cut into cells. -->
  <g class="gauge" mask="url(#gauge-notches)" aria-hidden="true">
    <circle cx={CENTER.x} cy={CENTER.y} r={R_GAUGE} class="gauge-track" stroke-width={GAUGE_WIDTH} />
    <circle
      cx={CENTER.x}
      cy={CENTER.y}
      r={R_GAUGE}
      class="gauge-fill"
      class:empty={lit === 0}
      stroke-width={GAUGE_WIDTH}
      pathLength="100"
      style="--lit: {lit.toFixed(2)}"
      transform="rotate(-90 {CENTER.x} {CENTER.y})"
      filter="url(#core-glow-filter)"
    />
  </g>

  <g class="spin reverse" aria-hidden="true">
    <circle cx={CENTER.x} cy={CENTER.y} r={R_BRACKET_RING} class="bracket-ring" />
    {#each [0, 120, 240] as from (from)}
      <path d={ring(R_BRACKET, from, from + 70)} class="bracket" />
    {/each}
  </g>

  <g class="core" aria-label="A.R.I.A. core">
    <circle cx={CENTER.x} cy={CENTER.y} r={R_HEART} fill="url(#core-heart)" opacity="0.35" aria-hidden="true" />
    <circle class="core-disc" cx={CENTER.x} cy={CENTER.y} r={R_CORE} filter="url(#core-glow-filter)" />
    <text class="core-title" x={CENTER.x} y={CENTER.y - 2} text-anchor="middle" textLength="168" lengthAdjust="spacingAndGlyphs">A.R.I.A.</text>
    <text class="core-sub" x={CENTER.x} y={CENTER.y + 30} text-anchor="middle" textLength="150" lengthAdjust="spacingAndGlyphs">
      {engaged === null ? 'AGENTS —' : `${engaged} ${engaged === 1 ? 'AGENT' : 'AGENTS'} ENGAGED`}
    </text>
    <text class="core-tag" x={CENTER.x} y={CENTER.y + 52} text-anchor="middle" textLength="128" lengthAdjust="spacingAndGlyphs" aria-hidden="true">HARNESS · KANBAN · CORE</text>
  </g>

  <!-- Transitions, as the mockup's fly(): lock-on reticle and marching guide, a burst at take-off, the comet with its
       trail, sparks and debris, then two landing bursts while the reticle collapses. Only a moved ticket flies. -->
  {#each engine.flights as flight (flight.id)}
    {@const frame = flight.frame}
    {@const arc = flight.arc}
    {@const t = flight.elapsed}
    {@const flown = t - LOCK_MS - LIFT_MS}
    {@const k = frame.phase === 'flight' ? frame.progress : frame.phase === 'land' ? 1 : 0}
    {@const landed = frame.phase === 'land' ? frame.progress * LAND_MS : -1}
    {@const at = pointOnArc(arc, frame.along)}
    {@const scale = frame.phase === 'lift' ? 1 + 0.6 * easeOut(frame.progress) : frame.phase === 'flight' ? 1.6 - 0.6 * easeOut(frame.progress) : 1}
    {@const reticleIn = easeOut(Math.min(1, t / 420))}
    {@const reticleOut = landed < 0 ? 0 : Math.min(1, landed / 350)}
    <g class="flight" aria-hidden="true" pointer-events="none">
      <path
        d={arcPath(arc)}
        class="guide"
        style="stroke-dashoffset: {frame.phase === 'lock' ? 40 * (1 - easeOut(frame.progress)) : 0}"
        opacity={landed < 0 ? 1 : Math.max(0, 1 - landed / 300)}
      />
      {#if reticleOut < 1}
        <g
          transform="translate({arc.to.x} {arc.to.y}) scale({landed < 0 ? 2.2 - 1.2 * reticleIn : 1 - 0.6 * reticleOut}) rotate({landed < 0 ? -90 * (1 - reticleIn) : 0})"
          opacity={landed < 0 ? reticleIn : 1 - reticleOut}
        >
          <circle r="22" class="reticle" />
          {#each [0, 90, 180, 270] as angle (angle)}
            <path d="M0 -30L0 -24" class="reticle-tick" transform="rotate({angle})" />
          {/each}
        </g>
      {/if}

      {#if t < BURST_MS}
        {@render burst(arc.from, 14, t)}
      {/if}

      {#if frame.phase === 'flight' && flown > 0}
        {@const tail = tailOf(arc, flown)}
        {@const d = `M${tail.map((p) => `${p.x.toFixed(1)} ${p.y.toFixed(1)}`).join('L')}`}
        <path {d} class="comet glow" filter="url(#tail-blur)" opacity={1 - k} />
        <path {d} class="comet core" opacity={1 - k * k} />
        {#each tail as point, i (i)}
          <circle cx={point.x} cy={point.y} r={Math.max(0.8, 5 - i * 0.2)} class="spark" opacity={(1 - i / TAIL) * (1 - k * k)} />
        {/each}
      {/if}
      {#each flight.debris as piece, i (i)}
        {@const age = Math.min(1, (flight.startedAt + t - piece.born) / 700)}
        <circle cx={piece.x + piece.vx * easeOut(age)} cy={piece.y + piece.vy * easeOut(age)} r={piece.size} class="debris" opacity={0.9 * (1 - age)} />
      {/each}

      {#if landed >= 0}
        {@render burst(arc.to, 14, landed)}
        {#if landed >= 140}
          {@render burst(arc.to, 22, landed - 140)}
        {/if}
      {/if}

      <g transform="translate({at.x} {at.y})" style={landed >= 0 && landed < 700 ? `filter: brightness(${3 - 2 * easeOut(landed / 700)})` : undefined}>
        <NodeGlyph tone={flight.tone} {scale} label={flight.id} glow />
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
    stroke: rgb(51 225 255 / 0.28);
    stroke-width: 1;
  }
  .tick.long {
    stroke: rgb(51 225 255 / 0.7);
    stroke-width: 2;
  }
  .dotted {
    fill: none;
    stroke: rgb(51 225 255 / 0.18);
    stroke-dasharray: 2 10;
  }
  .rim-accent {
    fill: none;
    stroke: #33e1ff;
    stroke-width: 3;
    opacity: 0.7;
  }
  .rim-accent.amber {
    stroke: #ffb547;
  }
  .dash-ring {
    fill: none;
    stroke: rgb(51 225 255 / 0.25);
  }
  .dash {
    fill: none;
    stroke: rgb(51 225 255 / 0.45);
    stroke-width: 6;
  }
  .spin {
    /* The viewBox starts at -20, so its centre (500, 500) sits 520 user units in. */
    transform-box: view-box;
    transform-origin: 520px 520px;
    animation: spin 60s linear infinite;
  }
  .spin.reverse {
    animation-duration: 40s;
    animation-direction: reverse;
  }
  .spin.fast {
    animation-duration: 9s;
  }
  .spin.pulse-orbit {
    animation-duration: 15s;
  }
  .pulse-dot {
    fill: #e9fdff;
  }
  .sector {
    fill: rgb(51 225 255 / 0.06);
    stroke: rgb(51 225 255 / 0.35);
    stroke-width: 1;
    cursor: pointer;
    transition:
      fill 0.25s,
      stroke 0.25s;
    outline: none;
  }
  .sector:hover,
  .sector.focused {
    fill: rgb(51 225 255 / 0.18);
    stroke: #33e1ff;
  }
  .sector.focused {
    filter: drop-shadow(0 0 8px rgb(51 225 255 / 0.55));
  }
  .sector.approval {
    fill: rgb(255 181 71 / 0.07);
    stroke: rgb(255 181 71 / 0.6);
  }
  .sector.approval:hover,
  .sector.approval.focused {
    fill: rgb(255 181 71 / 0.2);
    stroke: #ffb547;
  }
  .sector:focus-visible {
    stroke: #fff;
    stroke-width: 3;
  }
  .sector.flash {
    animation: sector-flash 1.1s ease-out;
  }
  .label {
    fill: #7cf0ff;
    font: 600 15px var(--font-ui);
    letter-spacing: 0.2em;
    pointer-events: none;
  }
  .count {
    fill: #7fb6c6;
    font: 12px var(--font-code);
    pointer-events: none;
  }
  .overflow {
    fill: #ffb547;
    font-weight: 700;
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
  .dots {
    fill: none;
    stroke: rgb(51 225 255 / 0.22);
    stroke-dasharray: 1 6;
  }
  .accent {
    fill: none;
    stroke: #38e1ff;
    stroke-width: 2;
  }
  .gauge-track {
    fill: none;
    stroke: rgb(56 225 255 / 0.1);
  }
  .gauge-fill {
    fill: none;
    stroke: #38e1ff;
    opacity: 0.85;
    stroke-dasharray: var(--lit) 100;
    /* As the mockup: it fills over 1.6 s, then breathes ±3 % around the value. */
    animation:
      gauge-fill 1.6s cubic-bezier(0.2, 0.9, 0.2, 1) both,
      gauge-wobble 9s ease-in-out 1.6s infinite;
  }
  .gauge-fill.empty {
    opacity: 0;
  }
  .bracket-ring {
    fill: none;
    stroke: rgb(56 225 255 / 0.35);
  }
  .bracket {
    fill: none;
    stroke: rgb(124 240 255 / 0.6);
    stroke-width: 4;
  }
  .core-disc {
    fill: rgb(2 20 30 / 0.85);
    stroke: #38e1ff;
    stroke-width: 1.5;
    transform-box: fill-box;
    transform-origin: center;
    animation: core-breathe 2.86s ease-in-out infinite;
  }
  .core-title {
    fill: #e8fbff;
    font: 600 32px var(--font-ui);
    letter-spacing: 0.3em;
    filter: url(#core-glow-filter);
  }
  .core-sub {
    fill: #7fb6c6;
    font: 600 12px var(--font-ui);
    letter-spacing: 0.16em;
  }
  .core-tag {
    fill: #5a8d9b;
    font: 500 10px var(--font-code);
  }
  .guide {
    fill: none;
    stroke: rgb(124 240 255 / 0.55);
    stroke-width: 1.2;
    stroke-dasharray: 3 7;
  }
  .reticle {
    fill: none;
    stroke: #7cf0ff;
    stroke-width: 1.5;
    stroke-dasharray: 8 6;
  }
  .reticle-tick {
    stroke: #e9fdff;
    stroke-width: 2;
  }
  .shock {
    fill: none;
    stroke: #bff8ff;
    stroke-width: 2;
  }
  .comet {
    fill: none;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .comet.glow {
    stroke: rgb(51 225 255 / 0.35);
    stroke-width: 9;
  }
  .comet.core {
    stroke: #c8f9ff;
    stroke-width: 2.5;
  }
  .spark {
    fill: #e9fdff;
  }
  .debris {
    fill: #7cf0ff;
  }
  /* The mockup's hover: the diamond fills with the accent. */
  .node:hover :global(.diamond),
  .node:focus-visible :global(.diamond) {
    fill: #33e1ff;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  @keyframes core-breathe {
    0%,
    100% {
      transform: scale(1);
    }
    50% {
      transform: scale(1.022);
    }
  }
  @keyframes gauge-fill {
    from {
      stroke-dasharray: 0 100;
    }
  }
  @keyframes gauge-wobble {
    25% {
      stroke-dasharray: calc(var(--lit) + 3) 100;
    }
    75% {
      stroke-dasharray: calc(var(--lit) - 3) 100;
    }
  }
  @keyframes sector-flash {
    0% {
      fill: rgb(124 240 255 / 0.45);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .spin,
    .core-disc,
    .gauge-fill,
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
