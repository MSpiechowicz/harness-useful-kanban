<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import GitBranch from '@lucide/svelte/icons/git-branch';
  import GitPullRequest from '@lucide/svelte/icons/git-pull-request';
  import Search from '@lucide/svelte/icons/search';
  import { tick } from 'svelte';

  import type { ProjectInfo } from '$lib/api/types';
  import { placePopover, watchDismiss } from './popover';

  /**
   * Which project is chosen: a button with the current one, opening a search field over the list. Typing
   * filters by name, slug and folder (every word must match); arrows move, Enter picks, Escape closes.
   */
  interface Props {
    projects: ProjectInfo[];
    /** The chosen project; `null` when none is. */
    value: number | null;
    onchange: (id: number) => void;
    /** Why another project cannot be picked right now (unsaved changes), or nothing when it can. */
    lockedReason?: string;
    /** What the button shows while no project is chosen. */
    placeholder?: string;
    /** The name of the picker: the button reads "<label>: <project>" to assistive technology. */
    label?: string;
    /** The id of the button, so a `<label for>` can point at it. */
    id?: string;
  }

  let { projects, value, onchange, lockedReason, placeholder = 'Choose a project', label = 'Project', id }: Props = $props();

  const FORGE_NAMES: Record<string, string> = { plain: 'Plain git', github: 'GitHub', gitlab: 'GitLab', gitea: 'Gitea' };

  const uid = $props.id();
  const listId = `${uid}-list`;

  let open = $state(false);
  let query = $state('');
  let active = $state(0);
  let popupStyle = $state('');
  let root: HTMLElement | undefined = $state();
  let trigger: HTMLButtonElement | undefined = $state();
  let input: HTMLInputElement | undefined = $state();

  const current = $derived(projects.find((item) => item.id === value));

  const matches = $derived.by(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);

    return words.length === 0
      ? projects
      : projects.filter((item) => {
          const text = `${item.name} ${item.slug ?? ''} ${item.repo ?? ''}`.toLowerCase();

          return words.every((word) => text.includes(word));
        });
  });

  $effect(() => {
    if (!open || !root) {
      return;
    }

    return watchDismiss(root, close);
  });

  $effect(() => {
    if (open) {
      document.getElementById(optionId(active))?.scrollIntoView?.({ block: 'nearest' });
    }
  });

  function optionId(index: number): string {
    return `${uid}-option-${index}`;
  }

  function summaryOf(item: ProjectInfo): string {
    return item.slug || item.repo || 'No local folder';
  }

  async function show(): Promise<void> {
    if (open || !trigger || lockedReason) {
      return;
    }

    query = '';
    active = Math.max(0, projects.findIndex((item) => item.id === value));
    popupStyle = placePopover(trigger, { maxHeight: 440, minRoom: 240 });
    open = true;
    await tick();
    input?.focus();
  }

  function close(): void {
    open = false;
  }

  function pick(item: ProjectInfo | undefined): void {
    if (!item) {
      return;
    }

    close();
    trigger?.focus();

    if (item.id !== value) {
      onchange(item.id);
    }
  }

  function onSearchKey(event: KeyboardEvent): void {
    switch (event.key) {
      case 'ArrowDown':
        event.preventDefault();
        active = Math.min(active + 1, matches.length - 1);
        break;
      case 'ArrowUp':
        event.preventDefault();
        active = Math.max(active - 1, 0);
        break;
      case 'Home':
        if (event.ctrlKey) {
          event.preventDefault();
          active = 0;
        }
        break;
      case 'End':
        if (event.ctrlKey) {
          event.preventDefault();
          active = Math.max(0, matches.length - 1);
        }
        break;
      case 'Enter':
        event.preventDefault();
        pick(matches[active]);
        break;
      case 'Escape':
        event.preventDefault();
        close();
        trigger?.focus();
        break;
      case 'Tab':
        close();
        break;
    }
  }

  function onTriggerKey(event: KeyboardEvent): void {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      void show();
    }
  }
</script>

<div bind:this={root} class="relative min-w-0">
  <button
    bind:this={trigger}
    type="button"
    class="field field-trigger h-auto py-2"
    {id}
    aria-label="{label}: {current?.name ?? 'none'}"
    aria-haspopup="dialog"
    aria-expanded={open}
    disabled={Boolean(lockedReason)}
    title={lockedReason}
    onclick={() => (open ? close() : void show())}
    onkeydown={onTriggerKey}
  >
    {#if current}
      {@const Icon = current.forge === 'plain' ? GitBranch : GitPullRequest}
      <span class="min-w-0 flex-1">
        <span class="block truncate text-sm font-semibold text-fg">{current.name}</span>
        <span class="mt-0.5 block truncate font-mono text-xs text-fg-3">{summaryOf(current)}</span>
      </span>
      <span class="flex shrink-0 items-center gap-1.5 text-xs text-fg-3">
        <Icon size={14} aria-hidden="true" />
        {FORGE_NAMES[current.forge] ?? current.forge}
      </span>
    {:else}
      <span class="flex-1 text-sm text-fg-3">{placeholder}</span>
    {/if}
    <ChevronDown class="trigger-chevron" size={16} aria-hidden="true" />
  </button>

  {#if open}
    <div class="popover flex flex-col overflow-hidden p-0" style={popupStyle} role="dialog" aria-label="Choose a project">
      <div class="relative border-b border-line p-1.5">
        <Search size={14} class="pointer-events-none absolute top-1/2 left-4 -translate-y-1/2 text-fg-3" aria-hidden="true" />
        <input
          bind:this={input}
          bind:value={query}
          class="field h-control-sm pl-8 text-sm"
          type="search"
          role="combobox"
          aria-label="Search projects"
          aria-controls={listId}
          aria-expanded="true"
          aria-autocomplete="list"
          aria-activedescendant={matches.length > 0 ? optionId(active) : undefined}
          placeholder="Search {projects.length} projects…"
          autocomplete="off"
          spellcheck="false"
          oninput={() => (active = 0)}
          onkeydown={onSearchKey}
        />
      </div>

      <ul id={listId} role="listbox" aria-label="Projects" class="listbox min-h-0 flex-1 overflow-y-auto py-1 pr-1.5 pl-1 [scrollbar-gutter:stable]">
        {#each matches as item, index (item.id)}
          {@const Icon = item.forge === 'plain' ? GitBranch : GitPullRequest}
          <li
            id={optionId(index)}
            role="option"
            aria-selected={item.id === value}
            class="option cursor-pointer items-center"
            data-active={index === active ? '' : undefined}
            onpointermove={() => (active = index)}
            onclick={() => pick(item)}
            onkeydown={() => {}}
          >
            <span class="flex w-4 shrink-0">
              {#if item.id === value}<Check size={14} class="text-accent" aria-hidden="true" />{/if}
            </span>
            <span class="min-w-0 flex-1">
              <span class="block truncate {item.id === value ? 'font-semibold' : ''}">{item.name}</span>
              <span class="block truncate font-mono text-xs text-fg-3">{summaryOf(item)}</span>
            </span>
            <span class="flex shrink-0 items-center gap-1.5 text-xs text-fg-3">
              <Icon size={14} aria-hidden="true" />
              {FORGE_NAMES[item.forge] ?? item.forge}
              {#if item.clone}<span>· cloned by runner</span>{/if}
            </span>
          </li>
        {:else}
          <li class="px-2.5 py-2 text-sm text-fg-3">No project matches “{query}”.</li>
        {/each}
      </ul>
    </div>
  {/if}
</div>
