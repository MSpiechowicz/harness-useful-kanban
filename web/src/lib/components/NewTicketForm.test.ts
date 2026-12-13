import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { board } from '$lib/stores/board.svelte';
import { projects } from '$lib/stores/projects.svelte';
import { jsonResponse, project, snapshot, ticket } from '$lib/testing/fixtures';

import { chooseOption } from '$lib/testing/select';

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

    it('shows no project select with one project or none, and sends no project', async () => {
      projects.set([project(1)]);
      const body = stubCreate();
      const onClose = vi.fn();
      render(NewTicketForm, { onClose });

      expect(screen.queryByRole('combobox', { name: 'Project' })).not.toBeInTheDocument();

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

      expect(screen.getByRole('combobox', { name: 'Project' })).toHaveTextContent('app');

      await chooseOption('Project', 'docs');
      expect(screen.getByRole('combobox', { name: 'Project' })).toHaveTextContent('docs');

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
