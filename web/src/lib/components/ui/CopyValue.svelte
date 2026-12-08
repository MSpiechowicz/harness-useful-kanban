<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import Copy from '@lucide/svelte/icons/copy';

  /** A value in mono type with a button that copies it to the clipboard and says so. */
  let { value, label, class: className }: { value: string; label: string; class?: string } = $props();

  const CONFIRM_MS = 1800;

  let status = $state('');
  let timer: ReturnType<typeof setTimeout> | undefined;

  $effect(() => () => clearTimeout(timer));

  async function copy(): Promise<void> {
    clearTimeout(timer);

    try {
      await navigator.clipboard.writeText(value);
      status = 'Copied';
    } catch {
      status = 'Could not copy';
    }

    timer = setTimeout(() => (status = ''), CONFIRM_MS);
  }
</script>

<span class={['inline-flex min-w-0 max-w-full items-center gap-1', className]}>
  <!-- One line: a long value is cut at its start, so a path keeps its file name; the full value is in the title. -->
  <code dir="rtl" class="min-w-0 truncate text-left font-mono text-sm text-fg" title={value}><bdi>{value}</bdi></code>

  <button type="button" class="btn btn-ghost btn-icon btn-sm shrink-0" aria-label="Copy {label}" onclick={() => void copy()}>
    {#if status === 'Copied'}
      <Check size={14} aria-hidden="true" />
    {:else}
      <Copy size={14} aria-hidden="true" />
    {/if}
  </button>

  <span role="status" class="text-xs text-fg-3 empty:hidden">{#if status}{status}{/if}</span>
</span>
