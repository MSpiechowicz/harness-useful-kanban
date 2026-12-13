import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse } from '$lib/testing/fixtures';

import Host from '$lib/testing/RichTextEditorHost.svelte';

afterEach(() => {
  vi.unstubAllGlobals();
});

interface TestEditor {
  commands: { selectAll(): boolean; insertContent(text: string): boolean; setContent(content: unknown): boolean };
  getMarkdown(): string;
}

function editorOf(): TestEditor {
  return (document.querySelector('.ProseMirror') as unknown as { editor: TestEditor }).editor;
}

/** The Markdown the editor has handed to its owner. */
function markdown(): string {
  return screen.getByLabelText('Markdown').textContent ?? '';
}

function stubUpload(id = 5) {
  const fetchMock = vi.fn(async () => jsonResponse({ id, url: `/api/attachments/${id}`, content_type: 'image/png', size: 1 }, 201));

  vi.stubGlobal('fetch', fetchMock);

  return fetchMock;
}

function drop(target: Element, files: File[]): Promise<boolean> {
  const event = new Event('drop', { bubbles: true, cancelable: true });

  Object.defineProperty(event, 'dataTransfer', { value: { files, types: ['Files'], getData: () => '' } });
  Object.defineProperty(event, 'clientX', { value: 0 });
  Object.defineProperty(event, 'clientY', { value: 0 });

  return fireEvent(target, event);
}

describe('RichTextEditor', () => {
  it('shows Markdown as formatted text and gives it back as Markdown', () => {
    render(Host, {
      value: '## Plan\n\nDo **this** first.\n\n- one\n- two\n\n![shot](/api/attachments/3)',
      labelledby: 'x',
    });

    const area = document.querySelector('.ProseMirror')!;

    expect(area.querySelector('h2')).toHaveTextContent('Plan');
    expect(area.querySelector('strong')).toHaveTextContent('this');
    expect(area.querySelectorAll('li')).toHaveLength(2);
    expect(area.querySelector('img[src]')).toHaveAttribute('src', '/api/attachments/3');
    expect(markdown()).toBe('## Plan\n\nDo **this** first.\n\n- one\n- two\n\n![shot](/api/attachments/3)');
  });

  it('is a labelled text box and a toolbar of named buttons', () => {
    render(Host, { id: 'body', labelledby: 'body-label' });

    expect(document.querySelector('.ProseMirror')).toHaveAttribute('id', 'body');
    expect(document.querySelector('.ProseMirror')).toHaveAttribute('aria-labelledby', 'body-label');

    const toolbar = screen.getByRole('toolbar', { name: 'Formatting' });

    for (const name of ['Bold', 'Italic', 'Strikethrough', 'Inline code', 'Heading 2', 'Heading 3', 'Bulleted list', 'Numbered list', 'Quote', 'Code block', 'Link', 'Add image', 'Undo', 'Redo']) {
      expect(toolbar).toContainElement(screen.getByRole('button', { name }));
    }
  });

  it('formats the selection with the toolbar and shows what is on', async () => {
    render(Host, {});

    editorOf().commands.insertContent('words');
    editorOf().commands.selectAll();

    await fireEvent.click(screen.getByRole('button', { name: 'Italic' }));

    await waitFor(() => expect(markdown()).toBe('*words*'));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Italic' })).toHaveAttribute('aria-pressed', 'true'));
    expect(screen.getByRole('button', { name: 'Bold' })).toHaveAttribute('aria-pressed', 'false');
    expect(screen.getByRole('button', { name: 'Undo' })).toBeEnabled();
  });

  it('turns the line the cursor is in into a heading', async () => {
    render(Host, {});

    editorOf().commands.insertContent('Title');
    await fireEvent.click(screen.getByRole('button', { name: 'Heading 3' }));

    await waitFor(() => expect(markdown()).toBe('### Title'));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Heading 3' })).toHaveAttribute('aria-pressed', 'true'));
    expect(screen.getByRole('button', { name: 'Heading 2' })).toHaveAttribute('aria-pressed', 'false');
  });

  it('hands over no `&nbsp;` for empty paragraphs at the end', async () => {
    render(Host, {});

    const paragraph = (text?: string) => ({ type: 'paragraph', ...(text ? { content: [{ type: 'text', text }] } : {}) });

    editorOf().commands.setContent({ type: 'doc', content: [paragraph('first'), paragraph(), paragraph('last'), paragraph(), paragraph()] });

    await waitFor(() => expect(markdown()).not.toBe(''));
    expect(markdown()).not.toContain('&nbsp;');
    expect(markdown()).toMatch(/^first\s+last$/);
  });

  it('moves between the toolbar buttons with the arrow keys', async () => {
    render(Host, {});

    screen.getByRole('button', { name: 'Bold' }).focus();
    await fireEvent.keyDown(screen.getByRole('button', { name: 'Bold' }), { key: 'ArrowRight' });

    expect(screen.getByRole('button', { name: 'Italic' })).toHaveFocus();
    expect(screen.getByRole('button', { name: 'Italic' })).toHaveAttribute('tabindex', '0');
    expect(screen.getByRole('button', { name: 'Bold' })).toHaveAttribute('tabindex', '-1');
  });

  describe('link', () => {
    async function openLink(): Promise<HTMLInputElement> {
      editorOf().commands.insertContent('docs');
      editorOf().commands.selectAll();
      await fireEvent.click(screen.getByRole('button', { name: 'Link' }));

      return screen.getByRole('textbox', { name: 'Link address' });
    }

    it('links the selection to the address typed in the small field, without a form submit', async () => {
      const submitted = vi.fn((event: Event) => event.preventDefault());

      render(Host, {});
      document.body.addEventListener('submit', submitted);

      const field = await openLink();

      await fireEvent.input(field, { target: { value: 'example.com/a' } });
      await fireEvent.keyDown(field, { key: 'Enter' });

      document.body.removeEventListener('submit', submitted);

      expect(markdown()).toBe('[docs](https://example.com/a)');
      expect(screen.queryByRole('textbox', { name: 'Link address' })).not.toBeInTheDocument();
    });

    it('refuses an address that is not http, https or mailto', async () => {
      render(Host, {});

      const field = await openLink();

      await fireEvent.input(field, { target: { value: 'javascript:alert(1)' } });
      await fireEvent.click(screen.getByRole('button', { name: 'Apply' }));

      expect(screen.getByRole('alert')).toHaveTextContent('http, https or mailto');
      expect(markdown()).toBe('docs');
    });

    it('closes on Escape without closing what holds the editor', async () => {
      const outer = vi.fn();

      render(Host, {});
      document.body.addEventListener('keydown', outer);

      const field = await openLink();

      await fireEvent.keyDown(field, { key: 'Escape' });
      document.body.removeEventListener('keydown', outer);

      expect(screen.queryByRole('textbox', { name: 'Link address' })).not.toBeInTheDocument();
      expect(outer).not.toHaveBeenCalled();
    });
  });

  describe('images', () => {
    it('uploads a dropped image and inserts it', async () => {
      const fetchMock = stubUpload(5);

      render(Host, {});
      await drop(document.querySelector('.ProseMirror')!, [new File([new Uint8Array([1])], 'my shot.png', { type: 'image/png' })]);

      await waitFor(() => expect(markdown()).toBe('![my shot](/api/attachments/5)'));
      expect(fetchMock).toHaveBeenCalledWith('/api/attachments', expect.objectContaining({ method: 'POST' }));
    });

    it('does not take a dropped file that is not an image, and says so', async () => {
      const fetchMock = stubUpload();

      render(Host, {});
      await drop(document.querySelector('.ProseMirror')!, [new File(['x'], 'a.pdf', { type: 'application/pdf' })]);

      expect(await screen.findByRole('alert')).toHaveTextContent('“a.pdf” is not an image.');
      expect(fetchMock).not.toHaveBeenCalled();
    });

    it('opens the file picker from the toolbar and is busy while uploading', async () => {
      let finish: (response: Response) => void = () => {};

      vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => (finish = resolve))));
      render(Host, {});

      const picker = screen.getByLabelText('Image files');
      const clicked = vi.fn();

      expect(picker).toHaveAttribute('accept', 'image/*');
      picker.addEventListener('click', clicked);
      await fireEvent.click(screen.getByRole('button', { name: 'Add image' }));
      expect(clicked).toHaveBeenCalled();

      await fireEvent.change(picker, { target: { files: [new File([new Uint8Array([1])], 'a.png', { type: 'image/png' })] } });
      expect(await screen.findByRole('status')).toHaveTextContent('Uploading image');
      expect(screen.getByRole('button', { name: 'Add image' })).toBeDisabled();

      finish(jsonResponse({ id: 2, url: '/api/attachments/2', content_type: 'image/png', size: 1 }, 201));
      await waitFor(() => expect(screen.queryByRole('status')).not.toBeInTheDocument());
      expect(screen.getByRole('button', { name: 'Add image' })).toBeEnabled();
    });
  });
});
