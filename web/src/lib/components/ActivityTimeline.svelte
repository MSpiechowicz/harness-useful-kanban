<script lang="ts">
  import type { Activity, Comment } from '$lib/api/types';
  import { formatTime } from '$lib/format';
  import { actorLabel, commentIdOf, formatRelative, timelineKind } from '$lib/timeline';

  import Markdown from './Markdown.svelte';

  let {
    items,
    comments,
    hasMore,
    loadingMore = false,
    onLoadMore,
  }: {
    /** Oldest first. */
    items: Activity[];
    /** The ticket's comments by id; a `comment.created` row shows the comment its data names. */
    comments: Record<number, Comment>;
    hasMore: boolean;
    loadingMore?: boolean;
    onLoadMore: () => void;
  } = $props();

  function commentOf(row: Activity): Comment | undefined {
    const id = row.kind === 'comment.created' ? commentIdOf(row) : null;

    return id === null ? undefined : comments[id];
  }
</script>

{#if items.length > 0}
  <section aria-labelledby="timeline-heading">
    <h2 id="timeline-heading" class="mb-3 text-sm font-semibold text-fg">Activity</h2>

    {#if hasMore}
      <div class="mb-2 pl-10">
        <button type="button" class="btn btn-sm" disabled={loadingMore} onclick={onLoadMore}>Show older</button>
      </div>
    {/if}

    <ol class="flex flex-col">
      {#each items as item, index (item.id)}
        {@const kind = timelineKind(item.kind)}
        {@const comment = commentOf(item)}

        <li class="flex gap-3 py-3 {comment ? 'items-start' : 'items-center'}" data-activity-id={item.id} data-kind={item.kind}>
          <!--
            The badge column holds the line: each row draws its own piece, centred under the badge by layout, from the
            row above to the row below (the first starts and the last stops at its badge). The badge is opaque, so the
            line passes behind it, never through the icon.
          -->
          <span class="relative flex w-7 shrink-0 justify-center self-stretch {comment ? 'items-start pt-1' : 'items-center'}">
            <span
              aria-hidden="true"
              class={[
                // Each piece reaches 2px past its row (py-3), so rows of fractional height never leave a hairline gap.
                'absolute left-1/2 w-0.5 -translate-x-1/2 bg-timeline-line',
                index === 0 ? (comment ? 'top-4' : 'top-1/2') : '-top-3.5',
                index === items.length - 1 ? (comment ? 'h-4' : 'bottom-1/2') : '-bottom-3.5',
              ]}
            ></span>

            <!--
              Like GitHub's timeline: a routine event is a plain grey disc, an event worth noticing (created, failed, done,
              merged…) a disc filled with its colour. Both are opaque and borderless; the line passes behind them.
            -->
            <span
              class={[
                // A ring in the page colour keeps a small gap between the line and the disc, as on GitHub.
                'relative flex size-7 shrink-0 items-center justify-center rounded-full ring-[3px] ring-canvas',
                kind.tone === 'gray' ? 'bg-surface-3 text-fg-2' : `bg-tone text-canvas tone-${kind.tone}`,
              ]}
            >
              <kind.icon size={15} strokeWidth={2.25} class="block" aria-hidden="true" />
            </span>
          </span>

          {#if comment}
            <article class="min-w-0 flex-1 rounded-md border border-line bg-surface-1" aria-label="Comment by {actorLabel(comment.actor)}">
              <header class="flex flex-wrap items-baseline gap-x-1.5 rounded-t-md border-b border-line bg-surface-2 px-3 py-2 text-sm">
                <span class="font-semibold text-fg">{actorLabel(comment.actor)}</span>
                {#if comment.kind === 'pm_note'}<strong class="text-accent">PM note</strong>{/if}
                <span class="text-fg-3">commented</span>
                <span class="text-fg-3" aria-hidden="true">·</span>
                <time class="text-fg-3" datetime={comment.at} title={formatTime(comment.at)}>
                  {formatRelative(comment.at)}
                </time>
              </header>

              <div class="px-3 py-3">
                <Markdown source={comment.body} />
              </div>
            </article>
          {:else}
            <p class="min-w-0 flex-1 text-sm leading-5 break-words text-fg-2">
              <span class="sr-only">{kind.label}: </span>
              <span class="font-semibold text-fg">{actorLabel(item.actor)}</span>
              <span>{item.summary}</span>
              <time class="ml-1 text-xs whitespace-nowrap text-fg-3" datetime={item.at} title={formatTime(item.at)}>
                {formatRelative(item.at)}
              </time>
            </p>
          {/if}
        </li>
      {/each}
    </ol>
  </section>
{/if}
