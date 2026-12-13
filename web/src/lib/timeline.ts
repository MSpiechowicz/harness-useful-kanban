import Ban from '@lucide/svelte/icons/ban';
import CircleCheck from '@lucide/svelte/icons/circle-check';
import CirclePlus from '@lucide/svelte/icons/circle-plus';
import CircleQuestionMark from '@lucide/svelte/icons/circle-question-mark';
import CircleX from '@lucide/svelte/icons/circle-x';
import Clock from '@lucide/svelte/icons/clock';
import Dot from '@lucide/svelte/icons/dot';
import FileText from '@lucide/svelte/icons/file-text';
import GitMerge from '@lucide/svelte/icons/git-merge';
import GitPullRequestArrow from '@lucide/svelte/icons/git-pull-request-arrow';
import GitPullRequestClosed from '@lucide/svelte/icons/git-pull-request-closed';
import GitPullRequest from '@lucide/svelte/icons/git-pull-request';
import KeyRound from '@lucide/svelte/icons/key-round';
import MessageSquare from '@lucide/svelte/icons/message-square';
import Pause from '@lucide/svelte/icons/pause';
import Play from '@lucide/svelte/icons/play';
import RotateCw from '@lucide/svelte/icons/rotate-cw';
import FolderGit from '@lucide/svelte/icons/folder-git';
import Route from '@lucide/svelte/icons/route';
import ArrowRight from '@lucide/svelte/icons/arrow-right';
import Users from '@lucide/svelte/icons/users';

import type { Activity } from '$lib/api/types';
import type { ColumnColor, IconComponent } from '$lib/columnStyle';
import { formatTime } from '$lib/format';

export interface TimelineKind {
  icon: IconComponent;
  tone: ColumnColor;
  /** What kind of event it is, for screen readers (the badge itself is an icon). */
  label: string;
}

const KINDS: Record<string, TimelineKind> = {
  'ticket.created': { icon: CirclePlus, tone: 'green', label: 'Created' },
  'ticket.moved': { icon: ArrowRight, tone: 'gray', label: 'Moved' },
  'ticket.spec': { icon: FileText, tone: 'purple', label: 'Spec written' },
  'ticket.routed': { icon: Route, tone: 'gray', label: 'Routed' },
  'task.answered': { icon: CircleQuestionMark, tone: 'gray', label: 'Question answered' },
  'comment.created': { icon: MessageSquare, tone: 'gray', label: 'Comment' },
  'job.queued': { icon: Clock, tone: 'gray', label: 'Job queued' },
  'job.started': { icon: Play, tone: 'gray', label: 'Job started' },
  'job.parked': { icon: Pause, tone: 'gray', label: 'Job parked' },
  'job.resumed': { icon: RotateCw, tone: 'gray', label: 'Job resumed' },
  'job.done': { icon: CircleCheck, tone: 'green', label: 'Job done' },
  'job.failed': { icon: CircleX, tone: 'red', label: 'Job failed' },
  'job.cancelled': { icon: Ban, tone: 'gray', label: 'Job cancelled' },
  'secret.requested': { icon: KeyRound, tone: 'orange', label: 'Secret requested' },
  'squad.updated': { icon: Users, tone: 'gray', label: 'Squad updated' },
  'project.created': { icon: FolderGit, tone: 'green', label: 'Project created' },
  'project.updated': { icon: FolderGit, tone: 'gray', label: 'Project updated' },
  'project.deleted': { icon: FolderGit, tone: 'red', label: 'Project deleted' },
  'forge.pr_opened': { icon: GitPullRequest, tone: 'green', label: 'Pull request opened' },
  'forge.pr_failed': { icon: GitPullRequestClosed, tone: 'red', label: 'Pull request failed' },
  'forge.merged': { icon: GitMerge, tone: 'purple', label: 'Merged' },
  'forge.merge_failed': { icon: GitPullRequestClosed, tone: 'red', label: 'Merge failed' },
  'forge.changes_requested': { icon: GitPullRequestArrow, tone: 'orange', label: 'Changes requested' },
};

const UNKNOWN: TimelineKind = { icon: Dot, tone: 'gray', label: 'Event' };

/** The icon, tone and label an activity kind is drawn with; a neutral dot for a kind this client does not know. */
export function timelineKind(kind: string): TimelineKind {
  return Object.hasOwn(KINDS, kind) ? KINDS[kind] : UNKNOWN;
}

/** The actor of an activity row or comment as a person reads it: `user`, `mcp`, `job` and `job#42`. */
export function actorLabel(actor: string): string {
  if (actor === 'autopilot') {
    return 'PM (autopilot)';
  }
  if (actor === 'user') {
    return 'You';
  }
  if (actor === 'mcp') {
    return 'MCP';
  }
  if (actor === 'job') {
    return 'Job';
  }

  const job = /^job#(\d+)$/.exec(actor);

  return job ? `Job #${job[1]}` : actor;
}

const UNITS: [Intl.RelativeTimeFormatUnit, number][] = [
  ['day', 86_400_000],
  ['hour', 3_600_000],
  ['minute', 60_000],
];

/** "5 minutes ago" for a recent time, the absolute date and time once it is a week old (or in the future). */
export function formatRelative(iso: string, now: number = Date.now()): string {
  const elapsed = now - Date.parse(iso);

  if (Number.isNaN(elapsed) || elapsed < 0 || elapsed >= 7 * 86_400_000) {
    return formatTime(iso);
  }
  if (elapsed < 60_000) {
    return 'just now';
  }

  const format = new Intl.RelativeTimeFormat('en', { numeric: 'auto' });

  for (const [unit, size] of UNITS) {
    if (elapsed >= size) {
      return format.format(-Math.floor(elapsed / size), unit);
    }
  }

  return formatTime(iso);
}

/** Oldest first, one row per id; a row in `incoming` replaces the one already held. */
export function mergeActivity(held: Activity[], incoming: Activity[]): Activity[] {
  const byId = new Map(held.map((row) => [row.id, row]));

  for (const row of incoming) {
    byId.set(row.id, row);
  }

  return [...byId.values()].sort((a, b) => a.id - b.id);
}

/** The id a comment row of the timeline points to, when its data names one. */
export function commentIdOf(row: Activity): number | null {
  const id = row.data.comment_id;

  return typeof id === 'number' ? id : null;
}
