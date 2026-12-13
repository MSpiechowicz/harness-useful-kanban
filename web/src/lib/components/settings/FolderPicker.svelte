<script lang="ts">
  import { onMount } from 'svelte';
  import ArrowUp from '@lucide/svelte/icons/arrow-up';
  import Folder from '@lucide/svelte/icons/folder';
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2';

  import { api } from '$lib/api/client';
  import type { FolderListing } from '$lib/api/types';

  import Dialog from '../ui/Dialog.svelte';

  /**
   * "Choose a folder": walks the folders of the machine the daemon runs on, one level at a time. A browser cannot
   * hand a page an absolute path from a native dialog, so the daemon lists the folders instead.
   */
  interface Props {
    /** The path typed in the field: where to start. Empty, or unreadable, starts at the home folder. */
    start: string;
    /** Called with the folder shown when "Use this folder" is pressed. */
    onSelect: (path: string) => void;
    onClose: () => void;
  }

  let { start, onSelect, onClose }: Props = $props();

  let listing = $state<FolderListing | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);
  /** Only the latest request may show its answer: a slow earlier one is dropped. */
  let latest = 0;

  const currentName = $derived(listing ? (listing.path.split(/[\\/]/).filter(Boolean).pop() ?? listing.path) : '');

  onMount(() => {
    const first = start.trim();

    void open(first === '' ? undefined : first, first !== '');
  });

  async function open(path: string | undefined, fallToHome = false): Promise<void> {
    const mine = ++latest;

    loading = true;
    error = null;

    try {
      const found = await api.listFolders(path);

      if (mine === latest) {
        listing = found;
      }
    } catch (failure) {
      if (mine !== latest) {
        return;
      }

      if (fallToHome) {
        // The typed path is not a readable folder: start at home instead.
        void open(undefined);

        return;
      }

      error = failure instanceof Error ? failure.message : 'Could not read that folder.';
    } finally {
      if (mine === latest) {
        loading = false;
      }
    }
  }
</script>

<Dialog title="Choose a folder" {onClose} size="lg">
  <div class="flex flex-col gap-3">
    <div class="flex items-center gap-2">
      <button
        type="button"
        class="btn btn-sm shrink-0"
        disabled={!listing?.parent || loading}
        onclick={() => listing?.parent && void open(listing.parent)}
      >
        <ArrowUp size={14} aria-hidden="true" />
        Up
      </button>

      <!-- dir="rtl" keeps the end of a long path in view and cuts the front off. -->
      <p class="min-w-0 flex-1 truncate font-mono text-xs text-fg-2" dir="rtl" title={listing?.path} aria-label="Current folder">
        <bdi>{listing?.path ?? '…'}</bdi>
      </p>
    </div>

    {#if error}
      <p role="alert" class="notice-error">{error}</p>
    {/if}

    <div class="max-h-[22rem] min-h-24 overflow-y-auto rounded-md border border-line bg-surface-2" aria-busy={loading}>
      {#if listing === null}
        <p class="px-4 py-3 text-sm text-fg-3">{loading ? 'Loading…' : 'Nothing to show.'}</p>
      {:else}
        <ul class="divide-y divide-line {loading ? 'opacity-60' : ''}">
          {#each listing.entries as entry (entry.path)}
            {@const Icon = entry.git ? FolderGit2 : Folder}

            <li>
              <button
                type="button"
                class="flex w-full min-w-0 items-center gap-2.5 px-3 py-2 text-left text-sm hover:bg-hover {entry.git ? 'bg-accent-wash' : ''}"
                onclick={() => void open(entry.path)}
              >
                <Icon size={16} class="shrink-0 {entry.git ? 'text-accent-text' : 'text-fg-3'}" aria-hidden="true" />
                <span class="min-w-0 flex-1 truncate text-fg">{entry.name}</span>
                {#if entry.git}
                  <span class="shrink-0 text-xs text-fg-3">git</span>
                {/if}
              </button>
            </li>
          {:else}
            <li class="px-4 py-3 text-sm text-fg-3">No sub-folders</li>
          {/each}
        </ul>

        {#if listing.truncated}
          <p class="border-t border-line px-4 py-2 text-xs text-fg-3">Only the first folders are listed; type the path to go further.</p>
        {/if}
      {/if}
    </div>

    <div class="flex items-center justify-end gap-2">
      <button type="button" class="btn" onclick={onClose}>Cancel</button>
      <button
        type="button"
        class="btn btn-primary"
        disabled={listing === null || loading}
        onclick={() => listing && onSelect(listing.path)}
      >
        {listing?.git ? `Use ${currentName}` : 'Use this folder'}
      </button>
    </div>
  </div>
</Dialog>
