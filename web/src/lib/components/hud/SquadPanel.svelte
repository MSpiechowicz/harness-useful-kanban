<script lang="ts">
  import type { SquadStatus } from '$lib/api/types';
  import { roleState } from '$lib/hud/metrics';
  import { ROLE_LABELS } from '$lib/jobs';
  import { ticketHref } from '$lib/stores/route.svelte';

  import HudPanel from './HudPanel.svelte';

  interface Props {
    squad: SquadStatus | null;
    failed: boolean;
    onRetry: () => void;
  }

  let { squad, failed, onRetry }: Props = $props();
</script>

<HudPanel title="Squad" id="hud-squad">
  {#if failed && !squad}
    <p class="note" role="alert">The squad could not be loaded. <button type="button" class="retry" onclick={onRetry}>Retry</button></p>
  {:else if !squad}
    <p class="note" role="status">Loading the squad…</p>
  {:else}
    <ul>
      {#each squad.roles as role (role.role)}
        {@const status = roleState(role)}
        <li>
          <span class="avatar" aria-hidden="true">{ROLE_LABELS[role.role].slice(0, 2).toUpperCase()}</span>
          <span class="who">
            <span class="name">{ROLE_LABELS[role.role]}</span>
            <span class="model">
              {role.model ?? role.harness}
              {#if status.ticketId !== null}
                · <a href={ticketHref(status.ticketId)} data-ticket-id={status.ticketId}>#{status.ticketId}</a>
              {/if}
            </span>
          </span>
          <span class="badge {status.state}">{status.state.toUpperCase()}</span>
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
    gap: 7px;
  }
  li {
    display: flex;
    align-items: center;
    gap: 9px;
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
  .avatar {
    flex: none;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: 50%;
    border: 1px solid rgb(56 225 255 / 0.5);
    font: 700 10px var(--font-ui);
    color: #8fd8e8;
  }
  .who {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .name {
    font: 600 13px var(--font-ui);
    color: #e6fbff;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .model {
    font: 500 11px var(--font-code);
    color: var(--hud-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .model a {
    color: #38e1ff;
  }
  .model a:focus-visible {
    outline: 2px solid #fff;
  }
  .badge {
    flex: none;
    padding: 1px 7px;
    border: 1px solid;
    font: 700 10px var(--font-ui);
    letter-spacing: 0.12em;
  }
  .badge.active {
    color: #38e1ff;
    border-color: #38e1ff;
  }
  .badge.queued {
    color: #ffb84d;
    border-color: #ffb84d;
  }
  .badge.idle {
    color: var(--hud-muted);
    border-color: rgb(143 216 232 / 0.4);
  }
</style>
