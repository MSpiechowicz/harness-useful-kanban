/**
 * Drag-and-drop on the board: a card drag carries the ticket's id in the dataTransfer, a column accepts the
 * drop and moves the ticket to a station of that column (see StationColumn's drop handler for which one).
 */

/** The dataTransfer type a board card drag carries. */
export const TICKET_DRAG = 'application/x-kanban-ticket';

/** True when a drag event carries a board card. */
export function isTicketDrag(event: DragEvent): boolean {
  return event.dataTransfer?.types.includes(TICKET_DRAG) ?? false;
}

/** Starts a card drag: the ticket's id travels in the dataTransfer, readable on the drop. */
export function startTicketDrag(event: DragEvent, ticketId: number): void {
  event.dataTransfer?.setData(TICKET_DRAG, String(ticketId));

  if (event.dataTransfer) {
    event.dataTransfer.effectAllowed = 'move';
  }
}

/** The ticket id of a drop, when the drag carried one. */
export function droppedTicketId(event: DragEvent): number | null {
  const id = Number(event.dataTransfer?.getData(TICKET_DRAG));

  return Number.isInteger(id) && id > 0 ? id : null;
}
