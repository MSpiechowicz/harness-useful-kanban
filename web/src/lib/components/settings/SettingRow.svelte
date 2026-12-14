<script lang="ts" module>
  /** What a row hands its control: the id to put on it (the label points at it) and the id of the label. */
  export interface RowControl {
    id: string;
    labelId: string;
  }
</script>

<script lang="ts">
  import type { Snippet } from 'svelte';

  /**
   * One setting: the label and a muted description at the left, the control or value at the right. On a narrow
   * screen the control drops under the label.
   *
   * - `inline` (default) gives the control a fixed width, for fields and selects.
   * - `value` lets the control take the rest of the row, right-aligned, for paths and other read-only values.
   * - `check` puts a checkbox at the right end of the title line, with the description below.
   * - `stacked` puts the control under the label at full width, for text areas.
   */
  let {
    label,
    description,
    layout = 'inline',
    control = true,
    leading,
    children,
  }: {
    label: string;
    description?: string;
    layout?: 'inline' | 'value' | 'stacked' | 'check';
    /** False when the right side is a plain value: the label then does not point at a control. */
    control?: boolean;
    /** An icon before the label. */
    leading?: Snippet;
    children: Snippet<[RowControl]>;
  } = $props();

  const uid = $props.id();
  const controlId = `${uid}-control`;
  const labelId = `${uid}-label`;
</script>

{#if layout === 'check'}
  <div class="flex flex-col gap-0.5 px-4 py-3">
    <div class="flex items-center justify-between gap-6">
      <label id={labelId} for={controlId} class="min-w-0 flex-1 cursor-pointer text-sm font-medium text-fg">{label}</label>
      {@render children({ id: controlId, labelId })}
    </div>
    {#if description}
      <p class="text-xs text-fg-3">{description}</p>
    {/if}
  </div>
{:else}
<div
  class={[
    'flex flex-col gap-2 px-4 py-3',
    layout !== 'stacked' && 'sm:flex-row sm:items-center sm:justify-between sm:gap-6',
  ]}
>
  <div class="flex min-w-0 items-center gap-2.5 {layout === 'value' ? 'sm:w-52 sm:shrink-0' : ''}">
    {#if leading}
      {@render leading()}
    {/if}

    <div class="min-w-0">
      {#if control}
        <label id={labelId} for={controlId} class="block text-sm font-medium text-fg">{label}</label>
      {:else}
        <span id={labelId} class="block text-sm font-medium text-fg">{label}</span>
      {/if}

      {#if description}
        <!-- A value row keeps its description to one line, so the rows of a group are the same height. -->
        <p class="mt-0.5 text-xs text-fg-3 {layout === 'value' ? 'sm:truncate sm:leading-4' : ''}" title={layout === 'value' ? description : undefined}>
          {description}
        </p>
      {/if}
    </div>
  </div>

  <div
    class={[
      'min-w-0',
      layout === 'inline' && 'sm:w-72 sm:shrink-0',
      layout === 'value' && 'sm:flex sm:flex-1 sm:justify-end',
    ]}
  >
    {@render children({ id: controlId, labelId })}
  </div>
</div>
{/if}
