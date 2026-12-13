<script lang="ts">
  import { parseMarkdown, type Block, type Inline } from '$lib/markdown';

  let { source, class: className }: { source: string; class?: string } = $props();

  const blocks = $derived(parseMarkdown(source));

  const HEADINGS = {
    1: 'mt-4 mb-2 border-b border-line pb-1 text-xl font-semibold text-fg',
    2: 'mt-4 mb-2 border-b border-line pb-1 text-lg font-semibold text-fg',
    3: 'mt-3 mb-1.5 text-base font-semibold text-fg',
    4: 'mt-3 mb-1 text-sm font-semibold text-fg',
    5: 'mt-3 mb-1 text-sm font-semibold text-fg',
    6: 'mt-3 mb-1 text-sm font-semibold text-fg-2',
  } as const;
</script>

{#snippet inlines(nodes: Inline[])}
  {#each nodes as node, position (position)}
    {#if node.type === 'text'}
      {node.text}
    {:else if node.type === 'break'}
      <br />
    {:else if node.type === 'code'}
      <code class="rounded-sm bg-press px-1 py-0.5 font-mono text-[0.9em] break-words">{node.text}</code>
    {:else if node.type === 'strong'}
      <strong class="font-semibold">{@render inlines(node.children)}</strong>
    {:else if node.type === 'em'}
      <em>{@render inlines(node.children)}</em>
    {:else if node.type === 'del'}
      <del>{@render inlines(node.children)}</del>
    {:else if node.type === 'image'}
      <img
        src={node.src}
        alt={node.alt}
        loading="lazy"
        class="my-1 inline-block max-w-full rounded-md border border-line align-middle"
      />
    {:else if node.type === 'link'}
      <a
        href={node.href}
        target="_blank"
        rel="noreferrer"
        class="text-accent-text underline-offset-2 hover:underline"
      >
        {@render inlines(node.children)}
      </a>
    {/if}
  {/each}
{/snippet}

{#snippet blockList(list: Block[])}
  {#each list as block, position (position)}
    {#if block.type === 'paragraph'}
      <p class="my-2 first:mt-0 last:mb-0">{@render inlines(block.inline)}</p>
    {:else if block.type === 'heading'}
      <svelte:element this={`h${block.level}`} class="first:mt-0 {HEADINGS[block.level]}">
        {@render inlines(block.inline)}
      </svelte:element>
    {:else if block.type === 'code'}
      <pre
        class="my-2 overflow-x-auto rounded-md border border-line bg-surface-1 p-3 font-mono text-xs first:mt-0 last:mb-0"
        data-lang={block.lang || undefined}><code>{block.text}</code></pre>
    {:else if block.type === 'quote'}
      <blockquote class="my-2 border-l-2 border-line-strong pl-3 text-fg-2 first:mt-0 last:mb-0">
        {@render blockList(block.blocks)}
      </blockquote>
    {:else if block.type === 'rule'}
      <hr class="my-4 border-line" />
    {:else if block.type === 'list'}
      <svelte:element
        this={block.ordered ? 'ol' : 'ul'}
        class="my-2 pl-6 first:mt-0 last:mb-0 {block.ordered ? 'list-decimal' : 'list-disc'}"
        start={block.ordered && block.start !== 1 ? block.start : undefined}
      >
        {#each block.items as item, itemPosition (itemPosition)}
          {#if item.checked === undefined}
            <li class="my-0.5">{@render blockList(item.blocks)}</li>
          {:else}
            <li class="-ml-6 my-0.5 flex list-none items-start gap-2">
              <input
                type="checkbox"
                checked={item.checked}
                disabled
                class="mt-1 shrink-0"
                aria-label={item.checked ? 'Done' : 'Not done'}
              />
              <div class="min-w-0 flex-1">{@render blockList(item.blocks)}</div>
            </li>
          {/if}
        {/each}
      </svelte:element>
    {/if}
  {/each}
{/snippet}

<div class={['text-sm leading-relaxed break-words text-fg', className]} data-markdown>
  {@render blockList(blocks)}
</div>
