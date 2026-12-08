import { fireEvent, render, screen } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { describe, expect, it, vi } from 'vitest';

import Dialog from './Dialog.svelte';

const body = createRawSnippet(() => ({
  render: () => '<div><button type="button">First</button><input aria-label="Name" data-autofocus /><button type="button">Last</button></div>',
}));

function renderDialog() {
  const onClose = vi.fn();

  return { onClose, ...render(Dialog, { title: 'Edit column', onClose, children: body }) };
}

describe('Dialog', () => {
  it('is a modal dialog named by its title', () => {
    renderDialog();

    const dialog = screen.getByRole('dialog', { name: 'Edit column' });

    expect(dialog).toHaveAttribute('aria-modal', 'true');
    expect(screen.getByRole('heading', { name: 'Edit column' })).toBeInTheDocument();
  });

  it('focuses the element marked for it and gives focus back to the opener when it goes', () => {
    const opener = document.createElement('button');

    document.body.append(opener);
    opener.focus();

    const { unmount } = renderDialog();

    expect(screen.getByRole('textbox', { name: 'Name' })).toHaveFocus();

    unmount();

    expect(opener).toHaveFocus();
    opener.remove();
  });

  it('asks to close on Escape and keeps the key from the page', async () => {
    const pageKeys = vi.fn();
    window.addEventListener('keydown', pageKeys);

    const { onClose } = renderDialog();

    await fireEvent.keyDown(screen.getByRole('textbox', { name: 'Name' }), { key: 'Escape' });

    expect(onClose).toHaveBeenCalledOnce();
    expect(pageKeys).not.toHaveBeenCalled();

    window.removeEventListener('keydown', pageKeys);
  });

  it('asks to close on a click of the scrim but not of the dialog', async () => {
    const { onClose } = renderDialog();
    const dialog = screen.getByRole('dialog');

    await fireEvent.click(dialog);
    expect(onClose).not.toHaveBeenCalled();

    await fireEvent.click(dialog.parentElement!);
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('keeps Tab inside, wrapping from the last control to the first and back', async () => {
    renderDialog();

    const first = screen.getByRole('button', { name: 'First' });
    const last = screen.getByRole('button', { name: 'Last' });

    last.focus();
    await fireEvent.keyDown(last, { key: 'Tab' });
    expect(first).toHaveFocus();

    await fireEvent.keyDown(first, { key: 'Tab', shiftKey: true });
    expect(last).toHaveFocus();
  });
});
