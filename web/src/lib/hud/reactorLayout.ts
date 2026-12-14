import type { TicketSummary } from '$lib/api/types';
import { BOARD_COLUMNS } from '$lib/columns';

/**
 * The geometry of the Reactor, in the units of its 1000×1000 viewBox. Pure and deterministic: the same tickets always
 * land on the same slots, so a test can pin them and a move can be animated between two layouts.
 */
export const VIEW_SIZE = 1000;
export const CENTER = { x: 500, y: 500 };
/** The sector band: a thin ring near the rim, around a large core (the approved mockup's geometry). */
export const R_INNER = 318;
export const R_OUTER = 410;
/** The distance between two node centres along a row, so two diamonds never touch. */
export const NODE_PITCH = 30;
/** Of a sector's angle, the part nodes may use; the rest is padding against the sector walls. */
const USABLE_DEG = 29.8;
/** The gap between two sectors. */
export const SECTOR_GAP_DEG = 2.2;

/** One row up to this many tickets, two rows up to `TWO_ROW_MAX`, then three; past the capacity the rest is `+N`. */
export const ONE_ROW_MAX = 5;
export const TWO_ROW_MAX = 12;

const ROW_RADII: Record<1 | 2 | 3, number[]> = {
  1: [364],
  2: [344, 384],
  3: [334, 364, 394],
};

export interface Point {
  x: number;
  y: number;
}

export interface NodeSlot extends Point {
  id: number;
  row: number;
  /** The angle in degrees, clockwise from twelve o'clock. */
  angle: number;
}

export interface SectorLayout {
  index: number;
  columnId: string;
  /** Start and end angle in degrees, clockwise from twelve o'clock, gap excluded. */
  start: number;
  end: number;
  mid: number;
  count: number;
  rows: number;
  nodes: NodeSlot[];
  /** Tickets that did not fit; the focus panel lists them. */
  overflow: number;
}

export const SECTOR_COUNT = BOARD_COLUMNS.length;
const SECTOR_DEG = 360 / SECTOR_COUNT;

/** The point at `angle` degrees (clockwise from the top) on a circle of `radius` around the core. */
export function polar(radius: number, angle: number): Point {
  const radians = (angle * Math.PI) / 180;

  return { x: CENTER.x + radius * Math.sin(radians), y: CENTER.y - radius * Math.cos(radians) };
}

/** How many nodes one row at `radius` holds without two getting closer than `NODE_PITCH`. */
export function rowCapacity(radius: number): number {
  return Math.floor((radius * ((USABLE_DEG * Math.PI) / 180)) / NODE_PITCH);
}

/** The rows a sector of `count` tickets uses. */
export function rowsFor(count: number): 1 | 2 | 3 {
  if (count <= ONE_ROW_MAX) {
    return 1;
  }

  return count <= TWO_ROW_MAX ? 2 : 3;
}

/** The most nodes a sector shows (three full rows); the rest is overflow. */
export const MAX_NODES = ROW_RADII[3].reduce((sum, radius) => sum + rowCapacity(radius), 0);

/** Splits `count` nodes over rows of the given capacities: evenly, pushing what a short inner row cannot hold outward. */
export function splitRows(count: number, capacities: number[]): number[] {
  const rows = capacities.length;
  const base = Math.floor(count / rows);
  const extra = count - base * rows;
  // The remainder goes to the outer rows, which are longer.
  const sizes = capacities.map((_, row) => base + (row >= rows - extra ? 1 : 0));

  for (let row = 0; row < rows; row += 1) {
    if (sizes[row] > capacities[row]) {
      const spill = sizes[row] - capacities[row];

      sizes[row] = capacities[row];

      if (row + 1 < rows) {
        sizes[row + 1] += spill;
      }
    }
  }

  return sizes;
}

/** Places one sector's tickets (ids, in order). Never returns two slots closer than `NODE_PITCH`. */
export function layoutSector(index: number, ids: number[]): SectorLayout {
  const start = index * SECTOR_DEG + SECTOR_GAP_DEG / 2;
  const end = (index + 1) * SECTOR_DEG - SECTOR_GAP_DEG / 2;
  const mid = (start + end) / 2;
  const shown = Math.min(ids.length, MAX_NODES);
  const rows = rowsFor(shown);
  const radii = ROW_RADII[rows];
  const sizes = splitRows(shown, radii.map(rowCapacity));
  const nodes: NodeSlot[] = [];
  let cursor = 0;

  radii.forEach((radius, row) => {
    const inRow = sizes[row];
    // Spread evenly over the usable angle, as the mockup does: each node mid-way in its share of the sector.
    const step = USABLE_DEG / Math.max(inRow, 1);

    for (let slot = 0; slot < inRow; slot += 1) {
      const angle = mid + (slot - (inRow - 1) / 2) * step;

      nodes.push({ id: ids[cursor], row, angle, ...polar(radius, angle) });
      cursor += 1;
    }
  });

  return {
    index,
    columnId: BOARD_COLUMNS[index].id,
    start,
    end,
    mid,
    count: ids.length,
    rows,
    nodes,
    overflow: ids.length - shown,
  };
}

/** The nine sectors, one per board column in `BOARD_COLUMNS` order, from the tickets of each column. */
export function layoutReactor(columns: { tickets: { id: number }[] }[]): SectorLayout[] {
  return BOARD_COLUMNS.map((_, index) =>
    layoutSector(
      index,
      (columns[index]?.tickets ?? []).map((ticket) => ticket.id),
    ),
  );
}

/** The slot of every shown ticket, with the sector it sits in. */
export function slotsById(sectors: SectorLayout[]): Map<number, NodeSlot & { sector: number }> {
  const slots = new Map<number, NodeSlot & { sector: number }>();

  for (const sector of sectors) {
    for (const node of sector.nodes) {
      slots.set(node.id, { ...node, sector: sector.index });
    }
  }

  return slots;
}

/** The SVG path of a ring sector (an annular wedge) between two radii. */
export function sectorPath(start: number, end: number, inner = R_INNER, outer = R_OUTER): string {
  const a = polar(outer, start);
  const b = polar(outer, end);
  const c = polar(inner, end);
  const d = polar(inner, start);
  const large = end - start > 180 ? 1 : 0;
  const f = (n: number): string => n.toFixed(2);

  return `M${f(a.x)} ${f(a.y)}A${outer} ${outer} 0 ${large} 1 ${f(b.x)} ${f(b.y)}L${f(c.x)} ${f(c.y)}A${inner} ${inner} 0 ${large} 0 ${f(d.x)} ${f(d.y)}Z`;
}

/**
 * The path text follows for a sector's label: along the outer edge, left to right for the upper half and flipped for
 * the lower half so the text is never upside down.
 */
export function labelPath(start: number, end: number, mid: number): string {
  const upper = Math.cos((mid * Math.PI) / 180) >= 0;
  // A flipped label hangs inward from its baseline, so its baseline sits further out.
  const radius = upper ? R_OUTER + 14 : R_OUTER + 26;
  const [from, to] = upper ? [start, end] : [end, start];
  const a = polar(radius, from);
  const b = polar(radius, to);
  const f = (n: number): string => n.toFixed(2);

  return `M${f(a.x)} ${f(a.y)}A${radius} ${radius} 0 0 ${upper ? 1 : 0} ${f(b.x)} ${f(b.y)}`;
}

/** A quadratic curve: `control` pulls it away from the straight line. */
export interface Arc {
  from: Point;
  control: Point;
  to: Point;
}

/** The flight path between two slots: a quadratic curve whose control point is the midpoint pulled toward the core. */
export function arcBetween(from: Point, to: Point, pull = 0.65): Arc {
  const mid = { x: (from.x + to.x) / 2, y: (from.y + to.y) / 2 };

  return {
    from,
    to,
    control: { x: mid.x + (CENTER.x - mid.x) * pull, y: mid.y + (CENTER.y - mid.y) * pull },
  };
}

/** The point at `t` (0..1) on an arc. */
export function pointOnArc(arc: Arc, t: number): Point {
  const u = 1 - t;

  return {
    x: u * u * arc.from.x + 2 * u * t * arc.control.x + t * t * arc.to.x,
    y: u * u * arc.from.y + 2 * u * t * arc.control.y + t * t * arc.to.y,
  };
}

/** The SVG path of the arc between two parameters; the comet tail and the guide curve use it. */
export function arcPath(arc: Arc, t0 = 0, t1 = 1): string {
  const a = pointOnArc(arc, t0);
  const b = pointOnArc(arc, t1);
  // The sub-curve of a quadratic between t0 and t1 is a quadratic with this control point.
  const tm = (t0 + t1) / 2;
  const m = pointOnArc(arc, tm);
  const control = { x: 2 * m.x - (a.x + b.x) / 2, y: 2 * m.y - (a.y + b.y) / 2 };
  const f = (n: number): string => n.toFixed(2);

  return `M${f(a.x)} ${f(a.y)}Q${f(control.x)} ${f(control.y)} ${f(b.x)} ${f(b.y)}`;
}

export function easeInOut(t: number): number {
  const x = Math.min(1, Math.max(0, t));

  return x < 0.5 ? 4 * x * x * x : 1 - (-2 * x + 2) ** 3 / 2;
}

export function easeOut(t: number): number {
  const x = Math.min(1, Math.max(0, t));

  return 1 - (1 - x) ** 3;
}

/** The phases of a transition, in milliseconds. */
export const LOCK_MS = 380;
export const LIFT_MS = 240;
export const FLIGHT_MS = 1350;
/** Long enough for the mockup's two landing bursts (the second starts 140 ms in) to play out. */
export const LAND_MS = 900;
export const TOTAL_MS = LOCK_MS + LIFT_MS + FLIGHT_MS + LAND_MS;

export type FlightPhase = 'lock' | 'lift' | 'flight' | 'land' | 'done';

export interface FlightFrame {
  phase: FlightPhase;
  /** Progress through the current phase, 0..1. */
  progress: number;
  /** Where along the arc the node is, 0..1 (eased during the flight only). */
  along: number;
}

/** What a transition looks like `elapsed` ms after it started. */
export function flightFrame(elapsed: number): FlightFrame {
  if (elapsed < LOCK_MS) {
    return { phase: 'lock', progress: elapsed / LOCK_MS, along: 0 };
  }
  if (elapsed < LOCK_MS + LIFT_MS) {
    return { phase: 'lift', progress: (elapsed - LOCK_MS) / LIFT_MS, along: 0 };
  }

  const flown = elapsed - LOCK_MS - LIFT_MS;

  if (flown < FLIGHT_MS) {
    return { phase: 'flight', progress: flown / FLIGHT_MS, along: easeInOut(flown / FLIGHT_MS) };
  }
  if (flown < FLIGHT_MS + LAND_MS) {
    return { phase: 'land', progress: (flown - FLIGHT_MS) / LAND_MS, along: 1 };
  }

  return { phase: 'done', progress: 1, along: 1 };
}

export type NodeTone = 'running' | 'queued' | 'waiting' | 'failed' | 'done' | 'cancelled' | 'idle';

/**
 * How a ticket's node is drawn, as in the approved mockup: a running job glows, a queued or parked one is outlined amber,
 * a failed one red, done and cancelled tickets are dimmed (cancelled with a red cast); everything else is plain cyan.
 */
export function nodeTone(ticket: Pick<TicketSummary, 'station' | 'job'>): NodeTone {
  if (ticket.station === 'done') {
    return 'done';
  }
  if (ticket.station === 'cancelled') {
    return 'cancelled';
  }

  switch (ticket.job?.state) {
    case 'running':
      return 'running';
    case 'queued':
      return 'queued';
    case 'parked':
      return 'waiting';
    case 'failed':
      return 'failed';
    default:
      return 'idle';
  }
}
