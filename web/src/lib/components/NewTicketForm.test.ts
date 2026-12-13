import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { board } from '$lib/stores/board.svelte';
import { projects } from '$lib/stores/projects.svelte';
import { jsonResponse, project, snapshot, ticket } from '$lib/testing/fixtures';

import NewTicketForm from './NewTicketForm.svelte';

afterEach(() => {
  board.reset();
  projects.reset();
  vi.unstubAllGlobals();
});

describe('NewTicketForm', () => {
  it('rejects an empty title without calling the daemon', async () => {
    const fetchMock = vi.fn();
    vi.stubGlobal('fetch', fetchMock);
    const onClose = vi.fn();
    render(NewTicketForm, { onClose });

    await fireEvent.input(screen.getByLabelText('Title'), { target: { value: '   ' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create ticket' }));

    expect(screen.getByRole('alert')).toBeInTheDocument();
    expect(fetchMock).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  it('creates a trimmed ticket, shows it on the board and closes', async () => {
    const created = { ...ticket(7), description: '', created_at: '2026-12-07T10:00:00Z' };
    const fetchMock = vi.fn(async () => jsonResponse(created, 201));
    vi.stubGlobal('fetch', fetchMock);
    board.stations = snapshot().stations;
    const onClose = vi.fn();
    render(NewTicketForm, { onClose });

    await fireEvent.input(screen.getByLabelText('Title'), { target: { value: '  Login form  ' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create ticket' }));

    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(JSON.parse((fetchMock.mock.calls[0] as unknown as [string, RequestInit])[1].body as string)).toEqual({
      title: 'Login form',
    });
    expect(board.find(7)).toBeDefined();
  });

  it('is a dialog that opens on the title field and closes with Escape or Cancel', async () => {
    vi.stubGlobal('fetch', vi.fn());
    const onClose = vi.fn();
    render(NewTicketForm, { onClose });

    expect(screen.getByRole('dialog', { name: 'New ticket' })).toBeInTheDocument();
    expect(screen.getByLabelText('Title')).toHaveFocus();

    await fireEvent.keyDown(screen.getByLabelText('Title'), { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);

    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  describe('project', () => {
    function stubCreate() {
      const fetchMock = vi.fn(async () => jsonResponse({ ...ticket(7), project: 2 }, 201));

      vi.stubGlobal('fetch', fetchMock);
      board.stations = snapshot().stations;

      return () => JSON.parse((fetchMock.mock.calls[0] as unknown as [string, RequestInit])[1].body as string);
    }

    it('shows no project picker with one project or none, and sends no project', async () => {
      projects.set([project(1)]);
      const body = stubCreate();
      const onClose = vi.fn();
      render(NewTicketForm, { onClose });

      expect(screen.queryByRole('button', { name: /^Project:/ })).not.toBeInTheDocument();

      await fireEvent.input(screen.getByLabelText('Title'), { target: { value: 'Solo' } });
      await fireEvent.click(screen.getByRole('button', { name: 'Create ticket' }));

      await waitFor(() => expect(onClose).toHaveBeenCalled());
      expect(body()).toEqual({ title: 'Solo' });
    });

    it('offers the projects with several, defaulting to the first, and sends the chosen one', async () => {
      projects.set([project(1, { name: 'app' }), project(2, { name: 'docs' })]);
      const body = stubCreate();
      const onClose = vi.fn();
      render(NewTicketForm, { onClose });

      expect(screen.getByRole('button', { name: 'Project: app' })).toBeInTheDocument();

      await fireEvent.click(screen.getByRole('button', { name: 'Project: app' }));
      await fireEvent.input(await screen.findByRole('combobox', { name: 'Search projects' }), { target: { value: 'doc' } });
      expect(screen.queryByRole('option', { name: /^app / })).not.toBeInTheDocument();
      await fireEvent.click(screen.getByRole('option', { name: /^docs / }));

      expect(screen.getByRole('button', { name: 'Project: docs' })).toHaveFocus();

      await fireEvent.input(screen.getByLabelText('Title'), { target: { value: 'Write docs' } });
      await fireEvent.click(screen.getByRole('button', { name: 'Create ticket' }));

      await waitFor(() => expect(onClose).toHaveBeenCalled());
      expect(body()).toEqual({ title: 'Write docs', project: 2 });
    });

    it('sends the first project when the user did not choose', async () => {
      projects.set([project(4, { name: 'app' }), project(5, { name: 'docs' })]);
      const body = stubCreate();
      const onClose = vi.fn();
      render(NewTicketForm, { onClose });

      await fireEvent.input(screen.getByLabelText('Title'), { target: { value: 'Default' } });
      await fireEvent.click(screen.getByRole('button', { name: 'Create ticket' }));

      await waitFor(() => expect(onClose).toHaveBeenCalled());
      expect(body()).toEqual({ title: 'Default', project: 4 });
    });
  });
});

describe('NewTicketForm description', () => {
  /** The Tiptap editor behind the description (Tiptap keeps it on its DOM node); typing is done through it. */
  async function editorOf(): Promise<{ commands: { insertContent(text: string): boolean; selectAll(): boolean } }> {
    const area = await waitFor(() => {
      const found = document.querySelector('.ProseMirror');

      expect(found).not.toBeNull();

      return found as unknown as { editor: Awaited<ReturnType<typeof editorOf>> };
    });

    return area.editor;
  }

  function sentBody(fetchMock: ReturnType<typeof vi.fn>) {
    const call = fetchMock.mock.calls.find(([path]) => path === '/api/tickets') as unknown as [string, RequestInit];

    return JSON.parse(call[1].body as string);
  }

  function stubDaemon(upload: (file: Blob) => Response | Promise<Response>) {
    const fetchMock = vi.fn(async (path: string, init?: RequestInit) =>
      path === '/api/attachments' ? upload(init!.body as Blob) : jsonResponse({ ...ticket(7), project: null }, 201),
    );

    vi.stubGlobal('fetch', fetchMock);
    board.stations = snapshot().stations;

    return fetchMock;
  }

  async function pickFiles(...files: File[]): Promise<void> {
    await editorOf();
    await fireEvent.change(screen.getByLabelText('Image files'), { target: { files } });
  }

  const stored = (id: number) => ({ id, url: `/api/attachments/${id}`, content_type: 'image/png', size: 4 });

  it('sends the description as Markdown, bold included', async () => {
    const fetchMock = stubDaemon(() => jsonResponse(stored(1), 201));
    const onClose = vi.fn();
    render(NewTicketForm, { onClose });

    const editor = await editorOf();

    editor.commands.insertContent('bold');
    editor.commands.selectAll();
    await fireEvent.click(screen.getByRole('button', { name: 'Bold' }));
    expect(screen.getByRole('button', { name: 'Bold' })).toHaveAttribute('aria-pressed', 'true');

    await fireEvent.input(screen.getByLabelText('Title'), { target: { value: 'Rich' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create ticket' }));

    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(sentBody(fetchMock)).toEqual({ title: 'Rich', description: '**bold**' });
  });

  it('uploads a picked image and puts it in the description, holding Create meanwhile', async () => {
    let finish: (response: Response) => void = () => {};
    const fetchMock = stubDaemon(() => new Promise<Response>((resolve) => (finish = resolve)));
    const onClose = vi.fn();
    render(NewTicketForm, { onClose });

    (await editorOf()).commands.insertContent('See:');
    await pickFiles(new File([new Uint8Array([1, 2, 3, 4])], 'shot.png', { type: 'image/png' }));

    expect(await screen.findByRole('status')).toHaveTextContent('Uploading image');
    expect(screen.getByRole('button', { name: 'Create ticket' })).toBeDisabled();

    const [path, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];

    expect(path).toBe('/api/attachments');
    expect(init).toMatchObject({ method: 'POST' });
    expect(init.headers).toMatchObject({ 'Content-Type': 'image/png' });

    finish(jsonResponse(stored(7), 201));

    await waitFor(() => expect(screen.getByRole('button', { name: 'Create ticket' })).toBeEnabled());
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
    expect(document.querySelector('.ProseMirror img[src]')).toHaveAttribute('src', '/api/attachments/7');

    await fireEvent.input(screen.getByLabelText('Title'), { target: { value: 'With shot' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create ticket' }));

    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(sentBody(fetchMock).description).toBe('See:![shot](/api/attachments/7)');
  });

  it('rejects a file that is not an image or is over 10 MiB without uploading it', async () => {
    const fetchMock = stubDaemon(() => jsonResponse(stored(1), 201));
    render(NewTicketForm, { onClose: vi.fn() });

    await pickFiles(new File(['text'], 'notes.txt', { type: 'text/plain' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('“notes.txt” is not an image.');

    const big = new File(['x'], 'huge.png', { type: 'image/png' });

    Object.defineProperty(big, 'size', { value: 10 * 1024 * 1024 + 1 });
    await pickFiles(big);

    expect(await screen.findByRole('alert')).toHaveTextContent('“huge.png” is over 10 MiB.');
    expect(fetchMock).not.toHaveBeenCalled();
    expect(screen.getByRole('button', { name: 'Create ticket' })).toBeEnabled();
  });

  it('shows the daemon\'s refusal of an upload and leaves the description alone', async () => {
    stubDaemon(() => jsonResponse({ error: 'unsupported_media_type', message: 'That image type is not allowed.' }, 415));
    render(NewTicketForm, { onClose: vi.fn() });

    await pickFiles(new File([new Uint8Array([1])], 'a.png', { type: 'image/png' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('That image type is not allowed.');
    expect(document.querySelector('.ProseMirror img[src]')).toBeNull();
    expect(screen.getByRole('button', { name: 'Create ticket' })).toBeEnabled();
  });

  it('uploads an image pasted from the clipboard', async () => {
    const fetchMock = stubDaemon(() => jsonResponse(stored(9), 201));
    render(NewTicketForm, { onClose: vi.fn() });

    const file = new File([new Uint8Array([1, 2])], 'image.png', { type: 'image/png' });

    await editorOf();

    const area = document.querySelector('.ProseMirror')!;
    const paste = new Event('paste', { bubbles: true, cancelable: true });

    Object.defineProperty(paste, 'clipboardData', { value: { files: [file], types: ['Files'], getData: () => '' } });
    await fireEvent(area, paste);

    await waitFor(() => expect(fetchMock).toHaveBeenCalled());
    await waitFor(() => expect(document.querySelector('.ProseMirror img[src]')).toHaveAttribute('src', '/api/attachments/9'));
    expect(fetchMock).toHaveBeenCalledWith('/api/attachments', expect.objectContaining({ method: 'POST' }));
  });
});
