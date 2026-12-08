import type {
  AgentConfig,
  Effort,
  Harness,
  McpServer,
  Role,
  RolePayload,
  RoleStatus,
  RuntimeKind,
  SquadPayload,
} from '$lib/api/types';
import { ROLE_LABELS } from '$lib/jobs';

/** Every role in flow order, as `GET /api/squad` lists them. */
export const ROLE_IDS: Role[] = [
  'pm',
  'scout',
  'planner',
  'designer',
  'backend',
  'frontend',
  'tester',
  'reviewer',
  'security_reviewer',
];

export const HARNESSES: Harness[] = ['claude', 'codex', 'gemini', 'vibe', 'opencode'];

export const EFFORTS: Effort[] = ['low', 'medium', 'high', 'xhigh', 'max'];

/** The roles that change the repository; the others only read and take no permission mode or allowlist. */
export function roleWrites(role: Role): boolean {
  return role === 'backend' || role === 'frontend' || role === 'tester';
}

/** The agent config with every omitted field filled in, so the editors always see a whole object. */
export function normalizeAgent(agent: Partial<AgentConfig> | undefined): AgentConfig {
  return {
    permission_mode: agent?.permission_mode ?? null,
    allowed_tools: agent?.allowed_tools ?? [],
    disallowed_tools: agent?.disallowed_tools ?? [],
    claude_md: agent?.claude_md ?? false,
    prompt: agent?.prompt ?? null,
    mcp_servers: agent?.mcp_servers ?? {},
  };
}

/** One role's editable fields, as plain text in the form. */
export interface RoleDraft {
  harness: Harness;
  model: string;
  effort: Effort | '';
  runtime: RuntimeKind;
  image: string;
  seats: number;
  /** Comma-separated runner labels. */
  requires: string;
  timeout_secs: number;
  /** Empty means no cost budget. */
  max_cost_usd: string;
  /** One `NAME = reference` per line. */
  env: string;
  permission_mode: string;
  allowed_tools: string;
  disallowed_tools: string;
  claude_md: boolean;
  prompt: string;
}

/** Fills a draft from what the daemon reports. */
export function draftFromStatus(role: RoleStatus): RoleDraft {
  const agent = normalizeAgent(role.agent);

  return {
    harness: role.harness,
    model: role.model ?? '',
    effort: role.effort ?? '',
    runtime: role.runtime,
    image: role.image ?? '',
    seats: role.seats.length,
    requires: role.requires.join(', '),
    timeout_secs: role.limits.timeout_secs,
    max_cost_usd: role.limits.max_cost_usd === undefined ? '' : String(role.limits.max_cost_usd),
    env: formatEnv(role.env),
    permission_mode: agent.permission_mode ?? '',
    allowed_tools: agent.allowed_tools.join('\n'),
    disallowed_tools: agent.disallowed_tools.join('\n'),
    claude_md: agent.claude_md,
    prompt: agent.prompt ?? '',
  };
}

/** A draft per role, keyed by role, from the loaded squad status. */
export function draftsFrom(status: { roles: RoleStatus[] }): Record<Role, RoleDraft> {
  const drafts = {} as Record<Role, RoleDraft>;

  for (const role of status.roles) {
    drafts[role.role] = draftFromStatus(role);
  }

  return drafts;
}

/** The `NAME = reference` lines of an env map, sorted by name. The daemon omits an empty map, so `undefined` is none. */
export function formatEnv(env: Record<string, string> | undefined): string {
  return Object.entries(env ?? {})
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([name, reference]) => `${name} = ${reference}`)
    .join('\n');
}

/** Parses `NAME = reference` lines; blank lines and `#` comments are skipped. */
export function parseEnv(text: string): Record<string, string> {
  const env: Record<string, string> = {};

  for (const raw of text.split('\n')) {
    const line = raw.trim();

    if (!line || line.startsWith('#')) {
      continue;
    }

    const match = /^([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(\S.*)$/.exec(line);

    if (!match) {
      throw new Error(`Not an environment entry: \`${line}\` — write \`NAME = reference\`.`);
    }

    env[match[1]] = match[2].trim();
  }

  return env;
}

/** A comma-separated list of labels. */
export function parseList(text: string): string[] {
  return text
    .split(',')
    .map((entry) => entry.trim())
    .filter((entry) => entry.length > 0);
}

/** A newline-separated list of patterns. */
export function parseLines(text: string): string[] {
  return text
    .split('\n')
    .map((entry) => entry.trim())
    .filter((entry) => entry.length > 0);
}

function parsePositiveInteger(text: string, field: string, max: number): number {
  const value = Number(text);

  if (!Number.isInteger(value) || value < 1 || value > max) {
    throw new Error(`${field} must be a whole number from 1 to ${max}.`);
  }

  return value;
}

/** Builds the `PUT /api/squad` body for one role from its draft; throws a human-readable error when a field is off. */
export function payloadFromDraft(role: Role, draft: RoleDraft): RolePayload {
  const seats = parsePositiveInteger(String(draft.seats), `The ${ROLE_LABELS[role]} seats`, 16);
  const timeout_secs = parsePositiveInteger(String(draft.timeout_secs), `The ${ROLE_LABELS[role]} timeout in seconds`, 86_400);

  if (draft.runtime === 'docker' && !draft.image.trim()) {
    throw new Error(`The ${ROLE_LABELS[role]} runtime is docker, so it needs an image.`);
  }

  let max_cost_usd: number | undefined;

  if (draft.max_cost_usd.trim()) {
    max_cost_usd = Number(draft.max_cost_usd);

    if (!Number.isFinite(max_cost_usd) || max_cost_usd <= 0 || max_cost_usd > 1_000_000) {
      throw new Error(`The ${ROLE_LABELS[role]} cost budget must be more than 0 and at most 1000000 US dollars.`);
    }
  }

  const agent: AgentConfig = {
    permission_mode: draft.permission_mode.trim() ? draft.permission_mode.trim() : null,
    allowed_tools: parseLines(draft.allowed_tools),
    disallowed_tools: parseLines(draft.disallowed_tools),
    claude_md: draft.claude_md,
    prompt: draft.prompt.trim() ? draft.prompt : null,
    mcp_servers: {},
  };

  // The MCP servers page owns `mcp_servers`; the squad form leaves them alone, so the caller passes them through.
  const runtime: RolePayload['runtime'] =
    draft.runtime === 'docker' ? { kind: 'docker', image: draft.image.trim() } : { kind: 'process' };

  return {
    harness: draft.harness,
    model: draft.model.trim() ? draft.model.trim() : null,
    effort: draft.effort ? draft.effort : null,
    runtime,
    agent,
    seats,
    requires: parseList(draft.requires),
    limits: max_cost_usd === undefined ? { timeout_secs } : { timeout_secs, max_cost_usd },
    env: parseEnv(draft.env),
  };
}

/**
 * Builds the whole `PUT /api/squad` body from the loaded squad and its drafts. `mcpServers` of each role, which
 * the squad form does not edit, is carried over from the status. Throws on the first invalid draft.
 */
export function squadPayload(status: { roles: RoleStatus[] }, drafts: Record<Role, RoleDraft>): SquadPayload {
  const payload = {} as SquadPayload;

  for (const roleStatus of status.roles) {
    const role = roleStatus.role;
    const draft = drafts[role];

    if (!draft) {
      throw new Error(`The ${ROLE_LABELS[role]} role has no form.`);
    }

    const rolePayload = payloadFromDraft(role, draft);
    rolePayload.agent.mcp_servers = normalizeAgent(roleStatus.agent).mcp_servers;
    payload[role] = rolePayload;
  }

  return payload;
}

/** One MCP server's editable fields. */
export interface ServerDraft {
  name: string;
  type: 'stdio' | 'http';
  command: string;
  /** Comma-separated arguments. */
  args: string;
  /** One `NAME = value` per line. */
  env: string;
  url: string;
}

export function serverDraftFrom(name: string, server: McpServer): ServerDraft {
  return server.type === 'stdio'
    ? {
        name,
        type: 'stdio',
        command: server.command,
        args: server.args?.join(', ') ?? '',
        env: formatEnv(server.env ?? {}),
        url: '',
      }
    : { name, type: 'http', command: '', args: '', env: '', url: server.url };
}

/** Builds the wire shape of one MCP server from its draft; throws when a field is off. */
export function serverFromDraft(draft: ServerDraft): { name: string; server: McpServer } {
  const name = draft.name.trim();

  if (!/^[A-Za-z0-9_-]{1,64}$/.test(name)) {
    throw new Error('The server name must be 1 to 64 characters of letters, digits, `_` and `-`.');
  }

  if (draft.type === 'http') {
    const url = draft.url.trim();

    if (!/^https?:\/\/\S+$/.test(url)) {
      throw new Error(`The URL of \`${name}\` must start with \`http://\` or \`https://\` and hold no whitespace.`);
    }

    return { name, server: { type: 'http', url } };
  }

  const command = draft.command.trim();

  if (!command || command.startsWith('-')) {
    throw new Error(`The command of \`${name}\` must not be empty or start with \`-\`.`);
  }

  return {
    name,
    server: {
      type: 'stdio',
      command,
      args: parseList(draft.args),
      env: parseEnv(draft.env),
    },
  };
}
