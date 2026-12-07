import type { BoardStation, Role, StationId, TicketSummary } from '$lib/api/types';

/**
 * The board's columns. Stations that share the work of one team share a column, to keep the board compact:
 * spec and design are the Spec column (the scout, planner and designer work it), dev is the Development
 * column (the backend and frontend work it side by side — one ticket, one job at a time, but either role),
 * review and security_review are the Review column.
 */
export interface BoardColumn {
  id: string;
  label: string;
  /** The stations whose tickets show in this column, in train order. */
  stations: StationId[];
  /** The roles that work this column; empty for the stations no agent works (backlog, approval, merge, done, cancelled). */
  roles: Role[];
}

export const BOARD_COLUMNS: readonly BoardColumn[] = [
  { id: 'backlog', label: 'Backlog', stations: ['backlog'], roles: [] },
  { id: 'spec', label: 'Spec', stations: ['spec', 'design'], roles: ['scout', 'planner', 'designer'] },
  { id: 'dev', label: 'Development', stations: ['dev'], roles: ['backend', 'frontend'] },
  { id: 'test', label: 'Test', stations: ['test'], roles: ['tester'] },
  {
    id: 'review',
    label: 'Review',
    stations: ['review', 'security_review'],
    roles: ['reviewer', 'security_reviewer'],
  },
  { id: 'awaiting_approval', label: 'Awaiting approval', stations: ['awaiting_approval'], roles: [] },
  { id: 'merge', label: 'Merge', stations: ['merge'], roles: [] },
  { id: 'done', label: 'Done', stations: ['done'], roles: [] },
  { id: 'cancelled', label: 'Cancelled', stations: ['cancelled'], roles: [] },
];

/** One column of the board as rendered: its tickets, oldest first per station, stations in train order. */
export interface ColumnView {
  column: BoardColumn;
  tickets: TicketSummary[];
  /** The label of each grouped station, for the tag on a card in a multi-station column. */
  stationLabels: Partial<Record<StationId, string>>;
}

/** Groups the stations of a board snapshot into the board's columns. Unknown stations are ignored. */
export function groupStations(stations: BoardStation[]): ColumnView[] {
  const byId = new Map(stations.map((station) => [station.id, station]));

  return BOARD_COLUMNS.map((column) => {
    const tickets: TicketSummary[] = [];
    const stationLabels: Partial<Record<StationId, string>> = {};

    for (const id of column.stations) {
      const station = byId.get(id);

      if (station) {
        tickets.push(...station.tickets);
        stationLabels[id] = station.label;
      }
    }

    return { column, tickets, stationLabels };
  });
}
