import { fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { columnIcon } from '$lib/columnStyle';
import { chooseOption } from '$lib/testing/select';

import Select, { type SelectOption } from './Select.svelte';

const options: SelectOption[] = [
  { value: 'apple', label: 'Apple', description: 'A round fruit' },
  { value: 'banana', label: 'Banana' },
  { value: 'blueberry', label: 'Blueberry', disabled: true },
  { value: 'cherry', label: 'Cherry', icon: columnIcon('circle'), tone: 'red' },
];

afterEach(() => {
  vi.useRealTimers();
});

function renderSelect(props: Record<string, unknown> = {}) {
  const onchange = vi.fn();

  render(Select, { options, label: 'Fruit', onchange, ...props });

  return { onchange, trigger: screen.getByRole('combobox', { name: 'Fruit' }) };
}

describe('Select', () => {
  it('shows the placeholder, then the chosen label, and lists the options when opened', async () => {
    const { trigger } = renderSelect({ placeholder: 'Pick a fruit' });

    expect(trigger).toHaveTextContent('Pick a fruit');
    expect(trigger).toHaveAttribute('aria-haspopup', 'listbox');
    expect(trigger).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();

    await fireEvent.click(trigger);

    expect(trigger).toHaveAttribute('aria-expanded', 'true');
    expect(trigger).toHaveAttribute('aria-controls', screen.getByRole('listbox').id);
    expect(screen.getAllByRole('option').map((option) => option.textContent?.trim())).toEqual([
      'Apple A round fruit',
      'Banana',
      'Blueberry',
      'Cherry',
    ]);
  });

  it('names each option by its label only and marks the chosen one selected', async () => {
    const { trigger } = renderSelect({ value: 'banana' });

    await fireEvent.click(trigger);

    expect(screen.getByRole('option', { name: 'Apple' })).toHaveAttribute('aria-selected', 'false');
    expect(screen.getByRole('option', { name: 'Banana' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('option', { name: 'Apple' })).toHaveAccessibleDescription('A round fruit');
    expect(screen.getByRole('option', { name: 'Blueberry' })).toHaveAttribute('aria-disabled', 'true');
    expect(trigger).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: 'Banana' }).id);
  });

  it('picks an option with a click, closes, and reports the new value', async () => {
    const { trigger, onchange } = renderSelect();

    await chooseOption('Fruit', 'Banana');

    expect(onchange).toHaveBeenCalledExactlyOnceWith('banana');
    expect(trigger).toHaveTextContent('Banana');
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
  });

  it('does not report a pick of the option that is already chosen', async () => {
    const { onchange } = renderSelect({ value: 'banana' });

    await chooseOption('Fruit', 'Banana');

    expect(onchange).not.toHaveBeenCalled();
  });

  it('opens with the arrow keys, moves over the enabled options, and picks with Enter', async () => {
    const { trigger, onchange } = renderSelect();

    await fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    expect(screen.getByRole('listbox')).toBeInTheDocument();
    expect(trigger).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: 'Apple' }).id);

    await fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    await fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    expect(trigger).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: 'Cherry' }).id);

    await fireEvent.keyDown(trigger, { key: 'ArrowUp' });
    expect(trigger).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: 'Banana' }).id);

    await fireEvent.keyDown(trigger, { key: 'Enter' });
    expect(onchange).toHaveBeenCalledExactlyOnceWith('banana');
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
  });

  it('jumps with Home and End, and picks with Space', async () => {
    const { trigger, onchange } = renderSelect({ value: 'banana' });

    await fireEvent.keyDown(trigger, { key: 'Enter' });
    await fireEvent.keyDown(trigger, { key: 'End' });
    expect(trigger).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: 'Cherry' }).id);

    await fireEvent.keyDown(trigger, { key: 'Home' });
    expect(trigger).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: 'Apple' }).id);

    await fireEvent.keyDown(trigger, { key: ' ' });
    expect(onchange).toHaveBeenCalledExactlyOnceWith('apple');
  });

  it('opens on the last option with ArrowUp when nothing is chosen', async () => {
    const { trigger } = renderSelect();

    await fireEvent.keyDown(trigger, { key: 'ArrowUp' });

    expect(trigger).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: 'Cherry' }).id);
  });

  it('skips disabled options and ignores a click on one', async () => {
    const { trigger, onchange } = renderSelect({ value: 'banana' });

    await fireEvent.keyDown(trigger, { key: 'Enter' });
    await fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    expect(trigger).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: 'Cherry' }).id);

    await fireEvent.click(screen.getByRole('option', { name: 'Blueberry' }));
    expect(onchange).not.toHaveBeenCalled();
    expect(screen.getByRole('listbox')).toBeInTheDocument();
  });

  it('moves to the option that starts with what is typed', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });

    const { trigger } = renderSelect();

    await fireEvent.keyDown(trigger, { key: 'Enter' });
    await fireEvent.keyDown(trigger, { key: 'c' });
    expect(trigger).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: 'Cherry' }).id);

    // Letters typed in a burst make a prefix; a pause starts over.
    await fireEvent.keyDown(trigger, { key: 'h' });
    expect(trigger).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: 'Cherry' }).id);

    vi.advanceTimersByTime(1000);
    await fireEvent.keyDown(trigger, { key: 'b' });
    expect(trigger).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: 'Banana' }).id);
  });

  it('closes on Escape without letting the page see it, and lets Escape through when it is closed', async () => {
    const pageKeys = vi.fn();
    window.addEventListener('keydown', pageKeys);

    const { trigger, onchange } = renderSelect();

    await fireEvent.keyDown(trigger, { key: 'Enter' });
    await fireEvent.keyDown(trigger, { key: 'Escape' });

    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(onchange).not.toHaveBeenCalled();
    expect(pageKeys.mock.calls.filter(([event]) => event.key === 'Escape')).toHaveLength(0);

    await fireEvent.keyDown(trigger, { key: 'Escape' });
    expect(pageKeys.mock.calls.filter(([event]) => event.key === 'Escape')).toHaveLength(1);

    window.removeEventListener('keydown', pageKeys);
  });

  it('closes on Tab without choosing and on a press outside', async () => {
    const { trigger, onchange } = renderSelect();

    await fireEvent.keyDown(trigger, { key: 'Enter' });
    await fireEvent.keyDown(trigger, { key: 'Tab' });
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();

    await fireEvent.click(trigger);
    expect(screen.getByRole('listbox')).toBeInTheDocument();

    await fireEvent.pointerDown(document.body);
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(onchange).not.toHaveBeenCalled();
  });

  it('does not open when disabled', async () => {
    const { trigger } = renderSelect({ disabled: true });

    await fireEvent.click(trigger);
    await fireEvent.keyDown(trigger, { key: 'ArrowDown' });

    expect(trigger).toBeDisabled();
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
  });
});
