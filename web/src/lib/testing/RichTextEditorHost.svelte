<script lang="ts">
  import type { ComponentProps } from 'svelte';

  import RichTextEditor from '$lib/components/ui/RichTextEditor.svelte';

  /** Test host: the editor with its bound Markdown written out, so a test sees what a form would send. */
  let { value = $bindable(''), ...rest }: ComponentProps<typeof RichTextEditor> = $props();
</script>

<RichTextEditor bind:value {...rest} />
<pre aria-label="Markdown">{value}</pre>
