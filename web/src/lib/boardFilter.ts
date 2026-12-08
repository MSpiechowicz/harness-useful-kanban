import type { TicketSummary } from '$lib/api/types';
import type { ColumnView } from '$lib/columns';
import { ROLE_LABELS, STATE_LABELS } from '$lib/jobs';

/**
 * The board's filter, after GitHub Projects' "Filter by keyword or by field". Terms are separated by spaces and all
 * must hold. A plain word matches the title or `#id`; a field term is `field:value`:
 *
 * - `status:` the column or station, by id or label ("status:dev", "status:review")
 * - `role:` the role of the ticket's job ("role:backend")
 * - `state:` the state of the ticket's job ("state:running")
 * - `has:` `pr` or `job`
 *
 * A leading `-` negates a term ("-state:failed"). Values match by prefix, case ignored; quotes keep spaces in one
 * term ("status:\"awaiting approval\""). A field the board does not know is read as a plain word.
 */
export interface FilterTerm {
  field: 'text' | 'status' | 'role' | 'state' | 'has';
  value: string;
  negated: boolean;
}

const FIELDS = new Set(['status', 'role', 'state', 'has']);

/** Splits on spaces, keeping a quoted run as part of its term. */
function tokens(query: string): string[] {
  return query.match(/(?:[^\s"]+|"[^"]*"?)+/g) ?? [];
}

function normalize(value: string): string {
  return value.replaceAll('"', '').trim().toLowerCase();
}

export function parseFilter(query: string): FilterTerm[] {
  const terms: FilterTerm[] = [];

  for (const token of tokens(query)) {
    // A lone minus is a negation still being typed, not a word to look for.
    if (token === '-') {
      continue;
    }

    const negated = token.startsWith('-') && token.length > 1;
    const body = negated ? token.slice(1) : token;
    const colon = body.indexOf(':');
    const field = colon > 0 ? body.slice(0, colon).toLowerCase() : '';

    if (FIELDS.has(field)) {
      const value = normalize(body.slice(colon + 1));

      if (value !== '') {
        terms.push({ field: field as FilterTerm['field'], value, negated });
      }

      continue;
    }

    const value = normalize(body);

    if (value !== '') {
      terms.push({ field: 'text', value, negated });
    }
  }

  return terms;
}

/** True when the id or label starts with the value, ignoring case and treating `_` and spaces alike. */
function startsWith(candidates: (string | undefined)[], value: string): boolean {
  const wanted = value.replaceAll('_', ' ');

  return candidates.some((candidate) => candidate?.toLowerCase().replaceAll('_', ' ').startsWith(wanted));
}

function holds(term: FilterTerm, ticket: TicketSummary, view: ColumnView): boolean {
  switch (term.field) {
    case 'text':
      return ticket.title.toLowerCase().includes(term.value) || `#${ticket.id}` === term.value || `${ticket.id}` === term.value;
    case 'status':
      return startsWith([view.column.id, view.column.label, ticket.station, view.stationLabels[ticket.station]], term.value);
    case 'role':
      return ticket.job !== null && startsWith([ticket.job.role, ROLE_LABELS[ticket.job.role]], term.value);
    case 'state':
      return ticket.job !== null && startsWith([ticket.job.state, STATE_LABELS[ticket.job.state]], term.value);
    case 'has':
      if (term.value === 'pr') {
        return Boolean(ticket.pr);
      }

      if (term.value === 'job') {
        return ticket.job !== null;
      }

      return false;
  }
}

export function matchesFilter(ticket: TicketSummary, view: ColumnView, terms: FilterTerm[]): boolean {
  return terms.every((term) => holds(term, ticket, view) !== term.negated);
}

/** The columns with only the tickets the filter lets through; `total` keeps the column's full count. */
export function filterViews(views: ColumnView[], query: string): (ColumnView & { total: number })[] {
  const terms = parseFilter(query);

  return views.map((view) => ({
    ...view,
    total: view.tickets.length,
    tickets: terms.length === 0 ? view.tickets : view.tickets.filter((ticket) => matchesFilter(ticket, view, terms)),
  }));
}
