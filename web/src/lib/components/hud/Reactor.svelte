<script lang="ts">
  import Activity from '@lucide/svelte/icons/activity';
  import Cog from '@lucide/svelte/icons/cog';
  import Search from '@lucide/svelte/icons/search';
  import Target from '@lucide/svelte/icons/target';
  import Users from '@lucide/svelte/icons/users';
  import { onMount, untrack } from 'svelte';

  import { api } from '$lib/api/client';
  import type { Activity as ActivityRow, SquadStatus, StreamEvent } from '$lib/api/types';
  import { filterViews, parseFilter } from '$lib/boardFilter';
  import { groupStations } from '$lib/columns';
  import { FlightEngine } from '$lib/hud/flights.svelte';
  import { averageRound, compactNumber, doneLastWeek, doneShare, squadSummary, TokenTally, type Metric } from '$lib/hud/metrics';
  import { layoutReactor, nodeTone, slotsById, type NodeSlot } from '$lib/hud/reactorLayout';
  import { board } from '$lib/stores/board.svelte';
  import { boardFilter } from '$lib/stores/boardFilter.svelte';
  import { jobEvents } from '$lib/stores/jobEvents.svelte';
  import { preferences } from '$lib/stores/preferences.svelte';
  import { projects } from '$lib/stores/projects.svelte';
  import { queue } from '$lib/stores/queue.svelte';

  import ActivityPanel from './ActivityPanel.svelte';
  import FocusPanel from './FocusPanel.svelte';
  import ReactorStage from './ReactorStage.svelte';
  import SquadPanel from './SquadPanel.svelte';
  import SystemPanel from './SystemPanel.svelte';

  /** True while a ticket is open over the Reactor: nothing behind the detail can be reached. */
  let { inert = false }: { inert?: boolean } = $props();

  const FEED_LIMIT = 40;

  /**
   * The mockup's drifting specks: 90 points rising at their own speed. Seeded, so a render is repeatable; animated in CSS
   * so they cost no script frames.
   */
  const STARS = (() => {
    let seed = 7;
    const next = (): number => ((seed = (seed * 16807) % 2147483647) - 1) / 2147483646;

    return Array.from({ length: 90 }, () => {
      const size = next() * 1.6 + 0.3;
      // 0.15..0.65 px a frame at 60 fps, over a ~1000 px tall view.
      const duration = 1000 / ((0.15 + next() * 0.5) * 60);

      return { x: next() * 100, y: next() * 100, size, alpha: 0.25 + size * 0.2, duration, delay: -next() * duration };
    });
  })();

  const engine = new FlightEngine();
  const tally = new TokenTally();

  let now = $state(Date.now());
  let tokens = $state(0);
  let tokenCost = $state(0);
  let tokenEvents = $state(0);
  let picked: number | null = $state(null);

  let squad = $state<SquadStatus | null>(null);
  let squadFailed = $state(false);
  let feed = $state.raw<ActivityRow[]>([]);
  let feedLoading = $state(true);
  let feedFailed = $state(false);

  let searchField: HTMLInputElement | undefined = $state();

  const filtering = $derived(parseFilter(boardFilter.query).length > 0);
  const views = $derived(filterViews(groupStations(board.stations), boardFilter.query));
  const sectors = $derived(layoutReactor(views));
  const tickets = $derived(new Map(views.flatMap((view) => view.tickets).map((ticket) => [ticket.id, ticket])));
  const shown = $derived(views.reduce((sum, view) => sum + view.tickets.length, 0));
  const everything = $derived(views.reduce((sum, view) => sum + view.total, 0));

  // The sector the user picked, else the first one that holds tickets.
  const focused = $derived(picked ?? views.findIndex((view) => view.tickets.length > 0));
  const focusedView = $derived(focused >= 0 ? views[focused] : null);

  const summary = $derived(squadSummary(squad));
  const share = $derived(doneShare(board.stations));

  const metrics = $derived.by((): Metric[] => {
    const rows: Metric[] = [];
    const total = board.stations.reduce((sum, station) => sum + station.tickets.length, 0);
    const week = doneLastWeek(board.stations, now);
    const round = averageRound(board.stations);

    rows.push({
      label: 'Done · 7 days',
      value: String(week),
      ratio: total === 0 ? null : week / total,
      title: 'Tickets in Done whose last update is within the last 7 days, as a share of the board',
    });

    if (share !== null) {
      rows.push({ label: 'Done share', value: `${Math.round(share * 100)}%`, ratio: share, title: 'Done tickets of all tickets that were not cancelled' });
    }
    if (round !== null) {
      rows.push({ label: 'Review rounds', value: `${round.toFixed(1)} avg`, title: 'Average round of the tickets that started one' });
    }
    if (summary) {
      rows.push({
        label: 'Agents engaged',
        value: `${summary.engaged} / ${summary.seats}`,
        ratio: summary.seats === 0 ? null : summary.engaged / summary.seats,
        title: 'Seats running a job, of all seats in the squad',
      });
    }

    return rows;
  });

  const streamLabel = $derived(board.status === 'reconnecting' ? 'RECONNECTING' : board.status === 'connecting' ? 'CONNECTING' : 'ONLINE');

  const clock = $derived(now);
  const timeText = $derived(new Date(clock).toLocaleTimeString('en-GB'));
  const dateText = $derived(new Date(clock).toLocaleDateString('en-GB', { weekday: 'short', day: 'numeric', month: 'short' }).toUpperCase());

  const tokensText = $derived(tokenEvents === 0 ? '—' : compactNumber(tokens));
  const tokensTitle = $derived(
    tokenEvents === 0
      ? 'No usage received since this view was opened. A total over time is not available.'
      : `${tokens.toLocaleString('en')} input + output tokens from ${tokenEvents} usage ${tokenEvents === 1 ? 'report' : 'reports'} received since this view was opened${tokenCost > 0 ? `, cost $${tokenCost.toFixed(2)}` : ''}`,
  );

  // --- Transitions: remember where every node sat, and let a live move fly from there. ---
  type Slot = NodeSlot & { sector: number };
  let lastSlots = new Map<number, Slot>();
  const pending = new Map<number, Slot>();

  $effect(() => {
    const slots = slotsById(sectors);

    untrack(() => {
      engine.retarget(slots);

      for (const [id, from] of pending) {
        const to = slots.get(id);
        const ticket = tickets.get(id);

        if (to && ticket && to.sector !== from.sector) {
          engine.start(id, from, to, to.sector, nodeTone(ticket));
        }
      }

      pending.clear();
      lastSlots = slots;
    });
  });

  function onActivity(event: StreamEvent): void {
    feed = [event.activity, ...feed.filter((row) => row.id !== event.activity.id)].slice(0, FEED_LIMIT);

    const id = event.activity.ticket_id;

    if (event.activity.kind === 'ticket.moved' && id !== null) {
      const from = lastSlots.get(id);

      if (from) {
        pending.set(id, from);
      }
    }
    if (event.activity.kind.startsWith('job.') || event.activity.kind === 'squad.updated') {
      scheduleSquad();
    }
  }

  let squadTimer: ReturnType<typeof setTimeout> | undefined;

  function scheduleSquad(): void {
    clearTimeout(squadTimer);
    squadTimer = setTimeout(() => void loadSquad(), 400);
  }

  async function loadSquad(): Promise<void> {
    try {
      squad = await api.squad();
      squadFailed = false;
    } catch {
      squadFailed = true;
    }
  }

  async function loadFeed(): Promise<void> {
    feedLoading = true;
    feedFailed = false;

    try {
      const page = await api.activity(undefined, 20);
      const live = feed;

      feed = [...live, ...page.items.filter((row) => !live.some((held) => held.id === row.id))].sort((a, b) => b.id - a.id).slice(0, FEED_LIMIT);
    } catch {
      feedFailed = true;
    } finally {
      feedLoading = false;
    }
  }

  onMount(() => {
    void loadSquad();
    void loadFeed();

    const clockTimer = setInterval(() => (now = Date.now()), 1000);
    const stopActivity = board.onActivity(onActivity);
    const stopTokens = jobEvents.subscribeAll((event) => {
      tally.add(event);
      tokens = tally.tokens;
      tokenCost = tally.costUsd;
      tokenEvents = tally.events;
    });

    return () => {
      clearInterval(clockTimer);
      clearTimeout(squadTimer);
      stopActivity();
      stopTokens();
      engine.destroy();
    };
  });

  function focusPanel(id: string): void {
    const panel = document.getElementById(id);

    panel?.scrollIntoView({ block: 'nearest' });
    panel?.focus();
  }

  function onSearchKeydown(event: KeyboardEvent): void {
    if (event.key === 'Escape' && boardFilter.query !== '') {
      event.preventDefault();
      boardFilter.query = '';
    }
  }
</script>

<div class="reactor" {inert}>
  <div class="stars" aria-hidden="true">
    {#each STARS as star, i (i)}
      <i style="left: {star.x}%; width: {star.size}px; height: {star.size}px; opacity: {star.alpha}; animation-duration: {star.duration}s; animation-delay: {star.delay}s; --y: {star.y}vh"></i>
    {/each}
  </div>
  <div class="vignette" aria-hidden="true"></div>
  <header class="top">
    <div class="pill" role="status"><span class="led" class:bad={board.status !== 'live'}></span>A.R.I.A. · {streamLabel}</div>
    <div class="brand">
      <h1>A.R.I.A.</h1>
      <p><time>{timeText}</time> · {dateText}</p>
    </div>
    <div class="tiles">
      <div class="tile" title={summary ? 'Seats running a job, of all seats in the squad' : 'The squad has not loaded'}>
        <b>{summary ? `${summary.engaged}/${summary.seats}` : '—'}</b><span>Agents</span>
      </div>
      <div class="tile" title="Jobs waiting in the queue"><b>{queue.count}</b><span>Queue</span></div>
      <div class="tile" title={tokensTitle}><b>{tokensText}</b><span>Tokens · since open</span></div>
      <button type="button" class="tile classic" onclick={() => void preferences.setBoardView('classic')}>
        <b aria-hidden="true">▦</b><span>Classic</span><span class="sr-only"> view</span>
      </button>
    </div>
  </header>

  <aside class="left">
    <div class="boot" style="--d: 100ms"><SystemPanel {metrics} /></div>
    <div class="boot grow" style="--d: 220ms"><SquadPanel {squad} failed={squadFailed} onRetry={() => void loadSquad()} /></div>
  </aside>

  <section class="stage" aria-label="Reactor">
    <ReactorStage {sectors} {tickets} {focused} {engine} engaged={summary ? summary.engaged : null} {share} onFocus={(index) => (picked = index)} />

    {#if !board.loaded}
      <p class="overlay" role="status">Powering up the reactor…</p>
    {:else if everything === 0}
      <p class="overlay" role="status">No tickets yet. Create one to light the reactor.</p>
    {:else if shown === 0}
      <p class="overlay" role="status">No ticket matches the filter.</p>
    {/if}
    {#if board.status === 'reconnecting'}
      <p class="banner" role="alert">Connection lost. Reconnecting…</p>
    {/if}
    {#if projects.several}
      <p class="hint">{projects.list.length} projects · filter with <code>Ask A.R.I.A.</code></p>
    {/if}
  </section>

  <aside class="right">
    <div class="boot" style="--d: 160ms">
      <FocusPanel column={focusedView ? focusedView.column : null} tickets={focusedView ? focusedView.tickets : []} total={focusedView ? focusedView.total : 0} {filtering} {now} />
    </div>
    <div class="boot grow" style="--d: 280ms"><ActivityPanel items={feed} loading={feedLoading} failed={feedFailed} onRetry={() => void loadFeed()} /></div>
  </aside>

  <footer class="dock">
    <div class="rounds">
      <button type="button" class="round" aria-pressed={picked === null} onclick={() => (picked = null)}><Target size={20} aria-hidden="true" /><span>Board</span></button>
      <button type="button" class="round" onclick={() => focusPanel('hud-activity')}><Activity size={20} aria-hidden="true" /><span>Activity</span></button>
    </div>
    <label class="ask">
      <Search size={16} aria-hidden="true" />
      <span class="sr-only">Ask A.R.I.A.: search tickets</span>
      <input
        bind:this={searchField}
        bind:value={boardFilter.query}
        type="search"
        placeholder="Ask A.R.I.A. … filter tickets (status:dev, state:running)"
        autocomplete="off"
        spellcheck="false"
        onkeydown={onSearchKeydown}
      />
    </label>
    <div class="rounds">
      <button type="button" class="round" onclick={() => focusPanel('hud-squad')}><Users size={20} aria-hidden="true" /><span>Squad</span></button>
      <button type="button" class="round" onclick={() => focusPanel('hud-system')}><Cog size={20} aria-hidden="true" /><span>System</span></button>
    </div>
  </footer>
</div>

<style>
  .reactor {
    --hud-text: #bfeaf5;
    --hud-muted: #8fd8e8;
    /* The mockup's frame: fixed side columns, a 64 px header and a 92 px dock. */
    --lw: 290px;
    --rw: 330px;
    position: absolute;
    inset: 0;
    display: grid;
    grid-template-columns: var(--lw) minmax(0, 1fr) var(--rw);
    grid-template-rows: 64px minmax(0, 1fr) 92px;
    gap: 14px;
    padding: 12px 16px;
    overflow: hidden;
    background: #02070d;
    color: var(--hud-text);
    font-family: var(--font-ui);
  }
  /* Behind everything: the grid, the specks, then the vignette; over everything: faint scanlines. */
  .reactor::before {
    content: '';
    position: absolute;
    inset: 0;
    pointer-events: none;
    background-image: linear-gradient(rgb(51 225 255 / 0.045) 1px, transparent 1px), linear-gradient(90deg, rgb(51 225 255 / 0.045) 1px, transparent 1px);
    background-size: 46px 46px;
  }
  .reactor::after {
    content: '';
    position: absolute;
    inset: 0;
    z-index: 50;
    pointer-events: none;
    background: repeating-linear-gradient(0deg, rgb(255 255 255 / 0.025) 0 1px, transparent 1px 3px);
    mix-blend-mode: overlay;
  }
  .stars,
  .vignette {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }
  .stars {
    overflow: hidden;
  }
  .stars i {
    position: absolute;
    top: 0;
    background: #7cf0ff;
    animation: rise linear infinite;
  }
  .vignette {
    background: radial-gradient(ellipse at center, transparent 45%, rgb(0 0 0 / 0.75));
  }
  @keyframes rise {
    from {
      transform: translateY(100vh);
    }
    to {
      transform: translateY(0);
    }
  }
  .top {
    grid-column: 1 / -1;
    display: grid;
    grid-template-columns: var(--lw) minmax(0, 1fr) var(--rw);
    gap: 14px;
    align-items: center;
    position: relative;
  }
  .pill {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 40px;
    padding: 0 16px;
    border: 1px solid rgb(56 225 255 / 0.5);
    border-radius: 999px;
    background: rgb(4 24 34 / 0.8);
    font: 700 12px var(--font-ui);
    letter-spacing: 0.16em;
    color: #e6fbff;
    white-space: nowrap;
  }
  .led {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: #38e1ff;
    flex: none;
  }
  .led.bad {
    background: #ffb84d;
  }
  .brand {
    text-align: center;
  }
  h1 {
    margin: 0;
    font: 700 30px/1 var(--font-ui);
    letter-spacing: 0.5em;
    padding-left: 0.5em;
    color: #e6fbff;
    text-shadow: 0 0 18px rgb(56 225 255 / 0.7);
  }
  .brand p {
    margin: 4px 0 0;
    font: 600 12px var(--font-code);
    letter-spacing: 0.16em;
    color: var(--hud-muted);
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 6px;
  }
  .tile {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    min-width: 0;
    height: 50px;
    padding: 0 4px;
    border: 1px solid rgb(56 225 255 / 0.4);
    background: rgb(4 24 34 / 0.8);
    color: #e6fbff;
  }
  .tile b {
    font: 700 15px/1.1 var(--font-code);
  }
  .tile span {
    font: 600 9px var(--font-ui);
    letter-spacing: 0.1em;
    text-transform: uppercase;
    color: var(--hud-muted);
    max-width: 100%;
    line-height: 1.15;
    text-align: center;
  }
  .tile.classic {
    cursor: pointer;
    border-color: #38e1ff;
  }
  .tile.classic:hover {
    background: rgb(56 225 255 / 0.18);
  }
  .tile:focus-visible,
  .round:focus-visible,
  .ask:focus-within {
    outline: 2px solid #fff;
    outline-offset: 2px;
  }
  .left,
  .right {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-height: 0;
    padding: 12px 0;
    position: relative;
  }
  .left > :global(div),
  .right > :global(div) {
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .grow {
    flex: 1;
  }
  .left :global(.panel),
  .right :global(.panel) {
    flex: 1;
  }
  .right > :first-child {
    flex: 1 1 50%;
  }
  .stage {
    position: relative;
    min-width: 0;
    min-height: 0;
  }
  .overlay {
    position: absolute;
    left: 50%;
    bottom: 6%;
    transform: translateX(-50%);
    margin: 0;
    padding: 6px 14px;
    border: 1px solid rgb(56 225 255 / 0.4);
    background: rgb(3 18 25 / 0.9);
    font: 600 13px var(--font-ui);
    letter-spacing: 0.06em;
    color: #e6fbff;
    text-align: center;
  }
  .banner {
    position: absolute;
    top: 4px;
    left: 50%;
    transform: translateX(-50%);
    margin: 0;
    padding: 4px 12px;
    border: 1px solid #ffb84d;
    background: rgb(3 18 25 / 0.92);
    color: #ffb84d;
    font: 600 12px var(--font-ui);
  }
  .hint {
    position: absolute;
    left: 0;
    bottom: 0;
    margin: 0;
    font: 500 11px var(--font-code);
    color: var(--hud-muted);
  }
  .dock {
    grid-column: 1 / -1;
    display: grid;
    grid-template-columns: auto minmax(0, 560px) auto;
    justify-content: center;
    align-items: center;
    gap: 18px;
    padding-top: 6px;
    position: relative;
  }
  .rounds {
    display: flex;
    gap: 10px;
  }
  .round {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 3px;
    padding: 6px 12px;
    border: 1px solid rgb(56 225 255 / 0.45);
    border-radius: 12px;
    background: rgb(4 24 34 / 0.8);
    color: #e6fbff;
    cursor: pointer;
  }
  .round span {
    font: 600 10px var(--font-ui);
    letter-spacing: 0.14em;
    text-transform: uppercase;
  }
  .round:hover,
  .round[aria-pressed='true'] {
    border-color: #38e1ff;
    background: rgb(56 225 255 / 0.18);
  }
  .ask {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 42px;
    padding: 0 14px;
    border: 1px solid rgb(56 225 255 / 0.5);
    background: rgb(4 24 34 / 0.85);
    color: #8fd8e8;
  }
  .ask input {
    flex: 1;
    min-width: 0;
    background: transparent;
    border: 0;
    outline: 0;
    color: #e6fbff;
    font: 500 14px var(--font-ui);
  }
  .ask input::placeholder {
    color: #8fd8e8;
    opacity: 1;
  }
  .boot {
    animation: boot 700ms var(--d, 0ms) both ease-out;
  }
  .top,
  .dock,
  .stage {
    animation: boot 700ms both ease-out;
  }
  @keyframes boot {
    from {
      opacity: 0;
      transform: translateY(6px);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .stars i {
      animation: none;
      transform: translateY(var(--y));
    }
    .boot,
    .top,
    .dock,
    .stage {
      animation: none;
    }
  }
  @media (max-width: 1180px) {
    .reactor {
      --lw: 240px;
      --rw: 280px;
    }
    .tile b {
      font-size: 13px;
    }
    .dock {
      gap: 8px;
    }
    .round {
      padding: 5px 8px;
    }
  }
</style>
