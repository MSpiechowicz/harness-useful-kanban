<script lang="ts">
  import type { JobState } from '$lib/api/types';

  let { state }: { state: JobState } = $props();

  // The dot only backs up the text next to it: filled means moving or finished, a ring means waiting or stopped.
  const looks: Record<JobState, string> = {
    queued: 'border border-fg-3',
    running: 'bg-accent',
    parked: 'border border-accent',
    done: 'bg-fg-3',
    failed: 'bg-danger',
    cancelled: 'border border-dashed border-fg-3',
  };
</script>

<span class="inline-block size-2 shrink-0 rounded-full {looks[state]}" aria-hidden="true"></span>
