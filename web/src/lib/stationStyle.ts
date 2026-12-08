import type { StationId } from '$lib/api/types';
import { BOARD_COLUMNS } from '$lib/columns';

/** The id of the board column a station shows in; the column's style (icon and colour) is what the station wears. */
export function columnIdOf(station: StationId): string {
  return BOARD_COLUMNS.find((column) => column.stations.includes(station))?.id ?? station;
}
