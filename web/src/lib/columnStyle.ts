import type { LucideIcon } from '@lucide/svelte';
import Archive from '@lucide/svelte/icons/archive';
import CircleCheckBig from '@lucide/svelte/icons/circle-check-big';
import CircleCheck from '@lucide/svelte/icons/circle-check';
import CircleDashed from '@lucide/svelte/icons/circle-dashed';
import CircleDotDashed from '@lucide/svelte/icons/circle-dot-dashed';
import CircleDot from '@lucide/svelte/icons/circle-dot';
import CircleEllipsis from '@lucide/svelte/icons/circle-ellipsis';
import CirclePause from '@lucide/svelte/icons/circle-pause';
import CirclePlay from '@lucide/svelte/icons/circle-play';
import CircleQuestionMark from '@lucide/svelte/icons/circle-question-mark';
import CircleSlash from '@lucide/svelte/icons/circle-slash';
import CircleStop from '@lucide/svelte/icons/circle-stop';
import CircleX from '@lucide/svelte/icons/circle-x';
import Circle from '@lucide/svelte/icons/circle';
import Code from '@lucide/svelte/icons/code';
import Eye from '@lucide/svelte/icons/eye';
import FlaskConical from '@lucide/svelte/icons/flask-conical';
import GitMerge from '@lucide/svelte/icons/git-merge';
import GitPullRequest from '@lucide/svelte/icons/git-pull-request';
import Inbox from '@lucide/svelte/icons/inbox';
import PencilRuler from '@lucide/svelte/icons/pencil-ruler';
import ShieldCheck from '@lucide/svelte/icons/shield-check';

import type { ColumnStyle, JobState, StationId } from '$lib/api/types';

export type IconComponent = LucideIcon;

/*
 * The icon and colour allowlists mirror the daemon's (`ColumnStyle` validation in crates/daemon/src/model.rs): the
 * daemon refuses a preferences update naming anything outside them, so keep both sides in step.
 */

/** Icon name on the wire to its component; the key order is the order the editor lists them in. */
export const COLUMN_ICONS = {
  circle: Circle,
  'circle-dashed': CircleDashed,
  'circle-dot': CircleDot,
  'circle-dot-dashed': CircleDotDashed,
  'circle-check': CircleCheck,
  'circle-check-big': CircleCheckBig,
  'circle-x': CircleX,
  'circle-slash': CircleSlash,
  'circle-pause': CirclePause,
  'circle-play': CirclePlay,
  'circle-stop': CircleStop,
  'circle-ellipsis': CircleEllipsis,
  'circle-question-mark': CircleQuestionMark,
  'git-pull-request': GitPullRequest,
  'git-merge': GitMerge,
  eye: Eye,
  'shield-check': ShieldCheck,
  'flask-conical': FlaskConical,
  code: Code,
  'pencil-ruler': PencilRuler,
  inbox: Inbox,
  archive: Archive,
} as const satisfies Record<string, IconComponent>;

export type ColumnIconName = keyof typeof COLUMN_ICONS;

export const COLUMN_ICON_NAMES = Object.keys(COLUMN_ICONS) as ColumnIconName[];

export const COLUMN_COLORS = ['gray', 'blue', 'teal', 'green', 'yellow', 'orange', 'red', 'pink', 'purple'] as const;

export type ColumnColor = (typeof COLUMN_COLORS)[number];

/**
 * What an unstyled column looks like: GitHub Projects' status circles, a hollow circle in the column's colour. The
 * cards in a column carry the ticket's own state icon instead (`ticketStateIcon`), so the two never repeat each other.
 */
export const DEFAULT_COLUMN_STYLES: Record<StationId, ColumnStyle> = {
  backlog: { icon: 'circle', color: 'gray' },
  spec: { icon: 'circle', color: 'teal' },
  design: { icon: 'circle', color: 'teal' },
  dev: { icon: 'circle', color: 'yellow' },
  test: { icon: 'circle', color: 'orange' },
  review: { icon: 'circle', color: 'blue' },
  security_review: { icon: 'circle', color: 'blue' },
  awaiting_approval: { icon: 'circle', color: 'pink' },
  merge: { icon: 'circle', color: 'purple' },
  done: { icon: 'circle', color: 'green' },
  cancelled: { icon: 'circle', color: 'red' },
};

const FALLBACK_STYLE: ColumnStyle = { icon: 'circle', color: 'gray' };

export function isColumnIcon(name: string): name is ColumnIconName {
  return Object.hasOwn(COLUMN_ICONS, name);
}

export function isColumnColor(color: string): color is ColumnColor {
  return (COLUMN_COLORS as readonly string[]).includes(color);
}

/** A station's style: the user's override where it is valid, the default otherwise (a half-valid override counts per field). */
export function columnStyle(id: string, overrides: Record<string, ColumnStyle> = {}): ColumnStyle {
  const base = Object.hasOwn(DEFAULT_COLUMN_STYLES, id) ? DEFAULT_COLUMN_STYLES[id as StationId] : FALLBACK_STYLE;
  const override = Object.hasOwn(overrides, id) ? overrides[id] : undefined;

  return {
    icon: override && isColumnIcon(override.icon) ? override.icon : base.icon,
    color: override && isColumnColor(override.color) ? override.color : base.color,
  };
}

/** A readable name for an icon or colour from the allowlists: `circle-dot-dashed` becomes "Circle dot dashed". */
export function styleLabel(name: string): string {
  const words = name.replaceAll('-', ' ');

  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** The icon component for a wire name; the generic circle for a name outside the allowlist. */
export function columnIcon(name: string): IconComponent {
  return isColumnIcon(name) ? COLUMN_ICONS[name] : Circle;
}

const JOB_STATE_ICONS: Record<JobState, ColumnStyle> = {
  queued: { icon: 'circle-dashed', color: 'gray' },
  running: { icon: 'circle-play', color: 'blue' },
  parked: { icon: 'circle-pause', color: 'pink' },
  done: { icon: 'circle-check', color: 'green' },
  failed: { icon: 'circle-x', color: 'red' },
  cancelled: { icon: 'circle-slash', color: 'gray' },
};

/** The icon and colour that stand for a job's state on a card. */
export function jobStateIcon(state: JobState): ColumnStyle {
  return JOB_STATE_ICONS[state];
}

/**
 * The icon of a ticket on its card, like an issue's state on GitHub: its job's state while it has one, else closed
 * (done), cancelled, or open.
 */
export function ticketStateIcon(station: string, job: { state: JobState } | null | undefined): ColumnStyle {
  if (job) {
    return jobStateIcon(job.state);
  }

  if (station === 'done') {
    return { icon: 'circle-check', color: 'green' };
  }

  if (station === 'cancelled') {
    return { icon: 'circle-slash', color: 'gray' };
  }

  return { icon: 'circle-dot', color: 'green' };
}
