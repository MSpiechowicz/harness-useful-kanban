/** A short local date and time for an RFC 3339 timestamp. */
export function formatTime(iso: string): string {
  return new Date(iso).toLocaleString('en', { dateStyle: 'medium', timeStyle: 'short' });
}

/** True while the user is typing somewhere, so single-key shortcuts must stay out of the way. */
export function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }

  return ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName) || target.isContentEditable;
}

/** True inside the comment composer's tabs: Escape there must not leave the page and drop an unposted draft. */
export function isDraftTarget(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest('[role="tablist"]') !== null;
}

/**
 * True when the key belongs to a widget that handles keys itself (a Select, a menu, a dialog, the composer's tabs),
 * so page-level shortcuts such as `n` and Escape-to-go-back must leave it alone.
 */
export function isWidgetTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) {
    return false;
  }

  return target.closest('[role="combobox"], [role="listbox"], [role="menu"], [role="dialog"], [role="tablist"]') !== null;
}
