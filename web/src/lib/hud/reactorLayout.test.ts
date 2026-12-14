import { describe, expect, it } from 'vitest';

import { BOARD_COLUMNS } from '$lib/columns';
import { badge, job, ticket } from '$lib/testing/fixtures';

import {
  arcBetween,
  CENTER,
  easeInOut,
  flightFrame,
  layoutReactor,
  layoutSector,
  MAX_NODES,
  NODE_PITCH,
  nodeTone,
  ONE_ROW_MAX,
  pointOnArc,
  rowCapacity,
  rowsFor,
  splitRows,
  TOTAL_MS,
  TWO_ROW_MAX,
} from './reactorLayout';

const ids = (n: number): number[] => Array.from({ length: n }, (_, i) => i + 1);

function minDistance(points: { x: number; y: number }[]): number {
  let min = Infinity;

  for (let i = 0; i < points.length; i += 1) {
    for (let j = i + 1; j < points.length; j += 1) {
      min = Math.min(min, Math.hypot(points[i].x - points[j].x, points[i].y - points[j].y));
    }
  }

  return min;
}

describe('layoutReactor', () => {
  it('has one sector per board column, in order', () => {
    const sectors = layoutReactor([]);

    expect(sectors.map((sector) => sector.columnId)).toEqual(BOARD_COLUMNS.map((column) => column.id));
    expect(sectors).toHaveLength(9);
    expect(sectors.every((sector, i) => sector.index === i && sector.count === 0 && sector.nodes.length === 0)).toBe(true);
  });

  it('puts each column\'s tickets in its own sector', () => {
    const columns = BOARD_COLUMNS.map((_, i) => ({ tickets: i === 2 ? [{ id: 7 }, { id: 8 }] : [] }));
    const sectors = layoutReactor(columns);

    expect(sectors[2].nodes.map((node) => node.id)).toEqual([7, 8]);
    expect(sectors[2].count).toBe(2);
    expect(sectors[3].count).toBe(0);
  });

  it('is deterministic', () => {
    expect(layoutSector(4, ids(9))).toEqual(layoutSector(4, ids(9)));
  });

  it('keeps every node inside its sector angle', () => {
    for (const n of [1, 5, 12, 18]) {
      const sector = layoutSector(5, ids(n));

      for (const node of sector.nodes) {
        expect(node.angle).toBeGreaterThan(sector.start);
        expect(node.angle).toBeLessThan(sector.end);
      }
    }
  });
});

describe('crowding', () => {
  it('uses one row up to 5 tickets, two up to 12, then three', () => {
    expect(rowsFor(0)).toBe(1);
    expect(rowsFor(ONE_ROW_MAX)).toBe(1);
    expect(rowsFor(ONE_ROW_MAX + 1)).toBe(2);
    expect(rowsFor(TWO_ROW_MAX)).toBe(2);
    expect(rowsFor(TWO_ROW_MAX + 1)).toBe(3);

    expect(layoutSector(0, ids(5)).rows).toBe(1);
    expect(layoutSector(0, ids(6)).rows).toBe(2);
    expect(layoutSector(0, ids(12)).rows).toBe(2);
    expect(layoutSector(0, ids(13)).rows).toBe(3);
  });

  it('fits the row thresholds in its rows', () => {
    expect(rowCapacity(325)).toBeGreaterThanOrEqual(ONE_ROW_MAX);
    expect(layoutSector(0, ids(TWO_ROW_MAX)).overflow).toBe(0);
    expect(layoutSector(0, ids(TWO_ROW_MAX + 1)).overflow).toBe(0);
    expect(MAX_NODES).toBeGreaterThanOrEqual(TWO_ROW_MAX + 1);
  });

  it('never lets two nodes closer than the pitch, at any count', () => {
    for (let n = 0; n <= MAX_NODES + 10; n += 1) {
      const sector = layoutSector(3, ids(n));

      if (sector.nodes.length > 1) {
        expect(minDistance(sector.nodes)).toBeGreaterThanOrEqual(NODE_PITCH - 0.01);
      }
    }
  });

  it('shows what fits and counts the rest as overflow', () => {
    expect(layoutSector(0, ids(MAX_NODES)).overflow).toBe(0);

    const crowded = layoutSector(0, ids(MAX_NODES + 7));

    expect(crowded.nodes).toHaveLength(MAX_NODES);
    expect(crowded.overflow).toBe(7);
    expect(crowded.count).toBe(MAX_NODES + 7);
  });

  it('pushes the surplus of a short inner row outward', () => {
    expect(splitRows(18, [5, 6, 7])).toEqual([5, 6, 7]);
    expect(splitRows(13, [5, 6, 7]).reduce((a, b) => a + b, 0)).toBe(13);
    expect(splitRows(6, [5, 6]).every((size, row) => size <= [5, 6][row])).toBe(true);
  });
});

describe('transition helpers', () => {
  it('pulls the curve toward the core', () => {
    const from = { x: 500, y: 100 };
    const to = { x: 900, y: 500 };
    const arc = arcBetween(from, to);
    const mid = { x: 700, y: 300 };

    expect(Math.hypot(arc.control.x - CENTER.x, arc.control.y - CENTER.y)).toBeLessThan(Math.hypot(mid.x - CENTER.x, mid.y - CENTER.y));
  });

  it('starts and ends on the slots', () => {
    const arc = arcBetween({ x: 10, y: 20 }, { x: 800, y: 600 });

    expect(pointOnArc(arc, 0)).toEqual({ x: 10, y: 20 });
    expect(pointOnArc(arc, 1)).toEqual({ x: 800, y: 600 });
  });

  it('eases in and out within 0..1', () => {
    expect(easeInOut(0)).toBe(0);
    expect(easeInOut(1)).toBe(1);
    expect(easeInOut(0.5)).toBeCloseTo(0.5);
    expect(easeInOut(0.1)).toBeLessThan(0.1);
    expect(easeInOut(-1)).toBe(0);
    expect(easeInOut(3)).toBe(1);
  });

  it('runs lock, lift, flight, land in order in about three seconds', () => {
    expect(flightFrame(0).phase).toBe('lock');
    expect(flightFrame(400).phase).toBe('lift');
    expect(flightFrame(700).phase).toBe('flight');
    expect(flightFrame(700).along).toBeGreaterThanOrEqual(0);
    expect(flightFrame(1900).along).toBeGreaterThan(0.9);
    expect(flightFrame(2200).phase).toBe('land');
    expect(flightFrame(2800).phase).toBe('land');
    expect(flightFrame(TOTAL_MS).phase).toBe('done');
    expect(TOTAL_MS).toBeGreaterThan(1900);
    expect(TOTAL_MS).toBeLessThan(3000);
  });
});

describe('nodeTone', () => {
  it('maps job and station to a tone', () => {
    expect(nodeTone(ticket(1, 'dev', { job: badge(job(1, { state: 'running' })) }))).toBe('running');
    expect(nodeTone(ticket(1, 'dev', { job: badge(job(1, { state: 'queued' })) }))).toBe('queued');
    expect(nodeTone(ticket(1, 'awaiting_approval'))).toBe('idle');
    expect(nodeTone(ticket(1, 'dev', { job: badge(job(1, { state: 'parked' })) }))).toBe('waiting');
    expect(nodeTone(ticket(1, 'done', { job: badge(job(1, { state: 'running' })) }))).toBe('done');
    expect(nodeTone(ticket(1, 'cancelled'))).toBe('cancelled');
    expect(nodeTone(ticket(1, 'dev'))).toBe('idle');
  });
});
