<script lang="ts">
  import ArrowLeft from '@lucide/svelte/icons/arrow-left';
  import Database from '@lucide/svelte/icons/database';
  import FolderGit from '@lucide/svelte/icons/folder-git';
  import LayoutDashboard from '@lucide/svelte/icons/layout-dashboard';
  import Palette from '@lucide/svelte/icons/palette';
  import Plug from '@lucide/svelte/icons/plug';
  import Users from '@lucide/svelte/icons/users';

  import type { SettingsPage } from '$lib/stores/route.svelte';
  import { BOARD_HREF, settingsHref } from '$lib/stores/route.svelte';

  import Appearance from './Appearance.svelte';
  import Board from './Board.svelte';
  import Data from './Data.svelte';
  import McpServers from './McpServers.svelte';
  import Projects from './Projects.svelte';
  import Squad from './Squad.svelte';

  let { page }: { page: SettingsPage } = $props();

  const PAGES: { page: SettingsPage; label: string; icon: typeof Users }[] = [
    { page: 'squad', label: 'Squad', icon: Users },
    { page: 'mcp', label: 'MCP servers', icon: Plug },
    { page: 'projects', label: 'Projects', icon: FolderGit },
    { page: 'board', label: 'Board', icon: LayoutDashboard },
    { page: 'data', label: 'Data', icon: Database },
    { page: 'appearance', label: 'Appearance', icon: Palette },
  ];
</script>

<div class="flex min-h-0 flex-col gap-6 md:flex-row md:gap-gutter">
  <div class="flex shrink-0 flex-col gap-3 md:w-48 md:self-start">
    <a href={BOARD_HREF} class="btn btn-ghost btn-sm self-start text-fg-2 hover:text-fg">
      <ArrowLeft size={16} aria-hidden="true" />
      Back to the board
    </a>

    <nav aria-label="Settings" class="flex gap-1 overflow-x-auto md:flex-col md:overflow-visible">
      {#each PAGES as entry (entry.page)}
        {@const active = entry.page === page}

        <a
          href={settingsHref(entry.page)}
          class="flex items-center gap-2.5 rounded-sm px-3 py-2 text-sm whitespace-nowrap {active
            ? 'bg-accent-wash font-medium text-fg'
            : 'text-fg-2 hover:bg-hover hover:text-fg'}"
          aria-current={active ? 'page' : undefined}
        >
          <entry.icon size={16} class="shrink-0 {active ? 'text-accent-text' : 'text-fg-3'}" aria-hidden="true" />
          {entry.label}
        </a>
      {/each}
    </nav>
  </div>

  <div class="min-w-0 max-w-3xl flex-1">
    {#if page === 'squad'}
      <Squad />
    {:else if page === 'mcp'}
      <McpServers />
    {:else if page === 'projects'}
      <Projects />
    {:else if page === 'board'}
      <Board />
    {:else if page === 'data'}
      <Data />
    {:else}
      <Appearance />
    {/if}
  </div>
</div>
