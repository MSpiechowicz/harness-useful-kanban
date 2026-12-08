<script lang="ts">
  import { api } from '$lib/api/client';
  import type { Comment } from '$lib/api/types';

  import Markdown from './Markdown.svelte';

  /** The daemon refuses a longer comment (its `MAX_DESCRIPTION_CHARS`). */
  const MAX_CHARS = 20000;
  const COUNTER_FROM = 18000;

  let { ticketId, onPosted }: { ticketId: number; onPosted: (comment: Comment) => void } = $props();

  const uid = $props.id();
  const headingId = `${uid}-heading`;
  const tabs = [
    { id: 'write', label: 'Write' },
    { id: 'preview', label: 'Preview' },
  ] as const;

  let body = $state('');
  let tab: 'write' | 'preview' = $state('write');
  let busy = $state(false);
  let error: string | null = $state(null);

  const trimmed = $derived(body.trim());
  const canPost = $derived(trimmed !== '' && !busy);

  async function post(): Promise<void> {
    if (!canPost) {
      return;
    }
    if (body.trim().length > MAX_CHARS) {
      error = `A comment can have at most ${MAX_CHARS} characters.`;

      return;
    }

    busy = true;
    error = null;

    try {
      const comment = await api.addComment(ticketId, body);

      body = '';
      tab = 'write';
      onPosted(comment);
    } catch (failure) {
      error = failure instanceof Error ? failure.message : 'Could not post the comment.';
    } finally {
      busy = false;
    }
  }

  function onSubmit(event: SubmitEvent): void {
    event.preventDefault();
    void post();
  }

  function onTextareaKeydown(event: KeyboardEvent): void {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      void post();
    }
  }

  function onTabKeydown(event: KeyboardEvent): void {
    const step = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0;

    if (step === 0) {
      return;
    }

    event.preventDefault();

    const next = tabs[(tabs.findIndex((candidate) => candidate.id === tab) + step + tabs.length) % tabs.length];

    tab = next.id;
    document.getElementById(`${uid}-tab-${next.id}`)?.focus();
  }
</script>

<section aria-labelledby={headingId}>
  <h2 id={headingId} class="mb-3 text-sm font-semibold text-fg">Add a comment</h2>

  <!-- One box: the field has no frame of its own, the box shows focus for it. -->
  <form
    class="overflow-hidden rounded-md border border-line-strong bg-surface-1 transition-colors focus-within:border-accent has-aria-invalid:border-danger has-[textarea:focus-visible]:outline-2 has-[textarea:focus-visible]:outline-offset-2 has-[textarea:focus-visible]:outline-focus"
    onsubmit={onSubmit}
  >
    <div role="tablist" aria-label="Comment editor" class="flex h-10 items-end gap-4 border-b border-line bg-surface-2 px-3">
      {#each tabs as option (option.id)}
        <button
          type="button"
          role="tab"
          id="{uid}-tab-{option.id}"
          aria-selected={tab === option.id}
          aria-controls="{uid}-panel-{option.id}"
          tabindex={tab === option.id ? 0 : -1}
          class="-mb-px h-10 border-b-2 border-transparent text-sm font-medium text-fg-3 hover:text-fg aria-selected:border-accent aria-selected:text-fg"
          onclick={() => (tab = option.id)}
          onkeydown={onTabKeydown}
        >
          {option.label}
        </button>
      {/each}
    </div>

    <div
      role="tabpanel"
      id="{uid}-panel-write"
      aria-labelledby="{uid}-tab-write"
      hidden={tab !== 'write'}
    >
      <textarea
        bind:value={body}
        class="block h-40 w-full resize-none bg-transparent px-3 py-2.5 text-sm leading-6 text-fg placeholder:text-fg-3 focus-visible:outline-none"
        maxlength={MAX_CHARS}
        aria-labelledby={headingId}
        aria-describedby="{uid}-hint"
        placeholder="Leave a comment"
        aria-invalid={error ? 'true' : undefined}
        onkeydown={onTextareaKeydown}
      ></textarea>
    </div>

    <div
      role="tabpanel"
      id="{uid}-panel-preview"
      aria-labelledby="{uid}-tab-preview"
      hidden={tab !== 'preview'}
      class="h-40 overflow-y-auto px-3 py-2.5"
    >
      {#if trimmed === ''}
        <p class="text-sm text-fg-3">Nothing to preview.</p>
      {:else}
        <Markdown source={body} />
      {/if}
    </div>

    <div class="flex flex-wrap items-center justify-between gap-3 border-t border-line bg-surface-2 px-3 py-2">
      <p id="{uid}-hint" class="text-xs text-fg-3">
        Markdown is supported. Press Ctrl+Enter to post.
        {#if body.length >= COUNTER_FROM}
          <span class="tabular-nums" role="status">{body.length} / {MAX_CHARS}</span>
        {/if}
      </p>

      <button type="submit" class="btn btn-primary" disabled={!canPost}>Comment</button>
    </div>
  </form>

  {#if error}
    <p role="alert" class="notice-error mt-2">{error}</p>
  {/if}
</section>
