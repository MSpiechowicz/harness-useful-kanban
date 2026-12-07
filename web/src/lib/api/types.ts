/** Hand-written types for the daemon's JSON API (snake_case, as on the wire). */

export const STATION_IDS = [
  'backlog',
  'spec',
  'design',
  'dev',
  'test',
  'review',
  'awaiting_approval',
  'merge',
  'done',
] as const;

export type StationId = (typeof STATION_IDS)[number];

export type ThemePref = 'system' | 'light' | 'dark';

export interface TicketSummary {
  id: number;
  title: string;
  station: StationId;
  round: number;
  updated_at: string;
}

export interface Ticket extends TicketSummary {
  description: string;
  created_at: string;
}

export interface Activity {
  id: number;
  at: string;
  ticket_id: number | null;
  kind: string;
  actor: string;
  station: StationId | null;
  round: number | null;
  summary: string;
  data: Record<string, unknown>;
}

export interface ActivityPage {
  items: Activity[];
  next_before: number | null;
}

export interface BoardStation {
  id: StationId;
  label: string;
  tickets: TicketSummary[];
}

export interface BoardSnapshot {
  stations: BoardStation[];
  cursor: number;
}

export interface Preferences {
  theme: ThemePref;
}

/** The payload of one SSE event: the new activity row and the ticket it changed. */
export interface StreamEvent {
  activity: Activity;
  ticket: TicketSummary | null;
}

/** Event names the daemon sends with an id; `resync` is handled separately. */
export const ACTIVITY_KINDS = ['ticket.created', 'ticket.moved'] as const;

export interface ApiErrorBody {
  error: string;
  message: string;
}
