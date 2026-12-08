<script lang="ts">
  import LogOut from '@lucide/svelte/icons/log-out';
  import Plus from '@lucide/svelte/icons/plus';
  import Settings from '@lucide/svelte/icons/settings';
  import { onMount } from 'svelte';

  import { api } from '$lib/api/client';
  import mark from '$lib/brand/mark.svg';
  import type { ProjectInfo } from '$lib/api/types';
  import { board } from '$lib/stores/board.svelte';
  import { APPEARANCE_HREF, BOARD_HREF } from '$lib/stores/route.svelte';
  import { session } from '$lib/stores/session.svelte';

  const FALLBACK_NAME = 'harness-useful-kanban';

  let { onNewTicket }: { onNewTicket: () => void } = $props();

  let projectName = $state(FALLBACK_NAME);

  // The project the daemon serves: the forge slug, else the last segment of the repository path.
  function nameOf(info: Partial<ProjectInfo>): string {
    if (info.slug) {
      return info.slug;
    }

    const basename = info.repo?.split(/[\\/]/).filter(Boolean).at(-1);

    return basename ?? FALLBACK_NAME;
  }

  onMount(() => {
    void api
      .project()
      .then((info) => (projectName = nameOf(info)))
      .catch(() => {});
  });
</script>

<header class="flex h-top-bar shrink-0 items-center gap-3 border-b border-line px-gutter">
  <a href={BOARD_HREF} class="flex min-w-0 items-center gap-2.5 text-base font-semibold tracking-tight text-fg">
    <img src={mark} alt="" width="24" height="22" class="h-[22px] w-6 shrink-0" />
    <span class="truncate">{projectName}</span>
  </a>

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
