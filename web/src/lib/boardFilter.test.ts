import { describe, expect, it } from 'vitest';

import { filterViews } from '$lib/boardFilter';
import { groupStations } from '$lib/columns';
import { badge, job, snapshot, ticket } from '$lib/testing/fixtures';

const views = groupStations(
  snapshot([
    ticket(1, 'backlog', { title: 'Fix login timeout' }),
    ticket(2, 'dev', { title: 'Add dark mode', job: badge(job(1, { role: 'frontend', state: 'running' })) }),
    ticket(3, 'review', { title: 'Login audit', job: badge(job(2, { role: 'reviewer', state: 'failed' })) }),
    ticket(4, 'security_review', { title: 'Token rotation', pr: { number: 7, url: 'https://example.test/pr/7' } }),
    ticket(12, 'awaiting_approval', { title: 'Ship it' }),
  ]).stations,
);

function shown(query: string): number[] {
  return filterViews(views, query).flatMap((view) => view.tickets.map((candidate) => candidate.id));
}

describe('board filter', () => {
  it('shows every ticket without a query', () => {
    expect(shown('')).toEqual([1, 2, 3, 4, 12]);
    expect(shown('   ')).toEqual([1, 2, 3, 4, 12]);
  });

  it('matches words in the title, ignoring case, and every word must match', () => {
    expect(shown('login')).toEqual([1, 3]);
    expect(shown('LOGIN audit')).toEqual([3]);
  });

  it('matches a ticket by its number, with or without #', () => {
    expect(shown('#12')).toEqual([12]);
    expect(shown('2')).toEqual([2]);
  });

  it('filters by column or station, by id or label, with quotes for spaces', () => {
    expect(shown('status:dev')).toEqual([2]);
    expect(shown('status:review')).toEqual([3, 4]);
    expect(shown('status:security')).toEqual([4]);
    expect(shown('status:"awaiting approval"')).toEqual([12]);
  });

  it('filters by the role and state of the job, and by what a ticket has', () => {
    expect(shown('role:front')).toEqual([2]);
    expect(shown('state:failed')).toEqual([3]);
    expect(shown('has:job')).toEqual([2, 3]);
    expect(shown('has:pr')).toEqual([4]);
  });

  it('negates a term with a leading minus', () => {
    expect(shown('-has:job')).toEqual([1, 4, 12]);
    expect(shown('login -status:backlog')).toEqual([3]);
    expect(shown('-')).toEqual([1, 2, 3, 4, 12]);
  });

  it('reads an unknown field as a plain word, and keeps the column totals', () => {
    expect(shown('owner:me')).toEqual([]);
    expect(filterViews(views, 'login').find((view) => view.column.id === 'review')?.total).toBe(2);
  });
});
