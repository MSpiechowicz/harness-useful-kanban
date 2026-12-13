<script lang="ts">
  import { api } from '$lib/api/client';
  import type { Role, RoleStatus, SquadStatus } from '$lib/api/types';
  import { ROLE_LABELS, STATION_LABELS } from '$lib/jobs';
  import {
    EFFORTS,
    HARNESSES,
    draftFromStatus,
    draftsFrom,
    roleWrites,
    squadPayload,
    type RoleDraft,
  } from '$lib/squad';

  import Autopilot from './Autopilot.svelte';
  import Select, { type SelectOption } from '../ui/Select.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsGroup from './SettingsGroup.svelte';
  import SettingsHeader from './SettingsHeader.svelte';
  import Notice from '../ui/Notice.svelte';

  type Tab = 'runtime' | 'agent';

  let status = $state<SquadStatus | null>(null);
  let drafts = $state({} as Record<Role, RoleDraft>);
  let selected = $state<Role>('pm');
  let tab = $state<Tab>('runtime');
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let busy = $state(false);

  const uid = $props.id();

  const HARNESS_OPTIONS: SelectOption[] = HARNESSES.map((harness) => ({ value: harness, label: harness }));
  const EFFORT_OPTIONS: SelectOption[] = [
    { value: '', label: "the harness's default" },
    ...EFFORTS.map((effort) => ({ value: effort, label: effort })),
  ];
  const RUNTIME_OPTIONS: SelectOption[] = [
    { value: 'process', label: 'process' },
    { value: 'docker', label: 'docker' },
  ];
  const TABS: { id: Tab; label: string }[] = [
    { id: 'runtime', label: 'Runtime' },
    { id: 'agent', label: 'Agent' },
  ];

  const role = $derived(status?.roles.find((candidate) => candidate.role === selected) ?? null);
  // Importing replaces every role, so it waits until no role has unsaved changes.
  const anyDirty = $derived(status !== null && status.roles.some((candidate) => isDirty(candidate)));
  const draft = $derived(drafts[selected]);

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
    } catch (loadError) {
      error = loadError instanceof Error ? loadError.message : 'Could not load the squad.';
    }
  }

  /** True when the role's form differs from what the daemon has. */
  function isDirty(candidate: RoleStatus): boolean {
    const current = drafts[candidate.role];

    return current !== undefined && JSON.stringify(current) !== JSON.stringify(draftFromStatus(candidate));
  }

  function summary(candidate: RoleStatus): string {
    const seats = `${candidate.seats.length} ${candidate.seats.length === 1 ? 'seat' : 'seats'}`;

    return [candidate.harness, candidate.model, seats].filter(Boolean).join(' · ');
  }

  function running(candidate: RoleStatus): number {
    return candidate.seats.filter((seat) => seat.job !== null).length;
  }

  function roleLine(candidate: RoleStatus): string {
    const works =
      candidate.stations.length > 0
        ? `Works ${candidate.stations.map((station) => STATION_LABELS[station]).join(' and ')}`
        : 'Works the board over MCP, with no station of its own';
    const queued = candidate.queued > 0 ? ` · ${candidate.queued} queued` : '';

    return `${works} · ${seatsLine(candidate)}${queued}`;
  }

  function seatsLine(candidate: RoleStatus): string {
    const busySeats = candidate.seats.filter((seat) => seat.job !== null);
    const count = `${candidate.seats.length} ${candidate.seats.length === 1 ? 'seat' : 'seats'}`;

    if (busySeats.length === 0) {
      return `${count}, all free`;
    }

    return `${count}: ${busySeats.map((seat) => `${seat.id} running ${seat.job!.key}`).join(', ')}`;
  }

  function select(next: Role): void {
    selected = next;
    notice = null;
    error = null;
  }

  function onTabKeydown(event: KeyboardEvent): void {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') {
      return;
    }

    event.preventDefault();
    tab = tab === 'runtime' ? 'agent' : 'runtime';
    document.getElementById(`${uid}-tab-${tab}`)?.focus();
  }

  function discard(): void {
    if (role) {
      drafts[selected] = draftFromStatus(role);
    }
  }

  /** Saves the selected role only: the other roles go out as the daemon has them, and their unsaved edits stay. */
  async function save(): Promise<void> {
    if (!status || busy) {
      return;
    }

    const saving = selected;

    busy = true;
    error = null;
    notice = null;

    try {
      // The other roles go out as the daemon has them now, not as this page loaded them, so a change made
      // elsewhere in the meantime (the MCP servers page, another tab) is kept.
      const current = await api.squad();
      const payload = squadPayload(current, { ...draftsFrom(current), [saving]: drafts[saving] });
      const saved = await api.setSquad(payload);
      const savedRole = saved.roles.find((candidate) => candidate.role === saving);

      status = saved;

      if (savedRole) {
        drafts[saving] = draftFromStatus(savedRole);
      }

      notice = `Saved the ${ROLE_LABELS[saving]}. It applies to jobs queued from now on; a job already queued keeps what it was queued with.`;
    } catch (saveError) {
      error = saveError instanceof Error ? saveError.message : 'Could not save the squad.';
    } finally {
      busy = false;
    }
  }

  async function importFromConfig(): Promise<void> {
    if (!status || busy) {
      return;
    }

    busy = true;
    error = null;
    notice = null;

    try {
      status = await api.importSquad();
      drafts = draftsFrom(status);
      notice = 'Imported the [squad] tables from the config file again.';
    } catch (importError) {
      error = importError instanceof Error ? importError.message : 'Could not import the config file.';
    } finally {
      busy = false;
    }
  }
</script>

<section aria-labelledby="squad-heading" class="flex flex-col gap-6">
  <SettingsHeader id="squad-heading" title="Squad" description="What each role runs on and how many seats it has.">
    {#snippet actions()}
      <button
        type="button"
        class="btn"
        disabled={busy || status === null || anyDirty}
        title={anyDirty ? 'Save or discard the unsaved changes first: importing replaces every role.' : undefined}
        onclick={() => void importFromConfig()}
      >
        Import from config file
      </button>
    {/snippet}
  </SettingsHeader>

  <Autopilot />

  {#if error}
    <p role="alert" class="notice-error">{error}</p>
  {/if}

  {#if notice}
    <Notice message={notice} ondismiss={() => (notice = null)} />
  {/if}

  {#if status === null}
    <p class="text-sm text-fg-3">Loading…</p>
  {:else}
    <div class="grid items-start gap-4 md:grid-cols-[14rem_minmax(0,1fr)]">
      <!-- The roles: one line each, the selected one is edited beside the list. -->
      <ul aria-label="Roles" class="flex flex-col gap-0.5 rounded-md border border-line bg-surface-2 p-1">
        {#each status.roles as candidate (candidate.role)}
          {@const active = candidate.role === selected}
          {@const dirty = isDirty(candidate)}
          {@const working = running(candidate)}

          <li>
            <button
              type="button"
              class="flex w-full items-center gap-2 rounded-sm px-2.5 py-2 text-left {active
                ? 'bg-accent-wash'
                : 'hover:bg-hover'}"
              aria-current={active ? 'true' : undefined}
              onclick={() => select(candidate.role)}
            >
              <span class="min-w-0 flex-1">
                <span class="block truncate text-sm {active ? 'font-semibold text-fg' : 'font-medium text-fg'}">
                  {ROLE_LABELS[candidate.role]}
                </span>
                <span class="block truncate text-xs text-fg-3">{summary(candidate)}</span>
              </span>

              {#if working > 0}
                <span class="chip tone-blue shrink-0" title="{working} running">{working} running</span>
              {/if}

              {#if dirty}
                <span class="size-2 shrink-0 rounded-full bg-tone tone-yellow" title="Unsaved changes"></span>
                <span class="sr-only">, unsaved changes</span>
              {/if}
            </button>
          </li>
        {/each}
      </ul>

      {#if role && draft}
        <SettingsGroup title={ROLE_LABELS[role.role]} description={roleLine(role)}>
          <div role="tablist" aria-label="{ROLE_LABELS[role.role]} settings" class="flex h-10 items-end gap-4 px-4">
            {#each TABS as option (option.id)}
              <button
                type="button"
                role="tab"
                id="{uid}-tab-{option.id}"
                aria-selected={tab === option.id}
                aria-controls="{uid}-panel"
                tabindex={tab === option.id ? 0 : -1}
                class="-mb-px h-10 border-b-2 border-transparent text-sm font-medium text-fg-3 hover:text-fg aria-selected:border-accent aria-selected:text-fg"
                onclick={() => (tab = option.id)}
                onkeydown={onTabKeydown}
              >
                {option.label}
              </button>
            {/each}
          </div>

          <!-- The form is locked while it saves, so an edit made meanwhile is not overwritten by the saved values. -->
          <div role="tabpanel" id="{uid}-panel" aria-labelledby="{uid}-tab-{tab}">
            <fieldset disabled={busy} class="min-w-0 divide-y divide-line">
              {#if tab === 'runtime'}
                <SettingRow label="Harness">
                  {#snippet children({ id, labelId })}
                    <Select
                      {id}
                      labelledby={labelId}
                      options={HARNESS_OPTIONS}
                      value={draft.harness}
                      onchange={(value) => (draft.harness = value as RoleDraft['harness'])}
                    />
                  {/snippet}
                </SettingRow>

                <SettingRow label="Model">
                  {#snippet children({ id })}
                    <input {id} class="field" type="text" placeholder="the harness's default" bind:value={draft.model} />
                  {/snippet}
                </SettingRow>

                <SettingRow label="Effort">
                  {#snippet children({ id, labelId })}
                    <Select
                      {id}
                      labelledby={labelId}
                      options={EFFORT_OPTIONS}
                      value={draft.effort}
                      onchange={(value) => (draft.effort = value as RoleDraft['effort'])}
                    />
                  {/snippet}
                </SettingRow>

                <SettingRow label="Runtime">
                  {#snippet children({ id, labelId })}
                    <Select
                      {id}
                      labelledby={labelId}
                      options={RUNTIME_OPTIONS}
                      value={draft.runtime}
                      onchange={(value) => (draft.runtime = value as RoleDraft['runtime'])}
                    />
                  {/snippet}
                </SettingRow>

                {#if draft.runtime === 'docker'}
                  <SettingRow label="Container image">
                    {#snippet children({ id })}
                      <input {id} class="field" type="text" placeholder="rust:1" bind:value={draft.image} />
                    {/snippet}
                  </SettingRow>
                {/if}

                <SettingRow label="Seats">
                  {#snippet children({ id })}
                    <input {id} class="field" type="number" min="1" max="16" bind:value={draft.seats} />
                  {/snippet}
                </SettingRow>

                <SettingRow label="Runner labels required" description="Comma-separated.">
                  {#snippet children({ id })}
                    <input {id} class="field" type="text" placeholder="gpu, linux" bind:value={draft.requires} />
                  {/snippet}
                </SettingRow>

                <SettingRow label="Timeout (seconds)">
                  {#snippet children({ id })}
                    <input {id} class="field" type="number" min="1" max="86400" bind:value={draft.timeout_secs} />
                  {/snippet}
                </SettingRow>

                <SettingRow label="Cost budget in US dollars">
                  {#snippet children({ id })}
                    <input {id} class="field" type="text" inputmode="decimal" placeholder="none" bind:value={draft.max_cost_usd} />
                  {/snippet}
                </SettingRow>

                <SettingRow label="Secret references" description="One per line: NAME = reference." layout="stacked">
                  {#snippet children({ id })}
                    <textarea
                      {id}
                      class="field font-mono text-xs"
                      rows="2"
                      placeholder="DATABASE_URL = env://DATABASE_URL"
                      bind:value={draft.env}
                    ></textarea>
                  {/snippet}
                </SettingRow>
              {:else}
                {#if roleWrites(role.role)}
                  <SettingRow label="Permission mode">
                    {#snippet children({ id })}
                      <input {id} class="field" type="text" placeholder="the harness's default" bind:value={draft.permission_mode} />
                    {/snippet}
                  </SettingRow>

                  <SettingRow label="Allowed tools" description="One per line." layout="stacked">
                    {#snippet children({ id })}
                      <textarea
                        {id}
                        class="field font-mono text-xs"
                        rows="2"
                        placeholder="Bash(cargo test:*)"
                        bind:value={draft.allowed_tools}
                      ></textarea>
                    {/snippet}
                  </SettingRow>
                {:else}
                  <p class="px-4 py-3 text-xs text-fg-3">
                    The {ROLE_LABELS[role.role]} role only reads, so it takes no permission mode and no allowed tools.
                  </p>
                {/if}

                <SettingRow label="Disallowed tools" description="One per line." layout="stacked">
                  {#snippet children({ id })}
                    <textarea
                      {id}
                      class="field font-mono text-xs"
                      rows="2"
                      placeholder="Bash(git push:*)"
                      bind:value={draft.disallowed_tools}
                    ></textarea>
                  {/snippet}
                </SettingRow>

                <SettingRow label="CLAUDE.md" description="Append the repository's CLAUDE.md to the prompt.">
                  {#snippet children({ id })}
                    <input {id} type="checkbox" class="block size-4 accent-accent-fill sm:ml-auto" bind:checked={draft.claude_md} />
                  {/snippet}
                </SettingRow>

                <SettingRow label="Extra prompt" description="Added to the role's prompt." layout="stacked">
                  {#snippet children({ id })}
                    <textarea
                      {id}
                      class="field text-sm"
                      rows="2"
                      placeholder="Always run the tests first."
                      bind:value={draft.prompt}
                    ></textarea>
                  {/snippet}
                </SettingRow>
              {/if}
            </fieldset>
          </div>

          <div class="flex items-center justify-end gap-2 px-4 py-3">
            <button type="button" class="btn" disabled={busy || !isDirty(role)} onclick={discard}>Discard changes</button>
            <button type="button" class="btn btn-primary" disabled={busy} onclick={() => void save()}>
              {busy ? 'Saving…' : 'Save'}
            </button>
          </div>
        </SettingsGroup>
      {/if}
    </div>

    <p class="text-xs text-fg-3">
      The squad lives in the daemon's database; the config file's [squad] tables were imported when it was fresh. Each
      role's MCP servers are on the MCP servers page.
    </p>
  {/if}
</section>
