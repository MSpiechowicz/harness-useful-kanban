<script lang="ts">
  import { BOARD_VIEWS, type BoardView } from '$lib/api/types';
  import { preferences } from '$lib/stores/preferences.svelte';

  const LABELS: Record<BoardView, string> = { classic: 'Classic', reactor: 'Reactor' };

  let group: HTMLElement | undefined = $state();

  function choose(view: BoardView): void {
    void preferences.setBoardView(view);
  }

  // A radiogroup: arrows move the choice (and the focus), only the checked radio is in the tab order.
  function onKeydown(event: KeyboardEvent): void {
    const step = event.key === 'ArrowRight' || event.key === 'ArrowDown' ? 1 : event.key === 'ArrowLeft' || event.key === 'ArrowUp' ? -1 : 0;

    if (step === 0) {
      return;
    }

    event.preventDefault();

    const next = BOARD_VIEWS[(BOARD_VIEWS.indexOf(preferences.boardView) + step + BOARD_VIEWS.length) % BOARD_VIEWS.length];

    choose(next);
    queueMicrotask(() => group?.querySelector<HTMLElement>(`[data-view="${next}"]`)?.focus());
  }
</script>

<div bind:this={group} role="radiogroup" aria-label="Board view" class="inline-flex shrink-0 rounded-md border border-line-strong p-0.5">
  {#each BOARD_VIEWS as view (view)}
    <button
      type="button"
      role="radio"
      aria-checked={preferences.boardView === view}
      tabindex={preferences.boardView === view ? 0 : -1}
      data-view={view}
      class="h-control-sm rounded-sm px-3 text-sm font-medium {preferences.boardView === view ? 'bg-accent-wash text-accent-text' : 'text-fg-2 hover:bg-hover hover:text-fg'}"
      onclick={() => choose(view)}
      onkeydown={onKeydown}
    >
      {LABELS[view]}
    </button>
  {/each}
</div>
