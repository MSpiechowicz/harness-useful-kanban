<script lang="ts">
  import GitPullRequest from '@lucide/svelte/icons/git-pull-request';

  import type { TicketSummary } from '$lib/api/types';
  import type { BoardColumn } from '$lib/columns';
  import { ROLE_LABELS, STATE_LABELS } from '$lib/jobs';
  import { ticketHref } from '$lib/stores/route.svelte';
  import { formatRelative } from '$lib/timeline';

  import HudPanel from './HudPanel.svelte';

  interface Props {
    column: BoardColumn | null;
    tickets: TicketSummary[];
    total: number;
    filtering: boolean;
    now: number;
  }

  let { column, tickets, total, filtering, now }: Props = $props();

  const subtitle = $derived(
    column
      ? [`${tickets.length}${filtering ? ` of ${total}` : ''} ${tickets.length === 1 ? 'ticket' : 'tickets'}`, ...column.roles.map((role) => ROLE_LABELS[role])].join(' · ')
      : '',
  );
</script>

<HudPanel title={column ? column.label : 'Focus'} {subtitle} id="hud-focus">
  {#if !column}
    <p class="note">Select a sector to list its tickets.</p>
  {:else if tickets.length === 0}
    <p class="note">{filtering ? 'No ticket in this column matches the filter.' : 'No tickets in this column.'}</p>
  {:else}
    <ul>
      {#each tickets as ticket (ticket.id)}
        <li>
          <a href={ticketHref(ticket.id)} class="card" class:running={ticket.job?.state === 'running'} data-ticket-id={ticket.id}>
            <span class="meta">#{ticket.id} · round {ticket.round}</span>
            <span class="title">{ticket.title}</span>
            <span class="chips">
              {#if ticket.job}
                <span class="chip job">{ROLE_LABELS[ticket.job.role]} · {ticket.job.key} · {STATE_LABELS[ticket.job.state]}</span>
              {/if}
              {#if ticket.pr}
                <span class="chip pr">
                  <GitPullRequest size={11} aria-hidden="true" />
                  PR #{ticket.pr.number}
                </span>
              {/if}
              <span class="chip age">{formatRelative(ticket.updated_at, now)}</span>
            </span>
            {#if ticket.job?.state === 'running'}<span class="sweep" aria-hidden="true"></span>{/if}
          </a>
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
    gap: 8px;
  }
  .note {
    margin: 0;
    color: var(--hud-muted);
    font-size: 13px;
  }
  .card {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 8px 10px;
    overflow: hidden;
    border: 1px solid rgb(56 225 255 / 0.25);
    background: rgb(56 225 255 / 0.05);
    color: var(--hud-text);
    text-decoration: none;
  }
  .card:hover {
    border-color: #38e1ff;
    background: rgb(56 225 255 / 0.1);
  }
  .card:focus-visible {
    outline: 2px solid #fff;
    outline-offset: 1px;
  }
  .meta {
    font: 600 11px var(--font-code);
    letter-spacing: 0.08em;
    color: var(--hud-muted);
  }
  .title {
    font: 600 14px/1.3 var(--font-ui);
    color: #e6fbff;
    overflow-wrap: anywhere;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 6px;
    border: 1px solid rgb(56 225 255 / 0.3);
    font: 500 11px var(--font-code);
    color: #bfeaf5;
  }
  .chip.job {
    border-color: #38e1ff;
  }
  .sweep {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 2px;
    background: linear-gradient(90deg, transparent, #38e1ff, transparent);
    background-size: 40% 100%;
    background-repeat: no-repeat;
    animation: sweep 1.8s linear infinite;
  }
  @keyframes sweep {
    from {
      background-position: -40% 0;
    }
    to {
      background-position: 140% 0;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .sweep {
      animation: none;
      background-size: 100% 100%;
      opacity: 0.6;
    }
  }
</style>
