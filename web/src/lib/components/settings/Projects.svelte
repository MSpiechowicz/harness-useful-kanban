<script lang="ts">
  import { onMount } from 'svelte';
  import Plus from '@lucide/svelte/icons/plus';

  import { api } from '$lib/api/client';
  import type { ProjectInfo, ProjectPayload } from '$lib/api/types';
  import { projects } from '$lib/stores/projects.svelte';

  import Select, { type SelectOption } from '../ui/Select.svelte';
  import CopyValue from '../ui/CopyValue.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsGroup from './SettingsGroup.svelte';
  import SettingsHeader from './SettingsHeader.svelte';

  /** The form's working copy: text fields as text, lists as one text field each. */
  interface ProjectDraft {
    name: string;
    repo: string;
    base_ref: string;
    remote: string;
    base_branch: string;
    secrets: string;
    forge: string;
    slug: string;
    token: string;
    api: string;
    reviewers: string;
    webhook_secret: string;
  }

  const FORGE_OPTIONS: SelectOption[] = [
    { value: 'plain', label: 'Plain git — approval on the board' },
    { value: 'github', label: 'GitHub' },
    { value: 'gitea', label: 'Gitea / Forgejo / Codeberg' },
    { value: 'gitlab', label: 'GitLab' },
  ];

  /** What the editor edits: a saved project's id, or `'new'` for one not saved yet. */
  type Selection = number | 'new' | null;

  let list = $state<ProjectInfo[] | null>(null);
  let selected = $state<Selection>(null);
  let draft = $state<ProjectDraft | null>(null);
  let confirmingDelete = $state(false);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let busy = $state(false);

  /** The saved project being edited; null for a new one. */
  const project = $derived(typeof selected === 'number' ? (list?.find((item) => item.id === selected) ?? null) : null);
  const dirty = $derived(
    draft !== null &&
      (selected === 'new' || project !== null) &&
      JSON.stringify(draft) !== JSON.stringify(project ? draftFrom(project) : blankDraft()),
  );

  onMount(() => {
    void load();
  });

  function blankDraft(): ProjectDraft {
    return {
      name: '',
      repo: '',
      base_ref: 'HEAD',
      remote: 'origin',
      base_branch: 'main',
      secrets: '',
      forge: 'plain',
      slug: '',
      token: '',
      api: '',
      reviewers: '',
      webhook_secret: '',
    };
  }

  function draftFrom(info: ProjectInfo): ProjectDraft {
    return {
      name: info.name,
      repo: info.repo ?? '',
      base_ref: info.base_ref,
      remote: info.remote,
      base_branch: info.base_branch,
      secrets: info.secrets.join('\n'),
      forge: info.forge,
      slug: info.slug ?? '',
      token: info.token ?? '',
      api: info.api ?? '',
      reviewers: (info.reviewers ?? []).join(', '),
      webhook_secret: info.webhook_secret ?? '',
    };
  }

  function payloadFrom(form: ProjectDraft): ProjectPayload {
    const payload: ProjectPayload = {
      repo: form.repo.trim() === '' ? null : form.repo.trim(),
      base_ref: form.base_ref.trim(),
      remote: form.remote.trim(),
      base_branch: form.base_branch.trim(),
      secrets: form.secrets
        .split('\n')
        .map((line) => line.trim())
        .filter((line) => line !== ''),
      forge: form.forge,
    };

    // A new project may leave the name out (the daemon names it); a saved one always sends it.
    if (form.name.trim() !== '' || selected !== 'new') {
      payload.name = form.name.trim();
    }

    // The plain forge refuses the forge keys, so they are only sent for an API forge.
    if (form.forge !== 'plain') {
      payload.slug = form.slug.trim();
      payload.token = form.token.trim();

      if (form.api.trim() !== '') {
        payload.api = form.api.trim();
      }

      payload.reviewers = form.reviewers
        .split(',')
        .map((name) => name.trim())
        .filter((name) => name !== '');

      if (form.webhook_secret.trim() !== '') {
        payload.webhook_secret = form.webhook_secret.trim();
      }
    }

    return payload;
  }

  async function load(): Promise<void> {
    try {
      list = await api.projects();

      if (selected === null && list.length > 0) {
        select(list[0].id);
      }
    } catch (loadError) {
      error = loadError instanceof Error ? loadError.message : 'Could not load the projects.';
    }
  }

  function select(next: Selection): void {
    selected = next;
    confirmingDelete = false;
    error = null;
    notice = null;

    const saved = typeof next === 'number' ? list?.find((item) => item.id === next) : undefined;

    draft = next === null ? null : saved ? draftFrom(saved) : blankDraft();
  }

  /** Keeps the board-wide list (the ticket form, the cards' labels) in step with what was just saved. */
  function publish(next: ProjectInfo[]): void {
    list = next;
    projects.set(next);
  }

  async function save(): Promise<void> {
    if (!draft || busy || (selected !== 'new' && !project)) {
      return;
    }

    busy = true;
    error = null;
    notice = null;

    try {
      if (selected === 'new') {
        const created = await api.createProject(payloadFrom(draft));

        publish([...(list ?? []), created].sort((a, b) => a.id - b.id));
        select(created.id);
        notice = `Created ${created.name}. Tickets can go to it from now on.`;
      } else if (project) {
        const saved = await api.updateProject(project.id, payloadFrom(draft));

        publish((list ?? []).map((item) => (item.id === saved.id ? saved : item)));
        draft = draftFrom(saved);
        notice = 'Saved. It applies without a restart; a job reads its project’s repo and base when a runner takes it.';
      }
    } catch (saveError) {
      error = saveError instanceof Error ? saveError.message : 'Could not save the project.';
    } finally {
      busy = false;
    }
  }

  function discard(): void {
    draft = project ? draftFrom(project) : blankDraft();
  }

  async function remove(): Promise<void> {
    if (!project || busy) {
      return;
    }

    busy = true;
    error = null;
    notice = null;

    try {
      const gone = project;

      await api.deleteProject(gone.id);

      const rest = (list ?? []).filter((item) => item.id !== gone.id);

      publish(rest);
      select(rest[0]?.id ?? null);
      notice = `Deleted ${gone.name}.`;
    } catch (removeError) {
      confirmingDelete = false;
      error = removeError instanceof Error ? removeError.message : 'Could not delete the project.';
    } finally {
      busy = false;
    }
  }

  async function importFromConfig(): Promise<void> {
    if (list === null || busy) {
      return;
    }

    busy = true;
    error = null;
    notice = null;

    try {
      const imported = await api.importProject();
      const known = list.some((item) => item.id === imported.id);

      publish(known ? list.map((item) => (item.id === imported.id ? imported : item)) : [...list, imported].sort((a, b) => a.id - b.id));

      if (selected === imported.id) {
        draft = draftFrom(imported);
      }

      notice = 'Imported the [project] table from the config file again into the default project.';
    } catch (importError) {
      error = importError instanceof Error ? importError.message : 'Could not import the config file.';
    } finally {
      busy = false;
    }
  }

  function summaryOf(info: ProjectInfo): string {
    return info.slug || info.repo || '';
  }
</script>

<section aria-labelledby="projects-heading" class="flex flex-col gap-6">
  <SettingsHeader
    id="projects-heading"
    title="Projects"
    description="The repositories the jobs work in and where an approved ticket is pushed. A ticket belongs to one project."
  >
    {#snippet actions()}
      <button
        type="button"
        class="btn"
        disabled={busy || list === null || dirty}
        title={dirty
          ? 'Save or discard the unsaved changes first: importing replaces the whole default project.'
          : 'Re-read the config file’s [project] table into the default project.'}
        onclick={() => void importFromConfig()}
      >
        Import from config file
      </button>
      <button type="button" class="btn btn-primary" disabled={busy || list === null || dirty} onclick={() => select('new')}>
        <Plus size={16} aria-hidden="true" />
        New project
      </button>
    {/snippet}
  </SettingsHeader>

  {#if error}
    <p role="alert" class="notice-error">{error}</p>
  {/if}

  {#if notice}
    <p role="status" class="rounded-sm bg-accent-wash px-3 py-2 text-sm text-fg">{notice}</p>
  {/if}

  {#if list === null}
    <p class="text-sm text-fg-3">Loading…</p>
  {:else}
    <SettingsGroup label="Project list">
      {#each list as item (item.id)}
        {@const active = selected === item.id}

        <button
          type="button"
          class="flex w-full min-w-0 items-center gap-3 px-4 py-3 text-left disabled:cursor-not-allowed {active
            ? 'bg-accent-wash'
            : 'hover:bg-hover disabled:hover:bg-transparent'}"
          aria-pressed={active}
          disabled={dirty && !active}
          title={dirty && !active ? 'Save or discard the unsaved changes first.' : undefined}
          onclick={() => select(item.id)}
        >
          <span class="min-w-0 flex-1">
            <span class="block truncate text-sm font-medium text-fg">{item.name}</span>
            {#if summaryOf(item)}
              <span class="mt-0.5 block truncate font-mono text-xs text-fg-3">{summaryOf(item)}</span>
            {/if}
          </span>

          {#if item.clone}
            <span class="chip shrink-0" title="No local checkout: the runner clones it from the forge.">clone</span>
          {/if}
          <span class="chip shrink-0" data-forge={item.forge}>{item.forge}</span>
        </button>
      {:else}
        <p class="px-4 py-3 text-sm text-fg-3">No projects yet. Add one to give the jobs a repository to work in.</p>
      {/each}
    </SettingsGroup>
  {/if}

  {#if draft !== null}
    {@const form = draft}

    <SettingsGroup title={project ? `Edit ${project.name}` : 'New project'}>
      <SettingRow label="Name" description="How the board names it, in the ticket form and on cards.">
        {#snippet children({ id })}
          <input {id} class="field" type="text" placeholder="app" bind:value={form.name} />
        {/snippet}
      </SettingRow>
    </SettingsGroup>

    <SettingsGroup title="Repository">
      <SettingRow
        label="Path"
        description="The local checkout jobs work in. Leave it empty for a GitHub, Gitea or GitLab project: the runner then clones it from the forge. The plain forge needs a local checkout."
      >
        {#snippet children({ id })}
          <input {id} class="field font-mono text-xs" type="text" placeholder="/home/me/app" bind:value={form.repo} />
        {/snippet}
      </SettingRow>

      <SettingRow label="Base ref" description="Where each job branch starts.">
        {#snippet children({ id })}
          <input {id} class="field" type="text" bind:value={form.base_ref} />
        {/snippet}
      </SettingRow>

      <SettingRow label="Remote" description="Where branches are pushed.">
        {#snippet children({ id })}
          <input {id} class="field" type="text" bind:value={form.remote} />
        {/snippet}
      </SettingRow>

      <SettingRow label="Base branch" description="What pull requests merge into.">
        {#snippet children({ id })}
          <input {id} class="field" type="text" bind:value={form.base_branch} />
        {/snippet}
      </SettingRow>

      {#if project?.config_file}
        <SettingRow label="Config file" description="The file the project was first imported from." control={false} layout="value">
          <CopyValue value={project.config_file} label="config file path" />
        </SettingRow>
      {/if}
    </SettingsGroup>

    <SettingsGroup title="Secrets">
      <SettingRow label="Declared" description="Secret references, names only, one per line." layout="stacked">
        {#snippet children({ id })}
          <textarea
            {id}
            class="field font-mono text-xs"
            rows="2"
            placeholder="op://Dev/app-db/url"
            bind:value={form.secrets}
          ></textarea>
        {/snippet}
      </SettingRow>
    </SettingsGroup>

    <SettingsGroup title="Forge">
      <SettingRow label="Provider" description="Where pull requests live.">
        {#snippet children({ id, labelId })}
          <Select
            {id}
            labelledby={labelId}
            options={FORGE_OPTIONS}
            value={form.forge}
            onchange={(value) => (form.forge = value)}
          />
        {/snippet}
      </SettingRow>

      {#if form.forge !== 'plain'}
        <SettingRow label="Repository slug" description="owner/repo; GitLab may nest deeper. A clone project is cloned from it.">
          {#snippet children({ id })}
            <input {id} class="field font-mono text-xs" type="text" placeholder="me/app" bind:value={form.slug} />
          {/snippet}
        </SettingRow>

        <SettingRow label="Token" description="A secret reference, never the token itself. The daemon and the runner both resolve it.">
          {#snippet children({ id })}
            <input {id} class="field font-mono text-xs" type="text" placeholder="env://GITHUB_TOKEN" bind:value={form.token} />
          {/snippet}
        </SettingRow>

        <SettingRow label="API base" description="Empty for the default (gitea needs one, e.g. https://codeberg.org/api/v1).">
          {#snippet children({ id })}
            <input {id} class="field font-mono text-xs" type="text" placeholder="https://api.github.com" bind:value={form.api} />
          {/snippet}
        </SettingRow>

        <SettingRow label="Approvers" description="Comma-separated logins; empty means any reviewer but the bot.">
          {#snippet children({ id })}
            <input {id} class="field" type="text" placeholder="alice, bob" bind:value={form.reviewers} />
          {/snippet}
        </SettingRow>

        <SettingRow label="Webhook secret" description="A reference; empty disables the /webhooks endpoint.">
          {#snippet children({ id })}
            <input {id} class="field font-mono text-xs" type="text" placeholder="env://WEBHOOK_SECRET" bind:value={form.webhook_secret} />
          {/snippet}
        </SettingRow>
      {/if}
    </SettingsGroup>

    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        {#if project}
          {#if confirmingDelete}
            <span class="text-sm text-fg-2">Delete {project.name}?</span>
            <button type="button" class="btn text-danger" disabled={busy} onclick={() => void remove()}>
              Yes, delete project
            </button>
            <button type="button" class="btn btn-ghost" disabled={busy} onclick={() => (confirmingDelete = false)}>
              Keep it
            </button>
          {:else}
            <button type="button" class="btn text-danger" disabled={busy} onclick={() => (confirmingDelete = true)}>
              Delete project
            </button>
          {/if}
        {/if}
      </div>

      <div class="flex items-center gap-2">
        {#if selected === 'new'}
          <button type="button" class="btn" disabled={busy} onclick={() => select(list?.[0]?.id ?? null)}>Cancel</button>
        {/if}
        <button type="button" class="btn" disabled={busy || !dirty} onclick={discard}>Discard changes</button>
        <button
          type="button"
          class="btn btn-primary"
          disabled={busy || (!dirty && selected !== 'new')}
          onclick={() => void save()}
        >
          {busy ? 'Saving…' : selected === 'new' ? 'Create project' : 'Save project'}
        </button>
      </div>
    </div>

    <div class="flex flex-col gap-1 text-xs text-fg-3">
      <p>
        Projects live in the daemon's database; the config file's [project] table seeds the default project. Saving
        applies without a restart: a job reads its project's repo and base when a runner takes it, so a job already
        queued picks up the change.
      </p>
      <p>Secret values never cross the board: the runner gets names and resolves them itself (design 9).</p>
      <p>
        With the plain forge, moving a ticket to Merge merges its branch into {form.remote}/{form.base_branch} and
        pushes. With an API forge, moving it to Awaiting approval pushes the branch and opens a PR, which the daemon
        merges once a reviewer approves. An API-forge project without a Path is cloned by the runner and the branch is
        pushed to the forge.
      </p>
    </div>
  {/if}
</section>
