<script lang="ts">
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import X from '@lucide/svelte/icons/x';

  /**
   * A short confirmation that something worked ("Saved.", "Deleted app."): green, with a check, read out politely,
   * and gone by itself after a while or at once with the close button. Errors stay `.notice-error` alerts.
   */
  interface Props {
    message: string;
    /** Called when the notice goes: closed by hand or after `timeout` ms. */
    ondismiss: () => void;
    /** How long it stays, in ms; 0 keeps it until closed. */
    timeout?: number;
  }

  let { message, ondismiss, timeout = 6000 }: Props = $props();

  $effect(() => {
    // Restart the clock whenever the message changes.
    void message;

    if (timeout <= 0) {
      return;
    }

    const timer = setTimeout(ondismiss, timeout);

    return () => clearTimeout(timer);
  });
</script>

<div role="status" class="tone-green flex items-center gap-2.5 rounded-sm border border-tone/30 bg-tone-wash py-1.5 pr-1.5 pl-3 text-sm text-fg">
  <CircleCheck size={16} class="shrink-0 text-tone" aria-hidden="true" />
  <p class="min-w-0 flex-1">{message}</p>
  <button type="button" class="btn btn-ghost btn-icon btn-sm shrink-0" aria-label="Dismiss" onclick={ondismiss}>
    <X size={14} aria-hidden="true" />
  </button>
</div>
