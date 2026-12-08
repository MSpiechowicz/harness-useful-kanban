<script lang="ts">
  import type { Snippet } from 'svelte';

  /** The top of a settings page: the title, a muted description, and the page's actions at the right. */
  let {
    title,
    description,
    id,
    actions,
  }: {
    title: string;
    description?: string;
    /** The id of the heading, for the page section's `aria-labelledby`. */
    id?: string;
    actions?: Snippet;
  } = $props();
</script>

<header class="flex flex-wrap items-start justify-between gap-x-4 gap-y-3">
  <div class="min-w-0">
    <h1 {id} class="text-xl">{title}</h1>

    {#if description}
      <p class="mt-1 text-sm text-fg-3">{description}</p>
    {/if}
  </div>

  {#if actions}
    <div class="flex shrink-0 flex-wrap items-center gap-2">
      {@render actions()}
    </div>
  {/if}
</header>
