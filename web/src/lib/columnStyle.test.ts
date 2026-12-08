import { describe, expect, it } from 'vitest';

import { BOARD_COLUMNS } from '$lib/columns';
import type { JobState } from '$lib/api/types';

import {
  COLUMN_COLORS,
  COLUMN_ICONS,
  DEFAULT_COLUMN_STYLES,
  columnIcon,
  columnStyle,
  isColumnColor,
  isColumnIcon,
  jobStateIcon,
} from './columnStyle';

describe('columnStyle', () => {
  it('gives every board column a default from the allowlists', () => {
    for (const column of BOARD_COLUMNS) {
      const style = columnStyle(column.id);

      expect(isColumnIcon(style.icon), `${column.id} icon`).toBe(true);
      expect(isColumnColor(style.color), `${column.id} colour`).toBe(true);
    }
  });

  it('uses the GitHub-Projects-like defaults: a hollow circle in the column colour', () => {
    expect(columnStyle('backlog')).toEqual({ icon: 'circle', color: 'gray' });
    expect(columnStyle('dev')).toEqual({ icon: 'circle', color: 'yellow' });
    expect(columnStyle('done')).toEqual({ icon: 'circle', color: 'green' });
    expect(DEFAULT_COLUMN_STYLES.merge).toEqual({ icon: 'circle', color: 'purple' });

    // Every column has a colour of its own.
    const colors = ['backlog', 'spec', 'dev', 'test', 'review', 'awaiting_approval', 'merge', 'done', 'cancelled'].map(
      (id) => columnStyle(id).color,
    );
    expect(new Set(colors).size).toBe(colors.length);
  });

  it('prefers the override of a column and keeps the default for the others', () => {
    const overrides = { dev: { icon: 'eye', color: 'blue' } };

    expect(columnStyle('dev', overrides)).toEqual({ icon: 'eye', color: 'blue' });
    expect(columnStyle('done', overrides)).toEqual({ icon: 'circle', color: 'green' });
  });

  it('falls back to the default per field when an override is outside the allowlists', () => {
    expect(columnStyle('dev', { dev: { icon: 'rocket', color: 'blue' } })).toEqual({ icon: 'circle', color: 'blue' });
    expect(columnStyle('dev', { dev: { icon: 'eye', color: 'magenta' } })).toEqual({ icon: 'eye', color: 'yellow' });
  });

  it('draws an unknown column as a gray circle', () => {
    expect(columnStyle('mystery')).toEqual({ icon: 'circle', color: 'gray' });
    expect(columnStyle('constructor')).toEqual({ icon: 'circle', color: 'gray' });
  });

  it('resolves icon names to components, with a circle for a name it does not know', () => {
    expect(columnIcon('eye')).toBe(COLUMN_ICONS.eye);
    expect(columnIcon('nope')).toBe(COLUMN_ICONS.circle);
    expect(COLUMN_COLORS).toHaveLength(9);
  });

  it('has an icon and a colour for every job state', () => {
    const states: JobState[] = ['queued', 'running', 'parked', 'done', 'failed', 'cancelled'];

    for (const state of states) {
      const style = jobStateIcon(state);

      expect(isColumnIcon(style.icon), state).toBe(true);
      expect(isColumnColor(style.color), state).toBe(true);
    }
  });
});
