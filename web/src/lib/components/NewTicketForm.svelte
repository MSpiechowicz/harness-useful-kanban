<script lang="ts">
  import { api } from '$lib/api/client';
  import { board } from '$lib/stores/board.svelte';

  import Dialog from './ui/Dialog.svelte';

  const TITLE_MAX = 200;
  const DESCRIPTION_MAX = 20000;

  let { onClose }: { onClose: () => void } = $props();

  let title = $state('');
  let description = $state('');
  let error: string | null = $state(null);
  let busy = $state(false);
  let titleField: HTMLInputElement | undefined = $state();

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

    busy = true;
    error = null;

    try {
      const ticket = await api.createTicket(trimmed, description.trim() || undefined);

      board.upsert(ticket);
      onClose();
    } catch (failure) {
      error = failure instanceof Error ? failure.message : 'Could not create the ticket.';
    } finally {
      busy = false;
    }
  }
</script>

<Dialog title="New ticket" {onClose}>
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

    <label class="label mt-4" for="ticket-description">Description</label>
    <textarea id="ticket-description" class="field" rows="5" maxlength={DESCRIPTION_MAX} bind:value={description}></textarea>

    {#if error}
      <p role="alert" class="notice-error mt-4">{error}</p>
    {/if}

    <div class="mt-5 flex justify-end gap-2">
      <button type="button" class="btn btn-ghost" onclick={onClose}>Cancel</button>
      <button type="submit" class="btn btn-primary" disabled={busy}>Create ticket</button>
    </div>
  </form>
</Dialog>
