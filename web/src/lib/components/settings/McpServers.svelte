<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus';
  import Trash2 from '@lucide/svelte/icons/trash-2';

  import { api } from '$lib/api/client';
  import type { McpServer, Role, SquadStatus } from '$lib/api/types';
  import {
    ROLE_IDS,
    draftsFrom,
    normalizeAgent,
    serverDraftFrom,
    serverFromDraft,
    squadPayload,
    type RoleDraft,
    type ServerDraft,
  } from '$lib/squad';

  let status = $state<SquadStatus | null>(null);
  let drafts = $state({} as Record<Role, RoleDraft>);
  let selected = $state<Role>('backend');
  let servers = $state<ServerDraft[]>([]);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let busy = $state(false);

  $effect(() => {
    if (status === null) {
      void load();
    }
  });

  async function load(): Promise<void> {
    error = null;

    try {
      status = await api.squad();
      drafts = draftsFrom(status);
      servers = serversOf(selected);
    } catch (loadError) {
      error = loadError instanceof Error ? loadError.message : 'Could not load the squad.';
    }
  }

  function serversOf(role: Role): ServerDraft[] {
    if (!status) {
      return [];
    }

    const agent = normalizeAgent(status.roles.find((entry) => entry.role === role)?.agent);

    return Object.entries(agent.mcp_servers).map(([name, server]) => serverDraftFrom(name, server));
  }

  function selectRole(role: Role): void {
    selected = role;
    servers = serversOf(role);
    notice = null;
    error = null;
  }

  function addServer(): void {
    servers = [...servers, { name: '', type: 'stdio', command: '', args: '', env: '', url: '' }];
  }

  function removeServer(index: number): void {
    servers = servers.filter((_, position) => position !== index);
  }

  async function save(): Promise<void> {
    if (!status || busy) {
      return;
    }

    busy = true;
    error = null;
    notice = null;

    try {
      const mcpServers: Record<string, McpServer> = {};

      for (const draft of servers) {
        const { name, server } = serverFromDraft(draft);

        if (mcpServers[name]) {
          throw new Error(`Two MCP servers are named \`${name}\`.`);
        }

        mcpServers[name] = server;
      }

      const payload = squadPayload(status, drafts);
      payload[selected].agent.mcp_servers = mcpServers;

      status = await api.setSquad(payload);
      notice = `Saved. The ${selected} role's agent loads exactly these servers (--strict-mcp-config).`;
    } catch (saveError) {
      error = saveError instanceof Error ? saveError.message : 'Could not save the MCP servers.';
    } finally {
      busy = false;
    }
  }
</script>

<section aria-labelledby="mcp-heading">
  <div class="flex flex-wrap items-start justify-between gap-3">
    <div>
      <h1 id="mcp-heading" class="text-xl">MCP servers</h1>
      <p class="mt-1 text-sm text-fg-3">
        The MCP servers each role's agent loads, by name. Jobs run with --strict-mcp-config, so the user's own servers
        stay unloaded; agents cannot add or change servers themselves. Credentials are secret references (design 9).
      </p>
    </div>

    <button type="button" class="btn btn-primary" disabled={busy || status === null} onclick={() => void save()}>
      {busy ? 'Saving…' : 'Save'}
    </button>
  </div>

  {#if error}
    <p role="alert" class="notice-error mt-4">{error}</p>
  {/if}

  {#if notice}
    <p role="status" class="mt-4 rounded-sm bg-accent-wash px-3 py-2 text-sm text-fg">{notice}</p>
  {/if}

  {#if status === null}
    <p class="mt-6 text-sm text-fg-3">Loading…</p>
  {:else}
    <label class="mt-6 block max-w-xs">
      <span class="label">Role</span>
      <select class="field" value={selected} onchange={(event) => selectRole((event.currentTarget as HTMLSelectElement).value as Role)}>
        {#each ROLE_IDS as role (role)}
          <option value={role}>{role}</option>
        {/each}
      </select>
    </label>

    <div class="mt-4 flex flex-col gap-4">
      {#each servers as server, index (index)}
        <section class="card flex flex-col gap-4" aria-label="MCP server {index + 1}">
          <div class="flex items-start justify-between gap-3">
            <div class="grid flex-1 grid-cols-1 gap-4 sm:grid-cols-2">
              <label class="block">
                <span class="label">Name</span>
                <input class="field" type="text" placeholder="memory" bind:value={server.name} />
              </label>

              <label class="block">
                <span class="label">Type</span>
                <select
                  class="field"
                  value={server.type}
                  onchange={(event) => (server.type = event.currentTarget.value as ServerDraft['type'])}
                >
                  <option value="stdio">stdio (a command)</option>
                  <option value="http">http (a URL)</option>
                </select>
              </label>
            </div>

            <button
              type="button"
              class="btn btn-ghost btn-icon mt-5"
              aria-label="Remove server {index + 1}"
              onclick={() => removeServer(index)}
            >
              <Trash2 size={16} aria-hidden="true" />
            </button>
          </div>

          {#if server.type === 'stdio'}
            <label class="block">
              <span class="label">Command</span>
              <input class="field font-mono text-sm" type="text" placeholder="harness-memory" bind:value={server.command} />
            </label>

            <label class="block">
              <span class="label">Arguments (comma-separated)</span>
              <input class="field font-mono text-sm" type="text" placeholder="mcp" bind:value={server.args} />
            </label>

            <label class="block">
              <span class="label">Environment (one per line: NAME = value)</span>
              <textarea class="field font-mono text-xs" rows="2" placeholder="DB = team" bind:value={server.env}></textarea>
            </label>
          {:else}
            <label class="block">
              <span class="label">URL</span>
              <input class="field font-mono text-sm" type="text" placeholder="https://mcp.example.com/mcp" bind:value={server.url} />
            </label>
          {/if}
        </section>
      {/each}

      {#if servers.length === 0}
        <p class="text-sm text-fg-3">The {selected} role's agent gets no MCP servers.</p>
      {/if}

      <div>
        <button type="button" class="btn" onclick={addServer}>
          <Plus size={16} aria-hidden="true" />
          Add server
        </button>
      </div>
    </div>
  {/if}
</section>
