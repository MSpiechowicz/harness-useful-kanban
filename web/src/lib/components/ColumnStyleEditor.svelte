<script lang="ts">
  import {
    COLUMN_COLORS,
    COLUMN_ICON_NAMES,
    COLUMN_ICONS,
    styleLabel,
    type ColumnColor,
  } from '$lib/columnStyle';
  import { preferences } from '$lib/stores/preferences.svelte';

  import Select, { type SelectOption } from './ui/Select.svelte';

  /** Edits the icon and colour of one board column and saves each change at once through the preferences store. */
  let { columnId }: { columnId: string } = $props();

  const uid = $props.id();
  const iconLabelId = `${uid}-icon-label`;

  const style = $derived(preferences.styleOf(columnId));
  const customised = $derived(Object.hasOwn(preferences.columns, columnId));
  const iconOptions: SelectOption[] = $derived(
    COLUMN_ICON_NAMES.map((name) => ({
      value: name,
      label: styleLabel(name),
      icon: COLUMN_ICONS[name],
      tone: style.color,
    })),
  );

  function setIcon(icon: string): void {
    void preferences.setColumnStyle(columnId, { icon, color: style.color });
  }

  function setColor(color: ColumnColor): void {
    void preferences.setColumnStyle(columnId, { icon: style.icon, color });
  }
</script>

<div class="flex flex-col gap-4">
  <div>
    <span id={iconLabelId} class="label">Icon</span>
    <Select value={style.icon} options={iconOptions} labelledby={iconLabelId} onchange={setIcon} />
  </div>

  <fieldset>
    <legend class="label">Colour</legend>

    <div class="flex flex-wrap gap-1.5">
      {#each COLUMN_COLORS as color (color)}
        <label
          class="tone-{color} relative inline-flex size-7 cursor-pointer items-center justify-center rounded-full ring-tone has-checked:bg-tone-wash has-checked:ring-2 has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-focus"
        >
          <input
            type="radio"
            class="sr-only"
            name="{uid}-color"
            value={color}
            checked={style.color === color}
            onchange={() => setColor(color)}
          />
          <span class="size-3.5 rounded-full bg-tone" aria-hidden="true"></span>
          <span class="sr-only">{styleLabel(color)}</span>
        </label>
      {/each}
    </div>
  </fieldset>

  <div>
    <button type="button" class="btn btn-sm" disabled={!customised} onclick={() => void preferences.setColumnStyle(columnId, null)}>
      Reset to default
    </button>
  </div>

  {#if preferences.error}
    <p role="alert" class="notice-error">{preferences.error}</p>
  {/if}
</div>
