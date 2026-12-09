<script lang="ts">
  import { api } from '$lib/api/client';
  import type { ProjectInfo, ProjectPayload } from '$lib/api/types';

  import Select, { type SelectOption } from '../ui/Select.svelte';
  import CopyValue from '../ui/CopyValue.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsGroup from './SettingsGroup.svelte';
  import SettingsHeader from './SettingsHeader.svelte';

  /** The form's working copy: text fields as text, lists as one text field each. */
  interface ProjectDraft {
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

  let project = $state<ProjectInfo | null>(null);
  let draft = $state<ProjectDraft | null>(null);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let busy = $state(false);

  const dirty = $derived(
    project !== null && draft !== null && JSON.stringify(draft) !== JSON.stringify(draftFrom(project)),
  );

  $effect(() => {
    if (project === null) {
      void load();
    }
  });

  function draftFrom(info: ProjectInfo): ProjectDraft {
    return {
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
      project = await api.project();
      draft = draftFrom(project);
    } catch (loadError) {
      error = loadError instanceof Error ? loadError.message : 'Could not load the project.';
    }
  }

  async function save(): Promise<void> {
    if (!project || !draft || busy) {
      return;
    }

    busy = true;
    error = null;
    notice = null;

    try {
      project = await api.setProject(payloadFrom(draft));
      draft = draftFrom(project);
      notice = 'Saved. It applies without a restart; a job already queued keeps what it was queued with.';
    } catch (saveError) {
      error = saveError instanceof Error ? saveError.message : 'Could not save the project.';
    } finally {
      busy = false;
    }
  }

  function discard(): void {
    if (project) {
      draft = draftFrom(project);
    }
  }

  async function importFromConfig(): Promise<void> {
    if (!project || busy) {
      return;
    }

    busy = true;
    error = null;
    notice = null;

    try {
      project = await api.importProject();
      draft = draftFrom(project);
      notice = 'Imported the [project] table from the config file again.';
    } catch (importError) {
      error = importError instanceof Error ? importError.message : 'Could not import the config file.';
    } finally {
      busy = false;
    }
  }
</script>

<section aria-labelledby="projects-heading" class="flex flex-col gap-6">
  <SettingsHeader
    id="projects-heading"
    title="Projects"
    description="The repository the jobs work in and where an approved ticket is pushed."
  >
    {#snippet actions()}
      <button
        type="button"
        class="btn"
        disabled={busy || project === null || dirty}
        title={dirty ? 'Save or discard the unsaved changes first: importing replaces the whole project.' : undefined}
        onclick={() => void importFromConfig()}
      >
        Import from config file
      </button>
    {/snippet}
  </SettingsHeader>

  {#if error}
    <p role="alert" class="notice-error">{error}</p>
  {/if}

  {#if notice}
    <p role="status" class="rounded-sm bg-accent-wash px-3 py-2 text-sm text-fg">{notice}</p>
  {/if}

  {#if project === null || draft === null}
    <p class="text-sm text-fg-3">Loading…</p>
  {:else}
    {@const form = draft}
    <SettingsGroup title="Repository">
      <SettingRow label="Path" description="The local checkout jobs work in; empty means none set.">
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

      <SettingRow label="Config file" description="The file the project was first imported from." control={false} layout="value">
        {#if project.config_file}
          <CopyValue value={project.config_file} label="config file path" />
        {:else}
          <span class="text-sm text-fg-3">none — the defaults apply</span>
        {/if}
      </SettingRow>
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
        <SettingRow label="Repository slug" description="owner/repo; GitLab may nest deeper.">
          {#snippet children({ id })}
            <input {id} class="field font-mono text-xs" type="text" placeholder="me/app" bind:value={form.slug} />
          {/snippet}
        </SettingRow>

        <SettingRow label="Token" description="A secret reference, never the token itself.">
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

    <div class="flex items-center justify-end gap-2">
      <button type="button" class="btn" disabled={busy || !dirty} onclick={discard}>Discard changes</button>
      <button type="button" class="btn btn-primary" disabled={busy || !dirty} onclick={() => void save()}>
        {busy ? 'Saving…' : 'Save project'}
      </button>
    </div>

    <div class="flex flex-col gap-1 text-xs text-fg-3">
      <p>
        The project lives in the daemon's database; the config file's [project] table was imported when it was fresh.
        Saving applies without a restart.
      </p>
      <p>Secret values never cross the board: the runner gets names and resolves them itself (design 9).</p>
      <p>
        With the plain forge, moving a ticket to Merge merges its branch into {form.remote}/{form.base_branch} and
        pushes. With an API forge, moving it to Awaiting approval pushes the branch and opens a PR, which the daemon
        merges once a reviewer approves.
      </p>
    </div>
  {/if}
</section>
