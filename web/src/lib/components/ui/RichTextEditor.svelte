<script lang="ts">
  import { Editor } from '@tiptap/core';
  import { Markdown } from '@tiptap/markdown';
  import Image from '@tiptap/extension-image';
  import Placeholder from '@tiptap/extension-placeholder';
  import StarterKit from '@tiptap/starter-kit';
  import Bold from '@lucide/svelte/icons/bold';
  import Check from '@lucide/svelte/icons/check';
  import Code from '@lucide/svelte/icons/code';
  import Heading2 from '@lucide/svelte/icons/heading-2';
  import Heading3 from '@lucide/svelte/icons/heading-3';
  import ImagePlus from '@lucide/svelte/icons/image-plus';
  import Italic from '@lucide/svelte/icons/italic';
  import LinkIcon from '@lucide/svelte/icons/link';
  import List from '@lucide/svelte/icons/list';
  import ListOrdered from '@lucide/svelte/icons/list-ordered';
  import LoaderCircle from '@lucide/svelte/icons/loader-circle';
  import Quote from '@lucide/svelte/icons/quote';
  import Redo2 from '@lucide/svelte/icons/redo-2';
  import SquareCode from '@lucide/svelte/icons/square-code';
  import Strikethrough from '@lucide/svelte/icons/strikethrough';
  import Undo2 from '@lucide/svelte/icons/undo-2';
  import Unlink from '@lucide/svelte/icons/unlink';
  import X from '@lucide/svelte/icons/x';
  import { onMount } from 'svelte';

  import { api } from '$lib/api/client';
  import type { IconComponent } from '$lib/columnStyle';
  import { safeHref } from '$lib/markdown';

  /**
   * A WYSIWYG editor that reads and writes Markdown (what the board's `Markdown` renders). Images are uploaded to
   * the daemon (`POST /api/attachments`) when they are pasted, dropped or picked, and sit in the text as
   * `![name](/api/attachments/<id>)`.
   */
  interface Props {
    /** The text as Markdown. */
    value?: string;
    placeholder?: string;
    /** The id of the editable area, so a `<label for>` can name it. */
    id?: string;
    /** The id of an element that names the editor. */
    labelledby?: string;
    /** The least height of the writing area, as a CSS length. */
    minHeight?: string;
    /** True while an image is on its way to the daemon. */
    uploading?: boolean;
  }

  let { value = $bindable(''), placeholder = '', id, labelledby, minHeight = '12rem', uploading = $bindable(false) }: Props = $props();

  const MAX_IMAGE_BYTES = 10 * 1024 * 1024;
  const MOD = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘' : 'Ctrl';

  interface Tool {
    name: string;
    label: string;
    shortcut?: string;
    icon: IconComponent;
    run: () => void;
    /** An action, not a switch: it has no on or off state. */
    momentary?: boolean;
    active?: () => boolean;
    disabled?: () => boolean;
  }

  let element: HTMLDivElement | undefined = $state();
  let fileInput: HTMLInputElement | undefined = $state();
  let linkInput: HTMLInputElement | undefined = $state();
  let toolbar: HTMLDivElement | undefined = $state();
  let editor: Editor | undefined = $state.raw();
  /** Bumped on every change of the document or selection, so the toolbar re-reads what is active. */
  let revision = $state(0);
  let pending = $state(0);
  let error: string | null = $state(null);
  let linkOpen = $state(false);
  let linkText = $state('');
  let linkError: string | null = $state(null);
  /** The toolbar button that takes Tab (the others are reached with the arrow keys). */
  let stop = $state(0);

  function chain() {
    return editor!.chain().focus();
  }

  const groups: Tool[][] = [
    [
      { name: 'bold', label: 'Bold', shortcut: `${MOD}+B`, icon: Bold, run: () => chain().toggleBold().run() },
      { name: 'italic', label: 'Italic', shortcut: `${MOD}+I`, icon: Italic, run: () => chain().toggleItalic().run() },
      { name: 'strike', label: 'Strikethrough', shortcut: `${MOD}+Shift+S`, icon: Strikethrough, run: () => chain().toggleStrike().run() },
      { name: 'code', label: 'Inline code', shortcut: `${MOD}+E`, icon: Code, run: () => chain().toggleCode().run() },
    ],
    [
      { name: 'heading', label: 'Heading 2', icon: Heading2, run: () => chain().toggleHeading({ level: 2 }).run(), active: () => editor?.isActive('heading', { level: 2 }) === true },
      { name: 'heading', label: 'Heading 3', icon: Heading3, run: () => chain().toggleHeading({ level: 3 }).run(), active: () => editor?.isActive('heading', { level: 3 }) === true },
    ],
    [
      { name: 'bulletList', label: 'Bulleted list', shortcut: `${MOD}+Shift+8`, icon: List, run: () => chain().toggleBulletList().run() },
      { name: 'orderedList', label: 'Numbered list', shortcut: `${MOD}+Shift+7`, icon: ListOrdered, run: () => chain().toggleOrderedList().run() },
      { name: 'blockquote', label: 'Quote', shortcut: `${MOD}+Shift+B`, icon: Quote, run: () => chain().toggleBlockquote().run() },
      { name: 'codeBlock', label: 'Code block', shortcut: `${MOD}+Alt+C`, icon: SquareCode, run: () => chain().toggleCodeBlock().run() },
    ],
    [
      { name: 'link', label: 'Link', shortcut: `${MOD}+K`, icon: LinkIcon, run: toggleLink },
      { name: 'image', label: 'Add image', icon: ImagePlus, run: () => fileInput?.click(), momentary: true, disabled: () => pending > 0 },
    ],
    [
      { name: 'undo', label: 'Undo', shortcut: `${MOD}+Z`, icon: Undo2, run: () => chain().undo().run(), momentary: true, disabled: () => !editor?.can().undo() },
      { name: 'redo', label: 'Redo', shortcut: `${MOD}+Shift+Z`, icon: Redo2, run: () => chain().redo().run(), momentary: true, disabled: () => !editor?.can().redo() },
    ],
  ];
  const tools = groups.flat();

  /** Pasted or dropped HTML keeps only this daemon's attachments as images; nothing is fetched from elsewhere. */
  const AttachmentImage = Image.extend({
    parseHTML() {
      return [{ tag: 'img[src^="/api/attachments/"]' }];
    },
  });

  onMount(() => {
    const instance = new Editor({
      element,
      extensions: [
        StarterKit.configure({ underline: false, heading: { levels: [1, 2, 3] }, link: { openOnClick: false } }),
        AttachmentImage.configure({ inline: true }),
        Placeholder.configure({ placeholder }),
        Markdown,
      ],
      content: value,
      contentType: 'markdown',
      editorProps: {
        attributes: {
          ...(id ? { id } : {}),
          ...(labelledby ? { 'aria-labelledby': labelledby } : {}),
          role: 'textbox',
          'aria-multiline': 'true',
          class: 'rte-content',
        },
        handlePaste: (_view, event) => {
          const images = imagesOf(event.clipboardData?.files);

          if (images.length === 0) {
            return false;
          }

          event.preventDefault();
          void upload(images);

          return true;
        },
        handleDrop: (view, event, _slice, moved) => {
          const files = event.dataTransfer?.files;

          if (moved || !files || files.length === 0) {
            return false;
          }

          event.preventDefault();

          const at = view.posAtCoords({ left: event.clientX, top: event.clientY });

          if (at) {
            instance.commands.setTextSelection(at.pos);
          }

          void upload([...files]);

          return true;
        },
      },
      onTransaction: () => {
        revision += 1;
      },
      onUpdate: ({ editor: changed }) => {
        value = markdownOf(changed);
      },
    });

    editor = instance;

    return () => instance.destroy();
  });

  // A value set from outside (a form reset) replaces the document; the editor's own changes come back equal.
  $effect(() => {
    const next = value;

    if (editor && next !== markdownOf(editor)) {
      editor.commands.setContent(next, { contentType: 'markdown', emitUpdate: false });
    }
  });

  /** The document as Markdown, without the `&nbsp;` the serializer writes for empty paragraphs at either end. */
  function markdownOf(source: Editor): string {
    return source
      .getMarkdown()
      .replace(/^(?:\s*&nbsp;)+/, '')
      .replace(/(?:&nbsp;\s*)+$/, '')
      .trim();
  }

  function imagesOf(files: FileList | null | undefined): File[] {
    return files ? [...files].filter((file) => file.type.startsWith('image/')) : [];
  }

  /** The `alt` text of an image: the file's name without its extension, with nothing that breaks the Markdown. */
  function altOf(file: File): string {
    return (
      file.name
        .replace(/\.[^.]*$/, '')
        .replace(/[^\p{L}\p{N} _.-]/gu, '')
        .trim()
        .slice(0, 80) || 'image'
    );
  }

  async function upload(files: File[]): Promise<void> {
    error = null;

    // One after the other, so the images land in the order they were given.
    for (const file of files) {
      if (!file.type.startsWith('image/')) {
        error = `“${file.name}” is not an image.`;
        continue;
      }
      if (file.size > MAX_IMAGE_BYTES) {
        error = `“${file.name}” is over 10 MiB.`;
        continue;
      }

      pending += 1;
      uploading = true;

      try {
        const stored = await api.uploadAttachment(file);

        if (editor && !editor.isDestroyed) {
          editor
            .chain()
            .focus()
            .insertContent({ type: 'image', attrs: { src: stored.url, alt: altOf(file) } })
            .run();
        }
      } catch (failure) {
        error = failure instanceof Error ? failure.message : 'Could not upload the image.';
      } finally {
        pending -= 1;
        uploading = pending > 0;
      }
    }
  }

  async function onFilesPicked(event: Event): Promise<void> {
    const input = event.currentTarget as HTMLInputElement;
    const files = [...(input.files ?? [])];

    input.value = '';

    if (files.length > 0) {
      await upload(files);
    }
  }

  function isActive(tool: Tool): boolean {
    void revision;

    if (tool.momentary) {
      return false;
    }

    return tool.active ? tool.active() : editor?.isActive(tool.name) === true;
  }

  function isDisabled(tool: Tool): boolean {
    void revision;

    return editor === undefined || (tool.disabled?.() ?? false);
  }

  function toggleLink(): void {
    if (linkOpen) {
      closeLink();

      return;
    }

    linkText = (editor!.getAttributes('link').href as string | undefined) ?? '';
    linkError = null;
    linkOpen = true;
    queueMicrotask(() => linkInput?.select());
  }

  function closeLink(): void {
    linkOpen = false;
    editor?.chain().focus().run();
  }

  function applyLink(): void {
    const text = linkText.trim();

    if (text === '') {
      removeLink();

      return;
    }

    // A bare address ("example.com") is taken as https.
    const href = safeHref(/^[a-z][a-z0-9+.-]*:/i.test(text) ? text : `https://${text}`);

    if (href === null) {
      linkError = 'Enter an http, https or mailto address.';

      return;
    }

    const current = chain().extendMarkRange('link');

    if (editor!.state.selection.empty && !editor!.isActive('link')) {
      current.insertContent({ type: 'text', text: href, marks: [{ type: 'link', attrs: { href } }] }).run();
    } else {
      current.setLink({ href }).run();
    }

    linkOpen = false;
  }

  function removeLink(): void {
    chain().extendMarkRange('link').unsetLink().run();
    linkOpen = false;
  }

  function onLinkKey(event: KeyboardEvent): void {
    // Enter must not submit the form around the editor; Escape closes only this field, not the dialog.
    if (event.key === 'Enter') {
      event.preventDefault();
      applyLink();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      closeLink();
    }
  }

  function onToolbarKey(event: KeyboardEvent): void {
    const buttons = [...(toolbar?.querySelectorAll<HTMLButtonElement>('[data-tool]:not(:disabled)') ?? [])];
    const at = buttons.indexOf(document.activeElement as HTMLButtonElement);

    if (at === -1) {
      return;
    }

    let next = at;

    switch (event.key) {
      case 'ArrowRight':
        next = (at + 1) % buttons.length;
        break;
      case 'ArrowLeft':
        next = (at - 1 + buttons.length) % buttons.length;
        break;
      case 'Home':
        next = 0;
        break;
      case 'End':
        next = buttons.length - 1;
        break;
      default:
        return;
    }

    event.preventDefault();
    buttons[next].focus();
    stop = Number(buttons[next].dataset.tool);
  }
</script>

<div class="rte" style:--rte-min-h={minHeight}>
  <div
    bind:this={toolbar}
    class="flex flex-wrap items-center gap-0.5 border-b border-line p-1"
    role="toolbar"
    aria-label="Formatting"
    tabindex="-1"
    onkeydown={onToolbarKey}
  >
    {#each groups as group, groupIndex (groupIndex)}
      {#if groupIndex > 0}
        <span class="mx-1 h-5 w-px bg-line" role="separator" aria-orientation="vertical"></span>
      {/if}

      {#each group as tool (tool.label)}
        {@const Icon = tool.icon}
        {@const position = tools.indexOf(tool)}
        {@const pressed = isActive(tool)}
        <button
          type="button"
          class={['btn btn-ghost btn-icon btn-sm', pressed && 'bg-surface-3 text-fg']}
          data-tool={position}
          aria-label={tool.label}
          aria-pressed={tool.momentary ? undefined : pressed}
          title={tool.shortcut ? `${tool.label} (${tool.shortcut})` : tool.label}
          tabindex={position === stop ? 0 : -1}
          disabled={isDisabled(tool)}
          onmousedown={(event) => event.preventDefault()}
          onclick={tool.run}
          onfocus={() => (stop = position)}
        >
          <Icon size={16} aria-hidden="true" />
        </button>
      {/each}
    {/each}
  </div>

  {#if linkOpen}
    <div class="flex flex-wrap items-center gap-2 border-b border-line bg-surface-2 p-1.5">
      <input
        bind:this={linkInput}
        bind:value={linkText}
        class="field field-sm min-w-0 flex-1"
        type="text"
        inputmode="url"
        autocomplete="off"
        spellcheck="false"
        aria-label="Link address"
        aria-invalid={linkError ? 'true' : undefined}
        placeholder="https://example.com"
        onkeydown={onLinkKey}
      />
      <button type="button" class="btn btn-primary btn-sm" onclick={applyLink}>
        <Check size={14} aria-hidden="true" />
        Apply
      </button>
      {#if editor?.isActive('link')}
        <button type="button" class="btn btn-ghost btn-sm" onclick={removeLink}>
          <Unlink size={14} aria-hidden="true" />
          Remove link
        </button>
      {/if}
      <button type="button" class="btn btn-ghost btn-icon btn-sm" aria-label="Close link field" title="Close" onclick={closeLink}>
        <X size={14} aria-hidden="true" />
      </button>
      {#if linkError}
        <p role="alert" class="w-full text-xs text-danger">{linkError}</p>
      {/if}
    </div>
  {/if}

  <div bind:this={element} class="rte-area"></div>

  <input
    bind:this={fileInput}
    type="file"
    accept="image/*"
    multiple
    hidden
    tabindex="-1"
    aria-label="Image files"
    onchange={onFilesPicked}
  />
</div>

{#if pending > 0}
  <p role="status" class="mt-1.5 flex items-center gap-1.5 text-xs text-fg-2">
    <LoaderCircle size={14} class="animate-spin" aria-hidden="true" />
    Uploading {pending === 1 ? 'image' : `${pending} images`}…
  </p>
{/if}

{#if error}
  <p role="alert" class="notice-error mt-2">{error}</p>
{/if}

<style>
  .rte {
    border: 1px solid var(--border-strong);
    border-radius: 8px;
    background: var(--surface-1);
    transition: border-color var(--dur-fast) var(--ease-out);
  }

  .rte:focus-within {
    border-color: var(--accent);
  }

  .rte-area {
    cursor: text;
  }

  .rte :global(.rte-content) {
    min-height: var(--rte-min-h);
    padding: 12px 14px;
    outline: none;
    color: var(--text);
    font-size: 14px;
    line-height: 1.6;
    overflow-wrap: anywhere;
  }

  .rte :global(.rte-content > *:first-child) {
    margin-top: 0;
  }

  .rte :global(.rte-content p) {
    margin: 0.5em 0;
  }

  .rte :global(.rte-content p.is-editor-empty:first-child::before) {
    content: attr(data-placeholder);
    float: left;
    height: 0;
    color: var(--text-3);
    pointer-events: none;
  }

  .rte :global(.rte-content h1),
  .rte :global(.rte-content h2),
  .rte :global(.rte-content h3) {
    margin: 1em 0 0.4em;
    line-height: 1.3;
    font-weight: 600;
  }

  .rte :global(.rte-content h1) {
    font-size: 20px;
  }

  .rte :global(.rte-content h2) {
    font-size: 17px;
    padding-bottom: 0.2em;
    border-bottom: 1px solid var(--border);
  }

  .rte :global(.rte-content h3) {
    font-size: 15px;
  }

  .rte :global(.rte-content ul),
  .rte :global(.rte-content ol) {
    margin: 0.5em 0;
    padding-left: 1.5em;
  }

  .rte :global(.rte-content ul) {
    list-style: disc;
  }

  .rte :global(.rte-content ol) {
    list-style: decimal;
  }

  .rte :global(.rte-content li > p) {
    margin: 0.15em 0;
  }

  .rte :global(.rte-content blockquote) {
    margin: 0.6em 0;
    padding-left: 12px;
    border-left: 2px solid var(--border-strong);
    color: var(--text-2);
  }

  .rte :global(.rte-content code) {
    padding: 1px 4px;
    border-radius: 4px;
    background: var(--press-wash);
    font-family: var(--font-code);
    font-size: 0.9em;
  }

  .rte :global(.rte-content pre) {
    margin: 0.6em 0;
    padding: 10px 12px;
    overflow-x: auto;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--surface-2);
    font-family: var(--font-code);
    font-size: 12.5px;
    line-height: 1.5;
  }

  .rte :global(.rte-content pre code) {
    padding: 0;
    background: none;
    font-size: inherit;
  }

  .rte :global(.rte-content a) {
    color: var(--accent-text);
    text-decoration: underline;
    text-underline-offset: 2px;
    cursor: pointer;
  }

  .rte :global(.rte-content hr) {
    margin: 1em 0;
    border: 0;
    border-top: 1px solid var(--border);
  }

  .rte :global(.rte-content img) {
    display: inline-block;
    max-width: 100%;
    height: auto;
    margin: 4px 0;
    border: 1px solid var(--border);
    border-radius: 8px;
    vertical-align: middle;
  }

  .rte :global(.rte-content img.ProseMirror-selectednode) {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }
</style>
