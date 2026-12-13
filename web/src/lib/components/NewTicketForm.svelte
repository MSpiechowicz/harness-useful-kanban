<script lang="ts">
  import { api } from '$lib/api/client';
  import { board } from '$lib/stores/board.svelte';
  import { projects } from '$lib/stores/projects.svelte';

  import Dialog from './ui/Dialog.svelte';
  import ProjectPicker from './ui/ProjectPicker.svelte';

  const TITLE_MAX = 200;
  const DESCRIPTION_MAX = 20000;

  let { onClose }: { onClose: () => void } = $props();

  let title = $state('');
  let description = $state('');
  let error: string | null = $state(null);
  let busy = $state(false);
  /** True while an image of the description is on its way to the daemon. */
  let uploading = $state(false);
  let titleField: HTMLInputElement | undefined = $state();
  /** The project the user picked; until then the first one. */
  let pickedProject: number | null = $state(null);

  const chosenProject = $derived(
    projects.list.some((project) => project.id === pickedProject) ? pickedProject : (projects.list[0]?.id ?? null),
  );

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();

    const trimmed = title.trim();

    if (trimmed === '') {
      error = 'A ticket needs a title.';
      titleField?.focus();

      return;
    }
    if (trimmed.length > TITLE_MAX) {
      error = `Keep the title within ${TITLE_MAX} characters.`;
      titleField?.focus();

      return;
    }

    const body = description.trim();

    if (body.length > DESCRIPTION_MAX) {
      error = `Keep the description within ${DESCRIPTION_MAX} characters.`;

      return;
    }

    busy = true;
    error = null;

    try {
      const ticket = await api.createTicket(
        trimmed,
        body || undefined,
        projects.several && chosenProject !== null ? chosenProject : undefined,
      );

      board.upsert(ticket);
      onClose();
    } catch (failure) {
      error = failure instanceof Error ? failure.message : 'Could not create the ticket.';
    } finally {
      busy = false;
    }
  }
</script>

<Dialog title="New ticket" size="xl" {onClose}>
  <form onsubmit={submit} novalidate>
    <label class="label" for="ticket-title">Title</label>
    <input
      id="ticket-title"
      class="field"
      type="text"
      autocomplete="off"
      data-autofocus
      aria-invalid={error ? 'true' : undefined}
      bind:this={titleField}
      bind:value={title}
    />

    {#if projects.several}
      <label class="label mt-4" for="ticket-project">Project</label>
      <ProjectPicker
        id="ticket-project"
        label="Project"
        projects={projects.list}
        value={chosenProject}
        onchange={(id) => (pickedProject = id)}
      />
    {/if}

    <label class="label mt-4" id="ticket-description-label" for="ticket-description">Description</label>
    <!-- The editor is a chunk of its own: the board does not carry it until a ticket is written. -->
    {#await import('./ui/RichTextEditor.svelte')}
      <div class="rounded-sm border border-line-strong bg-surface-1" style:min-height="50vh" aria-busy="true"></div>
    {:then { default: RichTextEditor }}
      <RichTextEditor
        id="ticket-description"
        labelledby="ticket-description-label"
        placeholder="What should be done? Paste or drop screenshots to attach them."
        minHeight="50vh"
        bind:value={description}
        bind:uploading
      />
    {:catch}
      <textarea id="ticket-description" class="field" rows="10" maxlength={DESCRIPTION_MAX} bind:value={description}></textarea>
    {/await}

    {#if error}
      <p role="alert" class="notice-error mt-4">{error}</p>
    {/if}

    <div class="mt-5 flex justify-end gap-2">
      <button type="button" class="btn btn-ghost" onclick={onClose}>Cancel</button>
      <button type="submit" class="btn btn-primary" disabled={busy || uploading}>Create ticket</button>
    </div>
  </form>
</Dialog>
