<script lang="ts">
  import type { Activity } from '$lib/api/types';
  import { formatTime } from '$lib/format';

  let {
    items,
    hasMore,
    onLoadMore,
  }: { items: Activity[]; hasMore: boolean; onLoadMore: () => void } = $props();
</script>

{#if items.length > 0}
  <section aria-labelledby="timeline-heading">
    <h3 id="timeline-heading" class="text-sm text-fg-2">Activity</h3>

    <ol class="mt-3 flex flex-col gap-3 border-l border-line pl-4">
      {#each items as item (item.id)}
        <li>
          <p class="text-sm text-fg">{item.summary}</p>
          <p class="text-xs text-fg-3">
            <time datetime={item.at}>{formatTime(item.at)}</time> · {item.actor}
          </p>
        </li>
      {/each}
    </ol>

    {#if hasMore}
      <button type="button" class="btn btn-ghost mt-3" onclick={onLoadMore}>Show older</button>
    {/if}
  </section>
{/if}
