import type { BoardStation, JobEventNotice, SquadStatus, TicketSummary } from '$lib/api/types';

const WEEK_MS = 7 * 86_400_000;

function allTickets(stations: BoardStation[]): TicketSummary[] {
  return stations.flatMap((station) => station.tickets);
}

/** Tickets in Done whose last update is within the last 7 days: "done" has no timestamp of its own, so this is by last update. */
export function doneLastWeek(stations: BoardStation[], now: number): number {
  const done = stations.find((station) => station.id === 'done');

  return (done?.tickets ?? []).filter((ticket) => {
    const age = now - Date.parse(ticket.updated_at);

    return age >= 0 && age <= WEEK_MS;
  }).length;
}

/** The average review round of the tickets that have started one (round ≥ 1); null when none has. */
export function averageRound(stations: BoardStation[]): number | null {
  const rounds = allTickets(stations)
    .map((ticket) => ticket.round)
    .filter((round) => round >= 1);

  return rounds.length === 0 ? null : rounds.reduce((sum, round) => sum + round, 0) / rounds.length;
}

/** Done tickets as a share (0..1) of every ticket that was not cancelled; null on an empty board. */
export function doneShare(stations: BoardStation[]): number | null {
  const tickets = allTickets(stations).filter((ticket) => ticket.station !== 'cancelled');

  if (tickets.length === 0) {
    return null;
  }

  return tickets.filter((ticket) => ticket.station === 'done').length / tickets.length;
}

export interface SquadSummary {
  /** Seats with a job running. */
  engaged: number;
  seats: number;
  /** Jobs waiting for a seat. */
  queued: number;
}

export function squadSummary(squad: SquadStatus | null): SquadSummary | null {
  if (!squad) {
    return null;
  }

  const seats = squad.roles.flatMap((role) => role.seats);

  return {
    engaged: seats.filter((seat) => seat.job?.state === 'running').length,
    seats: seats.length,
    queued: squad.roles.reduce((sum, role) => sum + role.queued, 0),
  };
}

export type SquadState = 'active' | 'queued' | 'idle';

/** A role is ACTIVE while one of its seats runs a job, QUEUED while jobs wait for it, else IDLE. */
export function roleState(role: SquadStatus['roles'][number]): { state: SquadState; ticketId: number | null } {
  const running = role.seats.find((seat) => seat.job?.state === 'running');

  if (running?.job) {
    return { state: 'active', ticketId: running.job.ticket_id };
  }

  return { state: role.queued > 0 ? 'queued' : 'idle', ticketId: null };
}

/**
 * The tokens (input + output) and cost of the `usage` job events this client received since it started counting.
 * Events are not replayed by the daemon, so this is "since open", never a lifetime total; an event id is counted once.
 */
export class TokenTally {
  tokens = 0;
  costUsd = 0;
  events = 0;
  private seen = new Set<number>();

  add(event: JobEventNotice): void {
    if (event.data.type !== 'usage' || this.seen.has(event.id)) {
      return;
    }

    this.seen.add(event.id);
    this.tokens += event.data.input_tokens + event.data.output_tokens;
    this.costUsd += event.data.cost_usd ?? 0;
    this.events += 1;
  }
}

/** 1 840 000 → "1.84M", 12 300 → "12.3K"; small numbers as they are. */
export function compactNumber(value: number): string {
  if (value >= 1_000_000) {
    return `${trim(value / 1_000_000)}M`;
  }

  return value >= 1000 ? `${trim(value / 1000)}K` : String(Math.round(value));
}

function trim(value: number): string {
  return value >= 100 ? value.toFixed(0) : value.toFixed(value >= 10 ? 1 : 2).replace(/\.?0+$/, '');
}

/** One row of the system panel. */
export interface Metric {
  label: string;
  value: string;
  /** 0..1 when the number is a real share of something; no bar otherwise. */
  ratio?: number | null;
  title?: string;
}
