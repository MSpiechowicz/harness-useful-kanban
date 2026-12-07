/**
 * Where an arrow key moves focus on the board. `columns` holds the ticket ids of each column, top to bottom.
 * Up and down stay in the column; left and right jump to the nearest column with cards, keeping the row
 * (or the last card when that column is shorter). Returns null when the key goes nowhere.
 */
export function nextTicketId(columns: number[][], current: number, key: string): number | null {
  const column = columns.findIndex((ids) => ids.includes(current));

  if (column === -1) {
    return null;
  }

  const row = columns[column].indexOf(current);

  switch (key) {
    case 'ArrowDown':
      return columns[column][row + 1] ?? null;
    case 'ArrowUp':
      return columns[column][row - 1] ?? null;
    case 'ArrowRight':
      return neighbourColumnTicket(columns, column, row, 1);
    case 'ArrowLeft':
      return neighbourColumnTicket(columns, column, row, -1);
    default:
      return null;
  }
}

function neighbourColumnTicket(columns: number[][], column: number, row: number, step: 1 | -1): number | null {
  for (let index = column + step; index >= 0 && index < columns.length; index += step) {
    const ids = columns[index];

    if (ids.length > 0) {
      return ids[Math.min(row, ids.length - 1)];
    }
  }

  return null;
}
