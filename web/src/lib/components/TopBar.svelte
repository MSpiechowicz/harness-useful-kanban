<script lang="ts">
  import LogOut from '@lucide/svelte/icons/log-out';
  import Plus from '@lucide/svelte/icons/plus';
  import Settings from '@lucide/svelte/icons/settings';

  import { board } from '$lib/stores/board.svelte';
  import { APPEARANCE_HREF, BOARD_HREF } from '$lib/stores/route.svelte';
  import { session } from '$lib/stores/session.svelte';

  let { onNewTicket }: { onNewTicket: () => void } = $props();
</script>

<header class="flex h-top-bar shrink-0 items-center gap-3 border-b border-line px-gutter">
  <a href={BOARD_HREF} class="text-base font-semibold tracking-tight text-fg">harness-useful-kanban</a>

  <div class="flex-1"></div>

  {#if board.status === 'reconnecting'}
    <span role="status" class="text-xs text-fg-3">Reconnecting</span>
  {/if}

  <button type="button" class="btn btn-primary" aria-keyshortcuts="n" onclick={onNewTicket}>
    <Plus size={16} aria-hidden="true" />
    New ticket
  </button>

  <a href={APPEARANCE_HREF} class="btn btn-ghost btn-icon" aria-label="Settings">
    <Settings size={18} aria-hidden="true" />
  </a>

  <button type="button" class="btn btn-ghost btn-icon" aria-label="Sign out" onclick={() => void session.signOut()}>
    <LogOut size={18} aria-hidden="true" />
  </button>
</header>
