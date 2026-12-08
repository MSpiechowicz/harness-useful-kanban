<script lang="ts">
  import { columnIcon, isColumnColor } from '$lib/columnStyle';

  interface Props {
    /** A name from the icon allowlist (`COLUMN_ICONS`); the plain circle for anything else. */
    icon: string;
    /** A name from the colour allowlist (`COLUMN_COLORS`); gray for anything else. */
    color: string;
    size?: number;
    /** Gives the icon a name for screen readers; without it the icon is decorative. */
    label?: string;
    class?: string;
  }

  let { icon, color, size = 16, label, class: className }: Props = $props();

  const Icon = $derived(columnIcon(icon));
  const tone = $derived(isColumnColor(color) ? color : 'gray');
</script>

<span
  class={['inline-flex shrink-0', `tone-${tone}`, className]}
  role={label ? 'img' : undefined}
  aria-label={label}
  aria-hidden={label ? undefined : 'true'}
  data-icon={icon}
  data-color={color}
>
  <Icon {size} aria-hidden="true" />
</span>
