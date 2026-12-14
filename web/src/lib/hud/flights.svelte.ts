import { arcBetween, flightFrame, TOTAL_MS, type Arc, type FlightFrame, type NodeTone, type Point } from './reactorLayout';

export interface Debris extends Point {
  vx: number;
  vy: number;
  born: number;
  size: number;
}

export interface Flight {
  id: number;
  arc: Arc;
  toSector: number;
  tone: NodeTone;
  startedAt: number;
  elapsed: number;
  frame: FlightFrame;
  debris: Debris[];
  landed: boolean;
}

const MAX_FLIGHTS = 8;
const MAX_DEBRIS = 40;
const DEBRIS_LIFE_MS = 700;
const FLASH_MS = 1100;

/** Whether the user asked the system for less motion: a move then jumps instead of flying. */
export function reducedMotion(): boolean {
  return typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
}

/**
 * Runs the ticket transitions of the Reactor. One animation-frame loop serves every flight at once and stops by itself
 * when the last one has landed; `destroy` stops it and drops everything (unmount).
 */
export class FlightEngine {
  flights = $state.raw<Flight[]>([]);
  /** Sectors flashing after a landing, by index. */
  flashing = $state.raw<ReadonlySet<number>>(new Set());

  private raf = 0;
  private flashUntil = new Map<number, number>();
  private destroyed = false;

  /** Whether a ticket is in the air (its node is drawn by the flight, not by its sector). */
  isFlying(id: number): boolean {
    return this.flights.some((flight) => flight.id === id);
  }

  start(id: number, from: Point, to: Point, toSector: number, tone: NodeTone): void {
    if (this.destroyed || reducedMotion() || this.isFlying(id) || this.flights.length >= MAX_FLIGHTS) {
      return;
    }

    const startedAt = performance.now();

    this.flights = [
      ...this.flights,
      { id, arc: arcBetween(from, to), toSector, tone, startedAt, elapsed: 0, frame: flightFrame(0), debris: [], landed: false },
    ];

    if (this.raf === 0) {
      this.raf = requestAnimationFrame(this.tick);
    }
  }

  /**
   * Points the flights at the slots their tickets hold now: a later arrival can reflow the destination sector, and the
   * node must land where it will stay instead of jumping when the flight ends.
   */
  retarget(slots: ReadonlyMap<number, Point>): void {
    let changed = false;

    const next = this.flights.map((flight) => {
      const to = slots.get(flight.id);

      if (!to || (to.x === flight.arc.to.x && to.y === flight.arc.to.y)) {
        return flight;
      }

      changed = true;

      return { ...flight, arc: arcBetween(flight.arc.from, { x: to.x, y: to.y }) };
    });

    if (changed) {
      this.flights = next;
    }
  }

  private tick = (now: number): void => {
    this.raf = 0;

    if (this.destroyed) {
      return;
    }

    let flashChanged = false;

    const next: Flight[] = [];

    for (const flight of this.flights) {
      const elapsed = now - flight.startedAt;
      const frame = flightFrame(elapsed);

      if (frame.phase === 'done' || elapsed > TOTAL_MS + 200) {
        continue;
      }

      const debris = flight.debris.filter((piece) => now - piece.born < DEBRIS_LIFE_MS);

      if (frame.phase === 'flight' && debris.length < MAX_DEBRIS) {
        const at = this.at(flight, frame.along);

        // As the mockup: most frames shed one speck that drifts up to 15 units away and fades.
        if (Math.random() < 0.6 && frame.progress < 0.9) {
          debris.push({ x: at.x, y: at.y, vx: (Math.random() - 0.5) * 30, vy: (Math.random() - 0.5) * 30, born: now, size: 1.4 });
        }
      }

      if (frame.phase === 'land' && !flight.landed) {
        this.flashUntil.set(flight.toSector, now + FLASH_MS);
        flashChanged = true;
      }

      next.push({ ...flight, elapsed, frame, debris, landed: flight.landed || frame.phase === 'land' });
    }

    for (const [sector, until] of this.flashUntil) {
      if (until <= now) {
        this.flashUntil.delete(sector);
        flashChanged = true;
      }
    }

    this.flights = next;

    if (flashChanged) {
      this.flashing = new Set(this.flashUntil.keys());
    }

    if (next.length > 0 || this.flashUntil.size > 0) {
      this.raf = requestAnimationFrame(this.tick);
    }
  };

  private at(flight: Flight, t: number): Point {
    const u = 1 - t;
    const { from, control, to } = flight.arc;

    return {
      x: u * u * from.x + 2 * u * t * control.x + t * t * to.x,
      y: u * u * from.y + 2 * u * t * control.y + t * t * to.y,
    };
  }

  destroy(): void {
    this.destroyed = true;

    if (this.raf !== 0) {
      cancelAnimationFrame(this.raf);
      this.raf = 0;
    }

    this.flashUntil.clear();
    this.flights = [];
    this.flashing = new Set();
  }
}
