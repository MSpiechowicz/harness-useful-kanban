import { fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import Notice from './Notice.svelte';

describe('Notice', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('reads out the message as a status with a close button', async () => {
    const ondismiss = vi.fn();

    render(Notice, { message: 'Deleted app.', ondismiss });

    expect(screen.getByRole('status')).toHaveTextContent('Deleted app.');

    await fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }));

    expect(ondismiss).toHaveBeenCalledOnce();
  });

  it('goes by itself after the timeout, and stays with a timeout of 0', () => {
    vi.useFakeTimers();
    const gone = vi.fn();
    const stays = vi.fn();

    render(Notice, { message: 'Saved.', ondismiss: gone, timeout: 1000 });
    render(Notice, { message: 'Kept.', ondismiss: stays, timeout: 0 });

    vi.advanceTimersByTime(999);
    expect(gone).not.toHaveBeenCalled();

    vi.advanceTimersByTime(1);
    expect(gone).toHaveBeenCalledOnce();

    vi.advanceTimersByTime(60_000);
    expect(stays).not.toHaveBeenCalled();
  });
});
