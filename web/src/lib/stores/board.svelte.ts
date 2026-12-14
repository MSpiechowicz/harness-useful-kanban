import { api } from '$lib/api/client';
import { connectEvents, type StreamStatus } from '$lib/api/events';
import type { BoardStation, StreamEvent, TicketSummary } from '$lib/api/types';

import { jobEvents } from './jobEvents.svelte';
import { prChecks } from './prChecks';
import { queue } from './queue.svelte';

export interface BoardState {
  stations: BoardStation[];
  /** The id of the newest activity row applied. */
  cursor: number;
}

export function findTicket(stations: BoardStation[], id: number): TicketSummary | undefined {
  for (const station of stations) {
    const ticket = station.tickets.find((candidate) => candidate.id === id);

    if (ticket) {
      return ticket;
    }
  }

  return undefined;
}

/**
 * Puts a ticket in the column it belongs to, oldest first. A copy older than the one already shown is
 * ignored, so a slow response cannot undo a newer event. A station the board does not know is ignored.
 */
export function upsertTicket(stations: BoardStation[], ticket: TicketSummary): BoardStation[] {
  const current = findTicket(stations, ticket.id);

  if (current && Date.parse(current.updated_at) > Date.parse(ticket.updated_at)) {
    return stations;
  }
  if (!stations.some((station) => station.id === ticket.station)) {
    return stations;
  }

  return stations.map((station) => {
    const others = station.tickets.filter((candidate) => candidate.id !== ticket.id);

    if (station.id === ticket.station) {
      return { ...station, tickets: [...others, ticket].sort((a, b) => a.id - b.id) };
    }
    if (others.length !== station.tickets.length) {
      return { ...station, tickets: others };
    }

    return station;
  });
}

/**
 * Applies one stream event. Events arrive in id order on a single stream, so an id at or below the cursor
 * is a replay or a duplicate and changes nothing.
 */
export function applyEvent(state: BoardState, event: StreamEvent): BoardState {
  if (event.activity.id <= state.cursor) {
    return state;
  }

  const stations = event.ticket ? upsertTicket(state.stations, event.ticket) : state.stations;

  return { stations, cursor: event.activity.id };
}

/** Whether an event can change why a job waits: a job moved, or the squad (seats, harness, runtime) was edited. */
function changesQueue(kind: string): boolean {
  return kind.startsWith('job.') || kind === 'squad.updated';
}

export type ActivityListener = (event: StreamEvent) => void;

class BoardStore {
  stations = $state.raw<BoardStation[]>([]);
  cursor = $state(0);
  loaded = $state(false);
  status = $state<StreamStatus>('connecting');
  private listeners = new Set<ActivityListener>();

  find(id: number): TicketSummary | undefined {
    return findTicket(this.stations, id);
  }

  async load(): Promise<void> {
    const snapshot = await api.board();

    this.stations = snapshot.stations;
    this.cursor = snapshot.cursor;
    this.loaded = true;
  }

  /** Calls `listener` with every new activity event of the stream (a replay or duplicate is skipped); returns a function that stops it. */
  onActivity(listener: ActivityListener): () => void {
    this.listeners.add(listener);

    return () => {
      this.listeners.delete(listener);
    };
  }

  apply(event: StreamEvent): void {
    const fresh = event.activity.id > this.cursor;
    const next = applyEvent({ stations: this.stations, cursor: this.cursor }, event);

    this.stations = next.stations;
    this.cursor = next.cursor;

    if (fresh) {
      for (const listener of [...this.listeners]) {
        listener(event);
      }
    }
  }

  /** Shows a ticket the user just created or moved without waiting for its event. */
  upsert(ticket: TicketSummary): void {
    this.stations = upsertTicket(this.stations, ticket);
  }

  reset(): void {
    this.stations = [];
    this.cursor = 0;
    this.loaded = false;
    this.status = 'connecting';
    prChecks.clear();
    queue.reset();
  }

  /** Starts the live connection; returns a function that stops it. */
  connect(): () => void {
    return connectEvents({
      prepare: async () => {
        await this.load();

        // After the board, so a refused sign-in is the board's answer; and not awaited, so a slow or failing
        // queue never holds the board back (it keeps its last reasons on an error).
        void queue.load();
      },
      cursor: () => this.cursor,
      onEvent: (event) => {
        this.apply(event);

        if (changesQueue(event.activity.kind)) {
          queue.refresh();
        }
      },
      onRunners: () => queue.refresh(),
      onJobEvent: (event) => jobEvents.publish(event),
      onOpen: () => jobEvents.reset(),
      onStatus: (status) => {
        this.status = status;
      },
    });
  }
}

export const board = new BoardStore();
