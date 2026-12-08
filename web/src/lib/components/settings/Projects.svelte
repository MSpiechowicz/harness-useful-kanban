<script lang="ts">
  import { api } from '$lib/api/client';
  import type { ProjectInfo } from '$lib/api/types';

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

<section aria-labelledby="projects-heading">
  <h1 id="projects-heading" class="text-xl">Projects</h1>
  <p class="mt-1 text-sm text-fg-3">
    The repository the jobs work in and where an approved ticket is pushed. In v0 the [project] table is read from
    the config file when the daemon starts — edit it there and restart.
  </p>

  {#if error}
    <p role="alert" class="notice-error mt-4">{error}</p>
  {:else if project === null}
    <p class="mt-6 text-sm text-fg-3">Loading…</p>
  {:else}
    <dl class="card mt-6 flex flex-col gap-3">
      <div>
        <dt class="label">Repository</dt>
        <dd class="font-mono text-sm text-fg">{project.repo ?? 'none set — jobs fail when a runner takes them'}</dd>
      </div>

      <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <div>
          <dt class="label">Base ref</dt>
          <dd class="font-mono text-sm text-fg">{project.base_ref}</dd>
        </div>
        <div>
          <dt class="label">Remote</dt>
          <dd class="font-mono text-sm text-fg">{project.remote}</dd>
        </div>
        <div>
          <dt class="label">Base branch</dt>
          <dd class="font-mono text-sm text-fg">{project.base_branch}</dd>
        </div>
      </div>

      <div>
        <dt class="label">Secret references (names only)</dt>
        {#if project.secrets.length === 0}
          <dd class="text-sm text-fg-3">None declared.</dd>
        {:else}
          <dd>
            <ul class="flex flex-col gap-1">
              {#each project.secrets as secret (secret)}
                <li class="font-mono text-sm text-fg">{secret}</li>
              {/each}
            </ul>
          </dd>
        {/if}
      </div>

      <div>
        <dt class="label">Config file</dt>
        <dd class="font-mono text-sm text-fg">{project.config_file ?? 'none — the defaults apply'}</dd>
      </div>

      <div>
        <dt class="label">Forge</dt>
        <dd class="text-sm text-fg">{forgeLine}</dd>
      </div>

      {#if project.forge !== 'plain'}
        <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div>
            <dt class="label">Forge token (reference)</dt>
            <dd class="font-mono text-sm text-fg">{project.token}</dd>
          </div>
          <div>
            <dt class="label">Reviewers who may approve</dt>
            <dd class="text-sm text-fg">
              {#if project.reviewers && project.reviewers.length > 0}
                {project.reviewers.join(', ')}
              {:else}
                any reviewer but the bot
              {/if}
            </dd>
          </div>
        </div>
      {/if}
    </dl>

    <p class="mt-4 text-xs text-fg-3">
      Values never cross the board: secret references travel to the runner as names, and the runner resolves them
      with its own access (design 9). With the plain forge, approval happens on the board: moving a ticket to Merge
      merges its branch into {project.remote}/{project.base_branch} and pushes. With an API forge (GitHub, Gitea),
      moving a ticket to Awaiting approval pushes its branch and opens a PR; the daemon merges it through the API
      once a reviewer approves.
    </p>
  {/if}
</section>
