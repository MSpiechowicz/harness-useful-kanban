import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CopyValue from './CopyValue.svelte';

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('CopyValue', () => {
  it('shows the value and copies it to the clipboard, saying so', async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal('navigator', { clipboard: { writeText } });
    render(CopyValue, { value: '/home/me/app', label: 'repository' });

    expect(screen.getByText('/home/me/app')).toBeInTheDocument();
    expect(screen.getByRole('status')).toBeEmptyDOMElement();

    await fireEvent.click(screen.getByRole('button', { name: 'Copy repository' }));

    expect(writeText).toHaveBeenCalledWith('/home/me/app');
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Copied'));
  });

  it('says so when the browser refuses to copy', async () => {
    vi.stubGlobal('navigator', {
      clipboard: {
        writeText: vi.fn(async () => {
          throw new Error('denied');
        }),
      },
    });
    render(CopyValue, { value: 'origin', label: 'remote' });

    await fireEvent.click(screen.getByRole('button', { name: 'Copy remote' }));

    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Could not copy'));
  });
});
