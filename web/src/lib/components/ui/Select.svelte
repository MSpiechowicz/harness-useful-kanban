<script lang="ts" module>
  import type { IconComponent } from '$lib/columnStyle';

  export interface SelectOption {
    value: string;
    label: string;
    /** A second, muted line under the label. */
    description?: string;
    icon?: IconComponent;
    /** One of the tone names (`gray`, `blue`, ...): colours the icon. */
    tone?: string;
    disabled?: boolean;
  }
</script>

<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';

  import { keepFocus, placePopover, watchDismiss } from './popover';

  interface Props {
    /** The chosen option's value; `''` (or any value no option has) shows the placeholder. */
    value?: string;
    options: SelectOption[];
    /** The id of the trigger, so a `<label for>` can name it. */
    id?: string;
    /** The id of an element that names the select. */
    labelledby?: string;
    /** A name for the select when there is no visible label. */
    label?: string;
    placeholder?: string;
    disabled?: boolean;
    size?: 'md' | 'sm';
    /** Which edge of the trigger the list lines up with. */
    align?: 'start' | 'end';
    /** Called with the new value when the user picks a different option. */
    onchange?: (value: string) => void;
    class?: string;
  }

  let {
    value = $bindable(''),
    options,
    id,
    labelledby,
    label,
    placeholder = 'Select…',
    disabled = false,
    size = 'md',
    align = 'start',
    onchange,
    class: className,
  }: Props = $props();

  const uid = $props.id();
  const listId = `${uid}-list`;
  const TYPEAHEAD_RESET_MS = 600;

  let open = $state(false);
  let activeIndex = $state(-1);
  let popupStyle = $state('');
  let root: HTMLElement | undefined = $state();
  let trigger: HTMLButtonElement | undefined = $state();
  let typed = '';
  let typedTimer: ReturnType<typeof setTimeout> | undefined;

  const selected = $derived(options.find((option) => option.value === value));

  $effect(() => {
    if (!open || !root) {
      return;
    }

    return watchDismiss(root, close);
  });

  $effect(() => {
    if (open && activeIndex >= 0) {
      document.getElementById(optionId(activeIndex))?.scrollIntoView?.({ block: 'nearest' });
    }
  });

  function optionId(index: number): string {
    return `${uid}-option-${index}`;
  }

  function enabled(index: number): boolean {
    return index >= 0 && index < options.length && !options[index].disabled;
  }

  function firstEnabled(): number {
    return options.findIndex((option) => !option.disabled);
  }

  function lastEnabled(): number {
    for (let index = options.length - 1; index >= 0; index -= 1) {
      if (!options[index].disabled) {
        return index;
      }
    }

    return -1;
  }

  /** The nearest enabled option after (or before) `from`; `from` itself when there is none. */
  function neighbour(from: number, direction: 1 | -1): number {
    for (let index = from + direction; index >= 0 && index < options.length; index += direction) {
      if (enabled(index)) {
        return index;
      }
    }

    return from;
  }

  function openList(at: 'selected' | 'first' | 'last' | number): void {
    if (disabled || open || !trigger) {
      return;
    }

    const chosen = options.findIndex((option) => option.value === value);

    popupStyle = placePopover(trigger, { align });
    open = true;

    if (typeof at === 'number') {
      activeIndex = at;
    } else if (at === 'selected' && enabled(chosen)) {
      activeIndex = chosen;
    } else {
      activeIndex = at === 'last' ? lastEnabled() : firstEnabled();
    }
  }

  function close(): void {
    open = false;
    activeIndex = -1;
  }

  function choose(index: number): void {
    if (!enabled(index)) {
      return;
    }

    const next = options[index].value;
    const changed = next !== value;

    value = next;
    close();

    if (changed) {
      onchange?.(next);
    }
  }

  /** The next enabled option whose label starts with what was typed, or -1. */
  function match(text: string): number {
    const needle = text.toLowerCase();
    // One letter, or the same letter again and again, steps through the options that start with it.
    const cycling = [...needle].every((char) => char === needle[0]);
    const from = open ? activeIndex : options.findIndex((option) => option.value === value);
    const query = cycling ? needle[0] : needle;
    const start = cycling ? from + 1 : Math.max(from, 0);

    for (let step = 0; step < options.length; step += 1) {
      const index = (start + step) % options.length;

      if (enabled(index) && options[index].label.toLowerCase().startsWith(query)) {
        return index;
      }
    }

    return -1;
  }

  function typeahead(char: string): void {
    clearTimeout(typedTimer);
    typed += char;
    typedTimer = setTimeout(() => (typed = ''), TYPEAHEAD_RESET_MS);

    const index = match(typed);

    if (index < 0) {
      return;
    }

    if (open) {
      activeIndex = index;
    } else {
      openList(index);
    }
  }

  function onKeydown(event: KeyboardEvent): void {
    if (disabled || event.ctrlKey || event.metaKey) {
      return;
    }

    const isChar = event.key.length === 1 && !event.altKey;
    const typing = typed !== '' && event.key === ' ';

    if (isChar && (event.key !== ' ' || typing)) {
      event.preventDefault();
      typeahead(event.key);

      return;
    }

    if (open) {
      onKeydownOpen(event);
    } else {
      onKeydownClosed(event);
    }
  }

  function onKeydownClosed(event: KeyboardEvent): void {
    switch (event.key) {
      case 'Enter':
      case ' ':
      case 'ArrowDown':
        event.preventDefault();
        openList('selected');
        break;
      case 'ArrowUp':
        event.preventDefault();
        openList(enabled(options.findIndex((option) => option.value === value)) ? 'selected' : 'last');
        break;
      case 'Home':
        event.preventDefault();
        openList('first');
        break;
      case 'End':
        event.preventDefault();
        openList('last');
        break;
    }
  }

  function onKeydownOpen(event: KeyboardEvent): void {
    switch (event.key) {
      case 'ArrowDown':
        event.preventDefault();
        activeIndex = neighbour(activeIndex, 1);
        break;
      case 'ArrowUp':
        event.preventDefault();
        activeIndex = neighbour(activeIndex, -1);
        break;
      case 'Home':
        event.preventDefault();
        activeIndex = firstEnabled();
        break;
      case 'End':
        event.preventDefault();
        activeIndex = lastEnabled();
        break;
      case 'Enter':
      case ' ':
        event.preventDefault();
        choose(activeIndex);
        break;
      case 'Escape':
        // The page and a dialog around the select also close on Escape: this one is only for the list.
        event.preventDefault();
        event.stopPropagation();
        close();
        break;
      case 'Tab':
        close();
        break;
    }
  }

  // Firefox clicks a button on the key-up of Space even when the key-down was handled.
  function onKeyup(event: KeyboardEvent): void {
    if (event.key === ' ') {
      event.preventDefault();
    }
  }

  function onClick(): void {
    if (open) {
      close();
    } else {
      openList('selected');
    }
  }
</script>

<div bind:this={root} class={['relative min-w-0', className]}>
  <button
    bind:this={trigger}
    type="button"
    {id}
    class={['field field-trigger', size === 'sm' && 'field-sm']}
    role="combobox"
    aria-haspopup="listbox"
    aria-expanded={open}
    aria-controls={open ? listId : undefined}
    aria-labelledby={labelledby}
    aria-label={labelledby ? undefined : label}
    aria-activedescendant={open && activeIndex >= 0 ? optionId(activeIndex) : undefined}
    {disabled}
    onclick={onClick}
    onkeydown={onKeydown}
    onkeyup={onKeyup}
    onblur={close}
  >
    {#if selected?.icon}
      <span class={['flex shrink-0', selected.tone && `tone-${selected.tone}`]}>
        <selected.icon size={16} aria-hidden="true" />
      </span>
    {/if}
    <span class={['trigger-label', !selected && 'text-fg-3']}>{selected ? selected.label : placeholder}</span>
    <ChevronDown class="trigger-chevron" size={16} aria-hidden="true" />
  </button>

  {#if open}
    <ul
      id={listId}
      role="listbox"
      class="popover listbox"
      style={popupStyle}
      aria-labelledby={labelledby}
      aria-label={labelledby ? undefined : label}
      use:keepFocus
    >
      {#each options as option, index (option.value)}
        <!-- Focus stays on the combobox (aria-activedescendant), so the options take pointer clicks only. -->
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <li
          id={optionId(index)}
          role="option"
          tabindex="-1"
          class="option"
          aria-selected={option.value === value}
          aria-disabled={option.disabled ? 'true' : undefined}
          aria-labelledby="{optionId(index)}-label"
          aria-describedby={option.description ? `${optionId(index)}-description` : undefined}
          data-active={index === activeIndex ? '' : undefined}
          onclick={() => choose(index)}
          onpointermove={() => {
            if (enabled(index) && index !== activeIndex) {
              activeIndex = index;
            }
          }}
        >
          {#if option.icon}
            <span class={['option-icon', option.tone && `tone-${option.tone}`]}>
              <option.icon size={16} aria-hidden="true" />
            </span>
          {/if}
          <span class="min-w-0 flex-1">
            <span id="{optionId(index)}-label" class="block truncate">{option.label}</span>
            {#if option.description}
              <span id="{optionId(index)}-description" class="block text-xs text-fg-3">{option.description}</span>
            {/if}
          </span>
          <span class="option-check">
            {#if option.value === value}
              <Check size={16} aria-hidden="true" />
            {/if}
          </span>
        </li>
      {/each}
    </ul>
  {/if}
</div>
