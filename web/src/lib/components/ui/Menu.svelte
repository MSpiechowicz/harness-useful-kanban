<script lang="ts" module>
  import type { IconComponent } from '$lib/columnStyle';

  export interface MenuItem {
    label: string;
    icon?: IconComponent;
    onselect: () => void;
    disabled?: boolean;
    /** Draws the item in the danger colour. */
    danger?: boolean;
    /** Puts a hairline above the item. */
    separatorBefore?: boolean;
  }
</script>

<script lang="ts">
  import Ellipsis from '@lucide/svelte/icons/ellipsis';

  import { placePopover, watchDismiss } from './popover';

  interface Props {
    items: MenuItem[];
    /** The name of the "…" button, for example "Backlog options". */
    label: string;
    /** Which edge of the button the menu lines up with. */
    align?: 'start' | 'end';
    class?: string;
  }

  let { items, label, align = 'end', class: className }: Props = $props();

  const uid = $props.id();
  const menuId = `${uid}-menu`;

  let open = $state(false);
  let focusAt: 'first' | 'last' = $state('first');
  let popupStyle = $state('');
  let root: HTMLElement | undefined = $state();
  let trigger: HTMLButtonElement | undefined = $state();
  let menu: HTMLElement | undefined = $state();

  $effect(() => {
    if (!open || !root) {
      return;
    }

    return watchDismiss(root, close);
  });

  // The menu takes focus when it opens, on the first or the last item.
  $effect(() => {
    if (!open || !menu) {
      return;
    }

    const entries = menuItems();

    (focusAt === 'last' ? entries.at(-1) : entries[0])?.focus();
  });

  function menuItems(): HTMLElement[] {
    return menu ? [...menu.querySelectorAll<HTMLElement>('[role="menuitem"]')] : [];
  }

  function openMenu(at: 'first' | 'last'): void {
    if (open || !trigger) {
      return;
    }

    popupStyle = placePopover(trigger, { align, minWidth: 176, minRoom: 120 });
    focusAt = at;
    open = true;
  }

  function close(): void {
    open = false;
  }

  function closeAndRefocus(): void {
    close();
    trigger?.focus();
  }

  function select(item: MenuItem): void {
    if (item.disabled) {
      return;
    }

    // Refocus first: an item that opens a dialog hands focus on from the button, and gets it back from there.
    closeAndRefocus();
    item.onselect();
  }

  function move(direction: 1 | -1 | 'first' | 'last'): void {
    const entries = menuItems();

    if (entries.length === 0) {
      return;
    }

    const current = entries.indexOf(document.activeElement as HTMLElement);

    if (direction === 'first') {
      entries[0].focus();
    } else if (direction === 'last') {
      entries[entries.length - 1].focus();
    } else {
      entries[(current + direction + entries.length) % entries.length].focus();
    }
  }

  // One handler for the button and the menu. Whatever the menu handles stays out of the page: the board's arrow
  // keys, a dialog's or the page's Escape.
  function onKeydown(event: KeyboardEvent): void {
    if (event.ctrlKey || event.metaKey || event.altKey) {
      return;
    }

    if (!open) {
      if (event.target === trigger && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
        event.preventDefault();
        event.stopPropagation();
        openMenu(event.key === 'ArrowUp' ? 'last' : 'first');
      }

      return;
    }

    switch (event.key) {
      case 'ArrowDown':
        move(1);
        break;
      case 'ArrowUp':
        move(-1);
        break;
      case 'Home':
        move('first');
        break;
      case 'End':
        move('last');
        break;
      case 'Escape':
        closeAndRefocus();
        break;
      case 'Tab':
        // Tab carries on from the button.
        closeAndRefocus();

        return;
      default:
        return;
    }

    event.preventDefault();
    event.stopPropagation();
  }
</script>

<!-- The key handler sits on the wrapper and serves the button and the menu inside it. -->
<div bind:this={root} role="presentation" class={['relative inline-flex', className]} onkeydown={onKeydown}>
  <button
    bind:this={trigger}
    type="button"
    class="btn btn-ghost btn-icon btn-sm"
    aria-label={label}
    aria-haspopup="menu"
    aria-expanded={open}
    aria-controls={open ? menuId : undefined}
    onclick={() => (open ? close() : openMenu('first'))}
  >
    <Ellipsis size={16} aria-hidden="true" />
  </button>

  {#if open}
    <div bind:this={menu} id={menuId} role="menu" aria-label={label} class="popover menu" style={popupStyle}>
      {#each items as item, index (index)}
        {#if item.separatorBefore && index > 0}
          <div role="separator" class="menu-separator"></div>
        {/if}
        <button
          type="button"
          role="menuitem"
          tabindex="-1"
          class={['menuitem', item.danger && 'menuitem-danger']}
          aria-disabled={item.disabled ? 'true' : undefined}
          onclick={() => select(item)}
        >
          {#if item.icon}
            <item.icon size={16} aria-hidden="true" />
          {/if}
          <span class="min-w-0 flex-1 truncate">{item.label}</span>
        </button>
      {/each}
    </div>
  {/if}
</div>
