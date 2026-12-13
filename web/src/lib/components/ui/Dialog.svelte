<script lang="ts">
  import { onMount, type Snippet } from 'svelte';

  interface Props {
    /** The heading; it also names the dialog. */
    title: string;
    /** Asks to close: Escape, a click on the scrim. The owner stops rendering the dialog. */
    onClose: () => void;
    /** `xl` is a working dialog (an editor): wide, and its body scrolls when the window is short. */
    size?: 'md' | 'lg' | 'xl';
    children: Snippet;
  }

  let { title, onClose, size = 'md', children }: Props = $props();

  const uid = $props.id();
  const titleId = `${uid}-title`;
  const FOCUSABLE =
    'a[href], button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])';

  let panel: HTMLElement | undefined = $state();

  // Focus goes in when the dialog opens (the element marked `data-autofocus`, else the first control, else the
  // dialog) and back to where it came from when it closes.
  onMount(() => {
    const opener = document.activeElement as HTMLElement | null;
    const target = panel?.querySelector<HTMLElement>('[data-autofocus]') ?? panel?.querySelector<HTMLElement>(FOCUSABLE);

    (target ?? panel)?.focus();

    return () => opener?.focus?.();
  });

  function onKeydown(event: KeyboardEvent): void {
    if (event.key === 'Escape') {
      // Only this dialog closes: not the page behind it.
      event.preventDefault();
      event.stopPropagation();
      onClose();

      return;
    }

    if (event.key === 'Tab') {
      keepTabInside(event);
    }
  }

  function keepTabInside(event: KeyboardEvent): void {
    const controls = panel ? [...panel.querySelectorAll<HTMLElement>(FOCUSABLE)] : [];

    if (controls.length === 0) {
      event.preventDefault();

      return;
    }

    const first = controls[0];
    const last = controls[controls.length - 1];
    const active = document.activeElement;

    if (event.shiftKey && (active === first || active === panel)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && active === last) {
      event.preventDefault();
      first.focus();
    }
  }
</script>

<!-- The scrim closes the dialog on a click of its own; keyboard users have Escape. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div
  class="fixed inset-0 z-20 flex items-start justify-center overflow-y-auto bg-scrim p-gutter pt-[12vh]"
  onclick={(event) => {
    if (event.target === event.currentTarget) {
      onClose();
    }
  }}
>
  <div
    bind:this={panel}
    role="dialog"
    aria-modal="true"
    aria-labelledby={titleId}
    tabindex="-1"
    class={[
      'w-full rounded-lg border border-line bg-surface-1 p-5 shadow-pop',
      size === 'md' && 'max-w-(--dialog-w)',
      size === 'lg' && 'max-w-3xl',
      size === 'xl' && 'flex max-h-[calc(88dvh-var(--gutter))] max-w-4xl flex-col',
    ]}
    onkeydown={onKeydown}
  >
    <h2 id={titleId} class="text-lg">{title}</h2>

    <div class={['mt-4', size === 'xl' && '-mx-1 min-h-0 flex-1 overflow-y-auto px-1']}>
      {@render children()}
    </div>
  </div>
</div>
