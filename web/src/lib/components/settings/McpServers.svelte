<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus';
  import Trash2 from '@lucide/svelte/icons/trash-2';

  import { api } from '$lib/api/client';
  import { ROLE_LABELS } from '$lib/jobs';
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

  import Select, { type SelectOption } from '../ui/Select.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsGroup from './SettingsGroup.svelte';
  import SettingsHeader from './SettingsHeader.svelte';
  import Notice from '../ui/Notice.svelte';

  let status = $state<SquadStatus | null>(null);
  let drafts = $state({} as Record<Role, RoleDraft>);
  let selected = $state<Role>('backend');
  let servers = $state<ServerDraft[]>([]);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let busy = $state(false);

  const ROLE_OPTIONS: SelectOption[] = ROLE_IDS.map((role) => ({ value: role, label: ROLE_LABELS[role] }));
  const TYPE_OPTIONS: SelectOption[] = [
    { value: 'stdio', label: 'stdio (a command)' },
    { value: 'http', label: 'http (a URL)' },
  ];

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
      notice = `Saved. The ${ROLE_LABELS[selected]} role's agent loads exactly these servers (--strict-mcp-config).`;
    } catch (saveError) {
      error = saveError instanceof Error ? saveError.message : 'Could not save the MCP servers.';
    } finally {
      busy = false;
    }
  }
</script>

<section aria-labelledby="mcp-heading" class="flex flex-col gap-6">
  <SettingsHeader
    id="mcp-heading"
    title="MCP servers"
    description="The MCP servers each role's agent loads, by name."
  >
    {#snippet actions()}
      <button type="button" class="btn btn-primary" disabled={busy || status === null} onclick={() => void save()}>
        {busy ? 'Saving…' : 'Save'}
      </button>
    {/snippet}
  </SettingsHeader>

  {#if error}
    <p role="alert" class="notice-error">{error}</p>
  {/if}

  {#if notice}
    <Notice message={notice} ondismiss={() => (notice = null)} />
  {/if}

  {#if status === null}
    <p class="text-sm text-fg-3">Loading…</p>
  {:else}
    <SettingsGroup>
      <SettingRow label="Role" description="Whose servers to edit.">
        {#snippet children({ id, labelId })}
          <Select
            {id}
            labelledby={labelId}
            options={ROLE_OPTIONS}
            value={selected}
            onchange={(value) => selectRole(value as Role)}
          />
        {/snippet}
      </SettingRow>
    </SettingsGroup>

    {#each servers as server, index (index)}
      <SettingsGroup title={server.name || 'New server'} label="MCP server {index + 1}">
        {#snippet actions()}
          <button
            type="button"
            class="btn btn-ghost btn-icon"
            aria-label="Remove server {index + 1}"
            onclick={() => removeServer(index)}
          >
            <Trash2 size={16} aria-hidden="true" />
          </button>
        {/snippet}

        <SettingRow label="Name">
          {#snippet children({ id })}
            <input {id} class="field" type="text" placeholder="memory" bind:value={server.name} />
          {/snippet}
        </SettingRow>

        <SettingRow label="Type">
          {#snippet children({ id, labelId })}
            <Select
              {id}
              labelledby={labelId}
              options={TYPE_OPTIONS}
              value={server.type}
              onchange={(value) => (server.type = value as ServerDraft['type'])}
            />
          {/snippet}
        </SettingRow>

        {#if server.type === 'stdio'}
          <SettingRow label="Command">
            {#snippet children({ id })}
              <input {id} class="field font-mono text-sm" type="text" placeholder="harness-memory" bind:value={server.command} />
            {/snippet}
          </SettingRow>

          <SettingRow label="Arguments" description="Comma-separated.">
            {#snippet children({ id })}
              <input {id} class="field font-mono text-sm" type="text" placeholder="mcp" bind:value={server.args} />
            {/snippet}
          </SettingRow>

          <SettingRow label="Environment" description="One per line: NAME = value." layout="stacked">
            {#snippet children({ id })}
              <textarea {id} class="field font-mono text-xs" rows="2" placeholder="DB = team" bind:value={server.env}></textarea>
            {/snippet}
          </SettingRow>
        {:else}
          <SettingRow label="URL">
            {#snippet children({ id })}
              <input
                {id}
                class="field font-mono text-sm"
                type="text"
                placeholder="https://mcp.example.com/mcp"
                bind:value={server.url}
              />
            {/snippet}
          </SettingRow>
        {/if}
      </SettingsGroup>
    {/each}

    {#if servers.length === 0}
      <p class="text-sm text-fg-3">The {ROLE_LABELS[selected]} role's agent gets no MCP servers.</p>
    {/if}

    <div>
      <button type="button" class="btn" onclick={addServer}>
        <Plus size={16} aria-hidden="true" />
        Add server
      </button>
    </div>

    <p class="text-xs text-fg-3">
      Jobs run with --strict-mcp-config, so the user's own servers stay unloaded, and agents cannot change servers
      themselves. Credentials are secret references (design 9).
    </p>
  {/if}
</section>
