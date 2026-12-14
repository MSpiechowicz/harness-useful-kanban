import { describe, expect, it } from 'vitest';

import type { JobEventNotice } from '$lib/api/types';
import { job, snapshot, squadStatus, ticket } from '$lib/testing/fixtures';

import { averageRound, compactNumber, doneLastWeek, doneShare, roleState, squadSummary, TokenTally } from './metrics';

const NOW = Date.parse('2026-12-14T12:00:00Z');
const board = snapshot(
  [
    ticket(1, 'done', { updated_at: '2026-12-13T12:00:00Z', round: 2 }),
    ticket(2, 'done', { updated_at: '2026-11-01T12:00:00Z', round: 1 }),
    ticket(3, 'dev', { round: 0 }),
    ticket(4, 'cancelled', { round: 3 }),
  ],
  4,
).stations;

describe('board metrics', () => {
  it('counts the tickets done in the last 7 days by last update', () => {
    expect(doneLastWeek(board, NOW)).toBe(1);
  });

  it('averages the rounds of tickets that started one', () => {
    expect(averageRound(board)).toBeCloseTo(2);
    expect(averageRound(snapshot([ticket(1, 'dev')], 1).stations)).toBeNull();
  });

  it('shares done over non-cancelled, null when empty', () => {
    expect(doneShare(board)).toBeCloseTo(2 / 3);
    expect(doneShare(snapshot([], 0).stations)).toBeNull();
  });
});

describe('squad metrics', () => {
  const squad = squadStatus();

  it('summarises engaged seats and queued jobs, null without a squad', () => {
    expect(squadSummary(null)).toBeNull();

    const running = { ...squad, roles: squad.roles.map((role, i) => (i === 0 ? { ...role, queued: 2, seats: [{ id: 's', job: job(9, { state: 'running', ticket_id: 5 }) }] } : role)) };
    const summary = squadSummary(running)!;

    expect(summary.engaged).toBe(1);
    expect(summary.queued).toBe(2);
    expect(summary.seats).toBeGreaterThanOrEqual(1);
    expect(roleState(running.roles[0])).toEqual({ state: 'active', ticketId: 5 });
  });

  it('is queued when jobs wait and idle otherwise', () => {
    const [role] = squad.roles;

    expect(roleState({ ...role, seats: [], queued: 1 }).state).toBe('queued');
    expect(roleState({ ...role, seats: [], queued: 0 }).state).toBe('idle');
  });
});

describe('TokenTally', () => {
  const usage = (id: number, input: number, output: number, cost?: number): JobEventNotice => ({
    id,
    job_id: 1,
    ticket_id: 1,
    at: '2026-12-14T12:00:00Z',
    kind: 'usage',
    data: { type: 'usage', input_tokens: input, output_tokens: output, cost_usd: cost },
  });

  it('sums usage events once each and ignores the rest', () => {
    const tally = new TokenTally();

    tally.add(usage(1, 100, 50, 0.5));
    tally.add(usage(1, 100, 50, 0.5));
    tally.add(usage(2, 10, 5));
    tally.add({ ...usage(3, 0, 0), kind: 'progress', data: { type: 'progress', text: 'x' } });

    expect(tally.tokens).toBe(165);
    expect(tally.costUsd).toBeCloseTo(0.5);
    expect(tally.events).toBe(2);
  });
});

describe('compactNumber', () => {
  it('shortens thousands and millions', () => {
    expect(compactNumber(0)).toBe('0');
    expect(compactNumber(950)).toBe('950');
    expect(compactNumber(12_300)).toBe('12.3K');
    expect(compactNumber(1_840_000)).toBe('1.84M');
  });
});
