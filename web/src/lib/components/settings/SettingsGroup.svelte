<script lang="ts">
  import type { Snippet } from 'svelte';

  /** A bordered surface of settings: an optional titled header, then rows separated by hairlines. */
  let {
    title,
    description,
    label,
    actions,
    children,
  }: {
    title?: string;
    /** A muted line under the title. */
    description?: string;
    /** Names the group when it shows no title, or when the title is not its name. */
    label?: string;
    /** Buttons at the right of the header. */
    actions?: Snippet;
    children: Snippet;
  } = $props();

  const uid = $props.id();
  const titleId = `${uid}-title`;
</script>

<section
  class="rounded-md border border-line bg-surface-2"
  aria-label={label}
  aria-labelledby={label || !title ? undefined : titleId}
>
  {#if title || actions}
    <header class="flex items-center justify-between gap-3 border-b border-line px-4 py-3">
      <div class="min-w-0">
        {#if title}
          <h2 id={titleId} class="truncate text-base">{title}</h2>
        {/if}

        {#if description}
          <p class="mt-0.5 text-xs text-fg-3">{description}</p>
        {/if}
      </div>

      {#if actions}
        <div class="flex shrink-0 items-center gap-2">
          {@render actions()}
        </div>
      {/if}
    </header>
  {/if}

  <div class="divide-y divide-line">
    {@render children()}
  </div>
</section>
