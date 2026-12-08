<script lang="ts">
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';

  import { BOARD_COLUMNS } from '$lib/columns';
  import { COLUMN_COLORS, COLUMN_ICON_NAMES, COLUMN_ICONS, styleLabel, type ColumnColor } from '$lib/columnStyle';
  import { preferences } from '$lib/stores/preferences.svelte';

  import ColumnIcon from '../ColumnIcon.svelte';
  import Select, { type SelectOption } from '../ui/Select.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsGroup from './SettingsGroup.svelte';
  import SettingsHeader from './SettingsHeader.svelte';

  const uid = $props.id();

  function iconOptions(color: string): SelectOption[] {
    return COLUMN_ICON_NAMES.map((name) => ({
      value: name,
      label: styleLabel(name),
      icon: COLUMN_ICONS[name],
      tone: color,
    }));
  }

  function setIcon(columnId: string, icon: string): void {
    void preferences.setColumnStyle(columnId, { icon, color: preferences.styleOf(columnId).color });
  }

  function setColor(columnId: string, color: ColumnColor): void {
    void preferences.setColumnStyle(columnId, { icon: preferences.styleOf(columnId).icon, color });
  }

  function reset(columnId: string): void {
    void preferences.setColumnStyle(columnId, null);
  }
</script>

<section aria-labelledby="board-heading" class="flex flex-col gap-6">
  <SettingsHeader id="board-heading" title="Board" description="The icon and colour of each column." />

  {#if preferences.error}
    <p role="alert" class="notice-error">{preferences.error}</p>
  {/if}

  <SettingsGroup title="Columns">
    {#each BOARD_COLUMNS as column (column.id)}
      {@const style = preferences.styleOf(column.id)}

      <SettingRow label={column.label} layout="value">
        {#snippet leading()}
          <ColumnIcon {...style} />
        {/snippet}

        {#snippet children({ id, labelId })}
          <div class="flex flex-wrap items-center gap-3 sm:justify-end">
            <div class="w-44">
              <Select
                {id}
                labelledby={labelId}
                size="sm"
                value={style.icon}
                options={iconOptions(style.color)}
                onchange={(icon) => setIcon(column.id, icon)}
              />
            </div>

            <div role="radiogroup" aria-label="{column.label} colour" class="flex items-center gap-1">
              {#each COLUMN_COLORS as color (color)}
                <label
                  class="tone-{color} relative inline-flex size-6 cursor-pointer items-center justify-center rounded-full ring-tone has-checked:bg-tone-wash has-checked:ring-2 has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-focus"
                >
                  <input
                    type="radio"
                    class="sr-only"
                    name="{uid}-{column.id}-color"
                    value={color}
                    checked={style.color === color}
                    onchange={() => setColor(column.id, color)}
                  />
                  <span class="size-3 rounded-full bg-tone" aria-hidden="true"></span>
                  <span class="sr-only">{styleLabel(color)}</span>
                </label>
              {/each}
            </div>

            <button
              type="button"
              class="btn btn-ghost btn-icon btn-sm"
              aria-label="Reset {column.label} to default"
              disabled={!Object.hasOwn(preferences.columns, column.id)}
              onclick={() => reset(column.id)}
            >
              <RotateCcw size={14} aria-hidden="true" />
            </button>
          </div>
        {/snippet}
      </SettingRow>
    {/each}
  </SettingsGroup>

  <p class="text-xs text-fg-3">Changes save at once. The same editor is in each column's menu on the board.</p>
</section>
