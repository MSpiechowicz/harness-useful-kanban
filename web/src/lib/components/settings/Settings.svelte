<script lang="ts">
  import type { SettingsPage } from '$lib/stores/route.svelte';
  import { settingsHref } from '$lib/stores/route.svelte';

  import Appearance from './Appearance.svelte';
  import Data from './Data.svelte';
  import McpServers from './McpServers.svelte';
  import Projects from './Projects.svelte';
  import Squad from './Squad.svelte';

  let { page }: { page: SettingsPage } = $props();

  const PAGES: { page: SettingsPage; label: string }[] = [
    { page: 'squad', label: 'Squad' },
    { page: 'mcp', label: 'MCP servers' },
    { page: 'projects', label: 'Projects' },
    { page: 'data', label: 'Data' },
    { page: 'appearance', label: 'Appearance' },
  ];
</script>

<div class="flex min-h-0 gap-gutter">
  <nav aria-label="Settings" class="flex w-40 shrink-0 flex-col gap-1 self-start pt-1">
    {#each PAGES as entry (entry.page)}
      <a
        href={settingsHref(entry.page)}
        class="rounded-sm px-3 py-2 text-sm {entry.page === page
          ? 'bg-accent-wash font-medium text-fg'
          : 'text-fg-2 hover:bg-hover hover:text-fg'}"
        aria-current={entry.page === page ? 'page' : undefined}
      >
        {entry.label}
      </a>
    {/each}
  </nav>

  <div class="min-w-0 flex-1">
    {#if page === 'squad'}
      <Squad />
    {:else if page === 'mcp'}
      <McpServers />
    {:else if page === 'projects'}
      <Projects />
    {:else if page === 'data'}
      <Data />
    {:else}
      <Appearance />
    {/if}
  </div>
</div>
