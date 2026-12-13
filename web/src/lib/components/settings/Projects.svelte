<script lang="ts">
  import { onMount } from 'svelte';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import FolderSearch from '@lucide/svelte/icons/folder-search';
  import GitBranch from '@lucide/svelte/icons/git-branch';
  import GitPullRequest from '@lucide/svelte/icons/git-pull-request';
  import Plus from '@lucide/svelte/icons/plus';

  import { api } from '$lib/api/client';
  import type { DetectedProject, ProjectInfo, ProjectPayload } from '$lib/api/types';
  import { projects } from '$lib/stores/projects.svelte';

  import Select, { type SelectOption } from '../ui/Select.svelte';
  import CopyValue from '../ui/CopyValue.svelte';
  import FolderPicker from './FolderPicker.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsGroup from './SettingsGroup.svelte';
  import SettingsHeader from './SettingsHeader.svelte';
  import Notice from '../ui/Notice.svelte';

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

  /** How a forge is named in the list and in the detection message. */
  const FORGE_NAMES: Record<string, string> = {
    plain: 'Plain git',
    github: 'GitHub',
    gitea: 'Gitea',
    gitlab: 'GitLab',
  };

  /** What the editor edits: a saved project's id, or `'new'` for one not saved yet. */
  type Selection = number | 'new' | null;

  let list = $state<ProjectInfo[] | null>(null);
  let selected = $state<Selection>(null);
  let draft = $state<ProjectDraft | null>(null);
  let confirmingDelete = $state(false);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let busy = $state(false);
  /** Whether the rarely changed fields (base ref, remote, secrets, API base, approvers) are shown. */
  let advancedOpen = $state(false);
  let detecting = $state(false);
  let detected = $state<string | null>(null);
  let detectError = $state<string | null>(null);
  let browsing = $state(false);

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
    advancedOpen = false;
    detected = null;
    detectError = null;
    browsing = false;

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

  /** Reads the folder in the Path field and fills the form from it; nothing is saved until Create or Save. */
  async function detect(): Promise<void> {
    if (!draft || detecting || draft.repo.trim() === '') {
      return;
    }

    const form = draft;
    const isNew = selected === 'new';

    detecting = true;
    detected = null;
    detectError = null;

    try {
      const found: DetectedProject = await api.detectProject(form.repo.trim());

      // The repository's name, unless the user named the project themselves: a name they typed stays, while an
      // empty one, the seeded `default` or one that only repeated the old repository's name follows the new folder.
      if (isNew || isAutomaticName(form.name, project)) {
        form.name = found.name;
      }

      form.repo = found.repo;
      form.remote = found.remote;
      form.base_branch = found.base_branch;
      form.base_ref = found.base_ref;
      form.forge = found.forge;
      form.slug = found.slug ?? '';
      form.api = found.api ?? '';
      form.token = found.token ?? '';
      detected = describeDetected(found);
    } catch (detectFailure) {
      detectError = detectFailure instanceof Error ? detectFailure.message : 'Could not read that folder.';
    } finally {
      detecting = false;
    }
  }

  /** Whether `name` was never really chosen: empty, the seeded `default`, or the last part of the saved slug/folder. */
  function isAutomaticName(name: string, saved: ProjectInfo | null | undefined): boolean {
    const trimmed = name.trim();

    if (trimmed === '' || trimmed === 'default') {
      return true;
    }

    const lastPart = (text: string | null | undefined): string =>
      (text ?? '').replace(/[\\/]+$/, '').split(/[\\/]/).pop() ?? '';

    return saved != null && (trimmed === lastPart(saved.slug) || trimmed === lastPart(saved.repo));
  }

  /** The folder picked in the dialog goes into the field, and the form is filled from it at once. */
  function chooseFolder(path: string): void {
    if (!draft) {
      return;
    }

    draft.repo = path;
    browsing = false;
    void detect();
  }

  function describeDetected(found: DetectedProject): string {
    const where = found.slug
      ? `${found.slug} on ${FORGE_NAMES[found.forge] ?? found.forge}`
      : `${found.name}, a plain git checkout`;

    return `Found ${where}, base branch ${found.base_branch}.`;
  }

  function onFolderKeydown(event: KeyboardEvent): void {
    if (event.key === 'Enter') {
      event.preventDefault();
      void detect();
    }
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
    <Notice message={notice} ondismiss={() => (notice = null)} />
  {/if}

  {#if list === null}
    <p class="text-sm text-fg-3">Loading…</p>
  {:else}
    <!-- Like the squad's role list: inset rounded rows, so selection, hover and focus all follow the corners. -->
    <section
      aria-label="Project list"
      class="flex max-h-80 flex-col gap-0.5 overflow-y-auto rounded-md border border-line bg-surface-2 p-1"
    >
      {#each list as item (item.id)}
        {@const active = selected === item.id}
        {@const Icon = item.forge === 'plain' ? GitBranch : GitPullRequest}

        <button
          type="button"
          class="flex w-full min-w-0 shrink-0 items-center gap-3 rounded-sm px-3 py-2 text-left transition-colors focus-visible:-outline-offset-2 disabled:cursor-not-allowed disabled:opacity-60 {active
            ? 'bg-accent-wash'
            : 'hover:bg-hover disabled:hover:bg-transparent'}"
          aria-pressed={active}
          disabled={dirty && !active}
          title={dirty && !active ? 'Save or discard the unsaved changes first.' : undefined}
          onclick={() => select(item.id)}
        >
          <span class="min-w-0 flex-1">
            <span class="block truncate text-sm text-fg {active ? 'font-semibold' : 'font-medium'}">{item.name}</span>
            {#if summaryOf(item)}
              <span class="mt-0.5 block truncate font-mono text-xs text-fg-3">{summaryOf(item)}</span>
            {:else}
              <span class="mt-0.5 block truncate text-xs text-fg-3">No local folder</span>
            {/if}
          </span>

          <span class="flex shrink-0 items-center gap-1.5 text-xs text-fg-3">
            <Icon size={14} class="shrink-0" aria-hidden="true" />
            <span>{FORGE_NAMES[item.forge] ?? item.forge}</span>
            {#if item.clone}
              <span aria-hidden="true">·</span>
              <span title="No local checkout: the runner clones it from the forge.">cloned by runner</span>
            {/if}
          </span>
        </button>
      {:else}
        <p class="px-3 py-2 text-sm text-fg-3">No projects yet. Add one to give the jobs a repository to work in.</p>
      {/each}
    </section>
  {/if}

  {#if draft !== null}
    {@const form = draft}

    <SettingsGroup title={project ? `Edit ${project.name}` : 'New project'}>
      <SettingRow
        label={selected === 'new' ? 'Local folder' : 'Path'}
        description={selected === 'new'
          ? 'A git checkout on this machine: the rest of the form is filled in from it. Leave it empty for a GitHub, Gitea or GitLab project: the runner then clones it from the forge.'
          : 'The local checkout jobs work in. Leave it empty for a GitHub, Gitea or GitLab project: the runner then clones it from the forge. The plain forge needs a local checkout.'}
        layout="stacked"
      >
        {#snippet children({ id })}
          <div class="flex flex-col gap-2 sm:flex-row">
            <input
              {id}
              class="field min-w-0 flex-1 font-mono text-xs"
              type="text"
              placeholder="/home/me/app"
              aria-describedby="folder-feedback"
              bind:value={form.repo}
              oninput={() => {
                detected = null;
                detectError = null;
              }}
              onkeydown={onFolderKeydown}
            />
            <button type="button" class="btn shrink-0" disabled={detecting} onclick={() => (browsing = true)}>
              <FolderSearch size={16} aria-hidden="true" />
              Browse…
            </button>
            <button
              type="button"
              class="btn shrink-0 {selected === 'new' ? 'btn-primary' : ''}"
              disabled={detecting || form.repo.trim() === ''}
              onclick={() => void detect()}
            >
              {#if detecting}
                Reading…
              {:else}
                {selected === 'new' ? 'Fill in from folder' : 'Re-detect'}
              {/if}
            </button>
          </div>

          <div id="folder-feedback" class="mt-1.5 text-xs empty:hidden">
            {#if detectError}
              <p role="alert" class="text-danger">{detectError}</p>
            {:else if detected}
              <p role="status" class="tone-green text-tone">{detected}</p>
            {:else if form.forge !== 'plain' && form.repo.trim() === ''}
              <p class="text-fg-3">No local folder: the runner clones this project from the forge.</p>
            {/if}
          </div>
        {/snippet}
      </SettingRow>

      <SettingRow label="Name" description="How the board names it, in the ticket form and on cards.">
        {#snippet children({ id })}
          <input {id} class="field" type="text" placeholder="app" bind:value={form.name} />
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

    {#if browsing}
      <FolderPicker start={form.repo} onSelect={chooseFolder} onClose={() => (browsing = false)} />
    {/if}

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
      {/if}
    </SettingsGroup>

    <section class="rounded-md border border-line bg-surface-2" aria-label="Advanced settings">
      <button
        type="button"
        class="flex w-full items-center gap-2 px-4 py-3 text-left text-sm font-medium text-fg-2 hover:text-fg"
        aria-expanded={advancedOpen}
        aria-controls="project-advanced"
        onclick={() => (advancedOpen = !advancedOpen)}
      >
        {#if advancedOpen}
          <ChevronDown size={16} class="shrink-0 text-fg-3" aria-hidden="true" />
        {:else}
          <ChevronRight size={16} class="shrink-0 text-fg-3" aria-hidden="true" />
        {/if}
        Advanced
        <span class="text-xs font-normal text-fg-3">base ref, remote, secrets{form.forge !== 'plain' ? ', API base, approvers' : ''}</span>
      </button>

      {#if advancedOpen}
        <div id="project-advanced" class="divide-y divide-line border-t border-line">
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

          {#if form.forge !== 'plain'}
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
        </div>
      {/if}
    </section>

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
          {busy ? 'Saving…' : selected === 'new' ? 'Create project' : 'Save'}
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
