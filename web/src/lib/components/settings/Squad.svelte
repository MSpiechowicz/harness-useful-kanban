<script lang="ts">
  import { api } from '$lib/api/client';
  import type { Role, RoleStatus, SquadStatus } from '$lib/api/types';
  import {
    EFFORTS,
    HARNESSES,
    ROLE_IDS,
    draftsFrom,
    roleWrites,
    squadPayload,
    type RoleDraft,
  } from '$lib/squad';

  let status = $state<SquadStatus | null>(null);
  let drafts = $state({} as Record<Role, RoleDraft>);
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
    } catch (loadError) {
      error = loadError instanceof Error ? loadError.message : 'Could not load the squad.';
    }
  }

  function seatsLine(role: RoleStatus): string {
    const busySeats = role.seats.filter((seat) => seat.job !== null);

    if (busySeats.length === 0) {
      return `${role.seats.length} seat${role.seats.length === 1 ? '' : 's'}, all free`;
    }

    const jobs = busySeats.map((seat) => `${seat.id} running ${seat.job!.key}`).join(', ');

    return `${role.seats.length} seat${role.seats.length === 1 ? '' : 's'}: ${jobs}`;
  }

  async function save(): Promise<void> {
    if (!status || busy) {
      return;
    }

    busy = true;
    error = null;
    notice = null;

    try {
      status = await api.setSquad(squadPayload(status, drafts));
      notice = 'Saved. It applies to jobs queued from now on — a job already queued keeps what it was queued with.';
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
      notice = 'Re-imported the [squad] tables from the config file.';
    } catch (importError) {
      error = importError instanceof Error ? importError.message : 'Could not import the config file.';
    } finally {
      busy = false;
    }
  }
</script>

<section aria-labelledby="squad-heading">
  <div class="flex flex-wrap items-start justify-between gap-3">
    <div>
      <h1 id="squad-heading" class="text-xl">Squad</h1>
      <p class="mt-1 text-sm text-fg-3">
        What each role runs on and how many seats it has. The squad lives in the daemon's database; the config file's
        [squad] tables were imported when the database was fresh.
      </p>
    </div>

    <div class="flex gap-2">
      <button type="button" class="btn" disabled={busy || status === null} onclick={() => void importFromConfig()}>
        Import from config file
      </button>
      <button type="button" class="btn btn-primary" disabled={busy || status === null} onclick={() => void save()}>
        {busy ? 'Saving…' : 'Save squad'}
      </button>
    </div>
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
    <div class="mt-6 flex flex-col gap-4">
      {#each status.roles as role (role.role)}
        {@const draft = drafts[role.role]}

        {#if draft}
          <section class="card flex flex-col gap-4" aria-labelledby="role-{role.role}">
            <header>
              <h2 id="role-{role.role}" class="text-base">{role.role}</h2>
              <p class="mt-0.5 text-xs text-fg-3">
                {role.stations.length > 0 ? `Works ${role.stations.join(' + ')}` : 'Works the board over MCP, no station'}
                · {seatsLine(role)}
                {#if role.queued > 0}
                  · {role.queued} queued
                {/if}
              </p>
            </header>

            <div class="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3">
              <label class="block">
                <span class="label">Harness</span>
                <select
                  class="field"
                  value={draft.harness}
                  onchange={(event) => (draft.harness = event.currentTarget.value as RoleDraft['harness'])}
                >
                  {#each HARNESSES as harness (harness)}
                    <option value={harness}>{harness}</option>
                  {/each}
                </select>
              </label>

              <label class="block">
                <span class="label">Model</span>
                <input class="field" type="text" placeholder="the harness's default" bind:value={draft.model} />
              </label>

              <label class="block">
                <span class="label">Effort</span>
                <select
                  class="field"
                  value={draft.effort}
                  onchange={(event) => (draft.effort = event.currentTarget.value as RoleDraft['effort'])}
                >
                  <option value="">the harness's default</option>
                  {#each EFFORTS as effort (effort)}
                    <option value={effort}>{effort}</option>
                  {/each}
                </select>
              </label>

              <label class="block">
                <span class="label">Runtime</span>
                <select
                  class="field"
                  value={draft.runtime}
                  onchange={(event) => (draft.runtime = event.currentTarget.value as RoleDraft['runtime'])}
                >
                  <option value="process">process</option>
                  <option value="docker">docker</option>
                </select>
              </label>

              {#if draft.runtime === 'docker'}
                <label class="block">
                  <span class="label">Container image</span>
                  <input class="field" type="text" placeholder="rust:1" bind:value={draft.image} />
                </label>
              {/if}

              <label class="block">
                <span class="label">Seats</span>
                <input class="field" type="number" min="1" max="16" bind:value={draft.seats} />
              </label>

              <label class="block">
                <span class="label">Runner labels required</span>
                <input class="field" type="text" placeholder="gpu, linux" bind:value={draft.requires} />
              </label>

              <label class="block">
                <span class="label">Timeout (seconds)</span>
                <input class="field" type="number" min="1" max="86400" bind:value={draft.timeout_secs} />
              </label>

              <label class="block">
                <span class="label">Cost budget (USD)</span>
                <input class="field" type="text" inputmode="decimal" placeholder="none" bind:value={draft.max_cost_usd} />
              </label>
            </div>

            <label class="block">
              <span class="label">Secret references (one per line: NAME = reference)</span>
              <textarea class="field font-mono text-xs" rows="2" placeholder="DATABASE_URL = env://DATABASE_URL" bind:value={draft.env}></textarea>
            </label>

            <fieldset class="flex flex-col gap-4 border-t border-line pt-4">
              <legend class="label">Agent</legend>

              {#if roleWrites(role.role)}
                <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
                  <label class="block">
                    <span class="label">Permission mode</span>
                    <input class="field" type="text" placeholder="the harness's default" bind:value={draft.permission_mode} />
                  </label>

                  <label class="block">
                    <span class="label">Allowed tools (one per line)</span>
                    <textarea class="field font-mono text-xs" rows="2" placeholder="Bash(cargo test:*)" bind:value={draft.allowed_tools}></textarea>
                  </label>
                </div>
              {:else}
                <p class="text-xs text-fg-3">
                  The {role.role} role only reads, so it takes no permission mode and no allowed tools.
                </p>
              {/if}

              <label class="block">
                <span class="label">Disallowed tools (one per line)</span>
                <textarea class="field font-mono text-xs" rows="2" placeholder="Bash(git push:*)" bind:value={draft.disallowed_tools}></textarea>
              </label>

              <label class="flex items-center gap-2 text-sm text-fg">
                <input type="checkbox" class="accent-accent-fill" bind:checked={draft.claude_md} />
                Append the repository's CLAUDE.md to the prompt
              </label>

              <label class="block">
                <span class="label">Extra prompt for the role</span>
                <textarea class="field text-sm" rows="2" placeholder="Always run the tests first." bind:value={draft.prompt}></textarea>
              </label>
            </fieldset>
          </section>
        {/if}
      {/each}
    </div>

    <p class="mt-4 text-xs text-fg-3">
      Roles: {ROLE_IDS.join(', ')}. The MCP servers each role's agent loads are edited on the MCP servers page.
    </p>
  {/if}
</section>
