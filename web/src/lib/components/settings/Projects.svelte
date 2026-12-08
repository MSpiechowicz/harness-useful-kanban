<script lang="ts">
  import { api } from '$lib/api/client';
  import type { ProjectInfo } from '$lib/api/types';

  import CopyValue from '../ui/CopyValue.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsGroup from './SettingsGroup.svelte';
  import SettingsHeader from './SettingsHeader.svelte';

  let project = $state<ProjectInfo | null>(null);
  let error = $state<string | null>(null);

  const FORGE_NAMES: Record<string, string> = { github: 'GitHub', gitea: 'Gitea', gitlab: 'GitLab' };

  const forgeLine = $derived(
    project === null
      ? ''
      : project.forge === 'plain'
        ? 'Plain git — approval on the board'
        : `${FORGE_NAMES[project.forge] ?? project.forge} — ${project.slug} (API: ${project.api})`,
  );

  $effect(() => {
    if (project === null) {
      void load();
    }
  });

  async function load(): Promise<void> {
    try {
      project = await api.project();
    } catch (loadError) {
      error = loadError instanceof Error ? loadError.message : 'Could not load the project.';
    }
  }
</script>

<section aria-labelledby="projects-heading" class="flex flex-col gap-6">
  <SettingsHeader
    id="projects-heading"
    title="Projects"
    description="The repository the jobs work in and where an approved ticket is pushed."
  />

  {#if error}
    <p role="alert" class="notice-error">{error}</p>
  {:else if project === null}
    <p class="text-sm text-fg-3">Loading…</p>
  {:else}
    <SettingsGroup title="Repository">
      <SettingRow label="Path" description="The local checkout jobs work in." control={false} layout="value">
        {#if project.repo}
          <CopyValue value={project.repo} label="repository path" />
        {:else}
          <span class="text-sm text-fg-3">none set — jobs fail when a runner takes them</span>
        {/if}
      </SettingRow>

      <SettingRow label="Base ref" description="Where each job branch starts." control={false} layout="value">
        <CopyValue value={project.base_ref} label="base ref" />
      </SettingRow>

      <SettingRow label="Remote" description="Where branches are pushed." control={false} layout="value">
        <CopyValue value={project.remote} label="remote" />
      </SettingRow>

      <SettingRow label="Base branch" description="What pull requests merge into." control={false} layout="value">
        <CopyValue value={project.base_branch} label="base branch" />
      </SettingRow>

      <SettingRow label="Config file" description="The project's settings file." control={false} layout="value">
        {#if project.config_file}
          <CopyValue value={project.config_file} label="config file path" />
        {:else}
          <span class="text-sm text-fg-3">none — the defaults apply</span>
        {/if}
      </SettingRow>
    </SettingsGroup>

    <SettingsGroup title="Secrets">
      <SettingRow label="Declared" description="Names only, never values." control={false} layout="value">
        {#if project.secrets.length === 0}
          <span class="text-sm text-fg-3">None declared.</span>
        {:else}
          <ul class="flex flex-col items-end gap-1">
            {#each project.secrets as secret (secret)}
              <li><CopyValue value={secret} label="secret reference {secret}" /></li>
            {/each}
          </ul>
        {/if}
      </SettingRow>
    </SettingsGroup>

    <SettingsGroup title="Forge">
      <SettingRow label="Provider" description="Where pull requests live." control={false} layout="value">
        <span class="text-sm text-fg">{forgeLine}</span>
      </SettingRow>

      {#if project.forge !== 'plain'}
        <SettingRow label="Token" description="A reference, never the token." control={false} layout="value">
          {#if project.token}
            <CopyValue value={project.token} label="forge token reference" />
          {:else}
            <span class="text-sm text-fg-3">none</span>
          {/if}
        </SettingRow>

        <SettingRow label="Approvers" description="Reviewers who may approve." control={false} layout="value">
          <span class="text-sm text-fg">
            {#if project.reviewers && project.reviewers.length > 0}
              {project.reviewers.join(', ')}
            {:else}
              any reviewer but the bot
            {/if}
          </span>
        </SettingRow>
      {/if}
    </SettingsGroup>

    <div class="flex flex-col gap-1 text-xs text-fg-3">
      <p>The [project] table is read from the config file when the daemon starts — edit it there and restart.</p>
      <p>Secret values never cross the board: the runner gets names and resolves them itself (design 9).</p>
      <p>
        With the plain forge, moving a ticket to Merge merges its branch into {project.remote}/{project.base_branch}
        and pushes. With an API forge, moving it to Awaiting approval pushes the branch and opens a PR, which the
        daemon merges once a reviewer approves.
      </p>
    </div>
  {/if}
</section>
