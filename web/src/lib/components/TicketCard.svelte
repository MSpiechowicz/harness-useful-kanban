<script lang="ts">
  import GitPullRequest from '@lucide/svelte/icons/git-pull-request';

  import type { TicketSummary } from '$lib/api/types';
  import { ticketStateIcon } from '$lib/columnStyle';
  import { ROLE_LABELS, STATE_LABELS } from '$lib/jobs';
  import { safeWebHref } from '$lib/markdown';
  import { ticketHref } from '$lib/stores/route.svelte';

  import ColumnIcon from './ColumnIcon.svelte';

  interface Props {
    ticket: TicketSummary;
    tabbable: boolean;
    stationLabel?: string;
  }

  let { ticket, tabbable, stationLabel }: Props = $props();

  // The ticket's own state, never the column's icon: the column header already says where it sits.
  const style = $derived(ticketStateIcon(ticket.station, ticket.job));

  // The forge sends the pull request address: the chip opens it only when it is a web address.
  const prHref = $derived(ticket.pr ? safeWebHref(ticket.pr.url) : null);

  // The PR chip sits inside the card's link: it opens the pull request and leaves the ticket page alone.
  function openPullRequest(event: Event): void {
    event.preventDefault();
    event.stopPropagation();
    window.open(prHref!, '_blank', 'noopener');
  }
</script>

<a class="card" href={ticketHref(ticket.id)} data-ticket-id={ticket.id} tabindex={tabbable ? 0 : -1}>
  <span class="flex items-center gap-2 text-xs text-fg-3">
    <ColumnIcon {...style} />
    <span class="font-mono">#{ticket.id}</span>
    {#if stationLabel}
      <span class="chip">{stationLabel}</span>
    {/if}
  </span>

  <span class="mt-2 line-clamp-3 block text-sm font-medium text-fg">{ticket.title}</span>

  {#if ticket.job || ticket.round > 0 || ticket.pr}
    <span class="mt-2 flex flex-wrap items-center gap-x-2 gap-y-1.5 text-xs text-fg-2">
      {#if ticket.job}
        <span class="flex items-center gap-1.5" data-job-state={ticket.job.state}>
          <span>{ROLE_LABELS[ticket.job.role]}</span>
          <span aria-hidden="true">·</span>
          <span><span class="sr-only">job{' '}</span>{STATE_LABELS[ticket.job.state]}</span>
        </span>
      {/if}

      {#if ticket.round > 0}
        <span class="chip">Round {ticket.round}</span>
      {/if}

      {#if ticket.pr}
        {#if prHref}
          <span
            role="link"
            tabindex="-1"
            title="Open the pull request in a new tab"
            class="chip cursor-pointer hover:bg-hover"
            onclick={openPullRequest}
            onkeydown={(event) => {
              if (event.key === 'Enter' || event.key === ' ') {
                openPullRequest(event);
              }
            }}
          >
            <GitPullRequest size={12} aria-hidden="true" />
            #{ticket.pr.number}
          </span>
        {:else}
          <span class="chip">
            <GitPullRequest size={12} aria-hidden="true" />
            #{ticket.pr.number}
          </span>
        {/if}
      {/if}
    </span>
  {/if}
</a>
