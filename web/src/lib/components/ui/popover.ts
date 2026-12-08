/** Shared plumbing of the popups (Select, Menu): where they open and what dismisses them. */

export interface PlaceOptions {
  /** Which edge of the trigger the popup lines up with. */
  align?: 'start' | 'end';
  /** The tallest the popup may get before it scrolls. */
  maxHeight?: number;
  /** The narrowest the popup may be, when the trigger is narrower. */
  minWidth?: number;
  /** The least the popup must have room for before it flips above the trigger. */
  minRoom?: number;
}

const GAP = 4;
const MARGIN = 8;

/**
 * Inline style that puts a popup next to its trigger with `position: fixed`, so no scrolling or clipping ancestor
 * cuts it off: below the trigger, or above it when there is little room below and more above. It is as wide as the
 * trigger at least. Measured once, when the popup opens.
 */
export function placePopover(trigger: HTMLElement, options: PlaceOptions = {}): string {
  const { align = 'start', maxHeight = 320, minWidth = 0, minRoom = 160 } = options;
  const rect = trigger.getBoundingClientRect();
  const roomBelow = window.innerHeight - rect.bottom - GAP - MARGIN;
  const roomAbove = rect.top - GAP - MARGIN;
  const above = roomBelow < minRoom && roomAbove > roomBelow;

  const horizontal = align === 'end' ? `right:${window.innerWidth - rect.right}px` : `left:${rect.left}px`;
  const vertical = above ? `bottom:${window.innerHeight - rect.top + GAP}px` : `top:${rect.bottom + GAP}px`;
  const room = Math.max(96, Math.min(maxHeight, above ? roomAbove : roomBelow));

  return `position:fixed;${horizontal};${vertical};min-width:${Math.max(rect.width, minWidth)}px;max-height:${room}px`;
}

/**
 * Closes a popup when the pointer goes down outside `root` or the page resizes or scrolls (the popup would be
 * left floating where its trigger no longer is). Returns the cleanup.
 */
export function watchDismiss(root: HTMLElement, close: () => void): () => void {
  const onPointerDown = (event: PointerEvent): void => {
    if (!root.contains(event.target as Node)) {
      close();
    }
  };
  const onScroll = (event: Event): void => {
    if (!root.contains(event.target as Node)) {
      close();
    }
  };

  document.addEventListener('pointerdown', onPointerDown, true);
  window.addEventListener('resize', close);
  window.addEventListener('scroll', onScroll, true);

  return () => {
    document.removeEventListener('pointerdown', onPointerDown, true);
    window.removeEventListener('resize', close);
    window.removeEventListener('scroll', onScroll, true);
  };
}

/** Svelte action: a mouse press on the node does not move focus, so the trigger keeps it while its popup is used. */
export function keepFocus(node: HTMLElement): { destroy: () => void } {
  const hold = (event: MouseEvent): void => event.preventDefault();

  node.addEventListener('mousedown', hold);

  return { destroy: () => node.removeEventListener('mousedown', hold) };
}
