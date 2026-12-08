import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';

import Menu, { type MenuItem } from './Menu.svelte';

function renderMenu() {
  const edit = vi.fn();
  const reset = vi.fn();
  const items: MenuItem[] = [
    { label: 'Edit', onselect: edit },
    { label: 'Reset', onselect: reset, separatorBefore: true },
    { label: 'Locked', onselect: vi.fn(), disabled: true },
  ];

  render(Menu, { items, label: 'Backlog options' });

  return { edit, reset, trigger: screen.getByRole('button', { name: 'Backlog options' }) };
}

describe('Menu', () => {
  it('opens a menu of items and focuses the first one', async () => {
    const { trigger } = renderMenu();

    expect(trigger).toHaveAttribute('aria-haspopup', 'menu');
    expect(trigger).toHaveAttribute('aria-expanded', 'false');

    await fireEvent.click(trigger);

    expect(trigger).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByRole('menu', { name: 'Backlog options' })).toBeInTheDocument();
    expect(screen.getAllByRole('menuitem').map((item) => item.textContent?.trim())).toEqual(['Edit', 'Reset', 'Locked']);
    expect(screen.getByRole('menuitem', { name: 'Edit' })).toHaveFocus();
  });

  it('moves with the arrow keys, wrapping at both ends', async () => {
    const { trigger } = renderMenu();

    await fireEvent.click(trigger);
    await fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' });
    expect(screen.getByRole('menuitem', { name: 'Reset' })).toHaveFocus();

    await fireEvent.keyDown(document.activeElement!, { key: 'End' });
    expect(screen.getByRole('menuitem', { name: 'Locked' })).toHaveFocus();

    await fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' });
    expect(screen.getByRole('menuitem', { name: 'Edit' })).toHaveFocus();

    await fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp' });
    expect(screen.getByRole('menuitem', { name: 'Locked' })).toHaveFocus();
  });

  it('opens from the button with ArrowDown and ArrowUp', async () => {
    const { trigger } = renderMenu();

    await fireEvent.keyDown(trigger, { key: 'ArrowUp' });

    expect(screen.getByRole('menuitem', { name: 'Locked' })).toHaveFocus();
  });

  it('runs the item, closes, and returns focus to the button', async () => {
    const { trigger, edit } = renderMenu();

    await fireEvent.click(trigger);
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Edit' }));

    expect(edit).toHaveBeenCalledOnce();
    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
  });

  it('does not run a disabled item', async () => {
    const { trigger } = renderMenu();

    await fireEvent.click(trigger);
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Locked' }));

    expect(screen.getByRole('menu')).toBeInTheDocument();
  });

  it('closes on Escape and returns focus, keeping the key from the page', async () => {
    const pageKeys = vi.fn();
    window.addEventListener('keydown', pageKeys);

    const { trigger } = renderMenu();

    await fireEvent.click(trigger);
    await fireEvent.keyDown(document.activeElement!, { key: 'Escape' });

    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
    expect(pageKeys).not.toHaveBeenCalled();

    window.removeEventListener('keydown', pageKeys);
  });

  it('keeps the arrow keys it uses away from the board behind it', async () => {
    const boardKeys = vi.fn();
    window.addEventListener('keydown', boardKeys);

    const { trigger } = renderMenu();

    await fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    await fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' });

    expect(boardKeys).not.toHaveBeenCalled();

    window.removeEventListener('keydown', boardKeys);
  });

  it('closes on a press outside', async () => {
    const { trigger } = renderMenu();

    await fireEvent.click(trigger);
    await fireEvent.pointerDown(document.body);

    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
  });
});
