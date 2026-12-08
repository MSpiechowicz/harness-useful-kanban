import { describe, expect, it } from 'vitest';

import { roleStatus, squadStatus } from '$lib/testing/fixtures';

import {
  draftsFrom,
  normalizeAgent,
  parseEnv,
  payloadFromDraft,
  roleWrites,
  serverFromDraft,
  squadPayload,
} from './squad';

describe('roleWrites', () => {
  it('is true only for the roles that change the repository', () => {
    expect(roleWrites('backend')).toBe(true);
    expect(roleWrites('frontend')).toBe(true);
    expect(roleWrites('tester')).toBe(true);
    expect(roleWrites('pm')).toBe(false);
    expect(roleWrites('reviewer')).toBe(false);
  });
});

describe('normalizeAgent', () => {
  it('fills in the defaults the wire omits', () => {
    expect(normalizeAgent(undefined)).toEqual({
      permission_mode: null,
      allowed_tools: [],
      disallowed_tools: [],
      claude_md: false,
      prompt: null,
      mcp_servers: {},
    });
    expect(normalizeAgent({ claude_md: true })).toMatchObject({ claude_md: true, mcp_servers: {} });
  });
});

describe('parseEnv', () => {
  it('parses NAME = reference lines and skips blanks and comments', () => {
    expect(parseEnv('DATABASE_URL = env://DB\n\n# a note\nTOKEN=op://Dev/token')).toEqual({
      DATABASE_URL: 'env://DB',
      TOKEN: 'op://Dev/token',
    });
  });

  it('refuses a line that is not an entry', () => {
    expect(() => parseEnv('not an entry')).toThrow(/NAME = reference/);
  });
});

describe('payloadFromDraft', () => {
  it('maps a default draft to the wire shape', () => {
    const draft = draftsFrom(squadStatus()).backend;

    expect(payloadFromDraft('backend', draft)).toEqual({
      harness: 'claude',
      model: null,
      effort: null,
      runtime: { kind: 'process' },
      agent: {
        permission_mode: null,
        allowed_tools: [],
        disallowed_tools: [],
        claude_md: false,
        prompt: null,
        mcp_servers: {},
      },
      seats: 1,
      requires: [],
      limits: { timeout_secs: 1800 },
      env: {},
    });
  });

  it('maps a docker runtime, lists, limits and env entries', () => {
    const draft = {
      ...draftsFrom(squadStatus()).backend,
      harness: 'codex' as const,
      model: ' gpt-5 ',
      effort: 'high' as const,
      runtime: 'docker' as const,
      image: ' rust:1 ',
      seats: 4,
      requires: 'gpu, linux',
      timeout_secs: 600,
      max_cost_usd: '0.50',
      env: 'DATABASE_URL = env://DB',
      permission_mode: 'dontAsk',
      allowed_tools: 'Bash(cargo test:*)',
      disallowed_tools: 'Bash(git push:*)',
      claude_md: true,
      prompt: 'Run the tests first.',
    };

    expect(payloadFromDraft('backend', draft)).toEqual({
      harness: 'codex',
      model: 'gpt-5',
      effort: 'high',
      runtime: { kind: 'docker', image: 'rust:1' },
      agent: {
        permission_mode: 'dontAsk',
        allowed_tools: ['Bash(cargo test:*)'],
        disallowed_tools: ['Bash(git push:*)'],
        claude_md: true,
        prompt: 'Run the tests first.',
        mcp_servers: {},
      },
      seats: 4,
      requires: ['gpu', 'linux'],
      limits: { timeout_secs: 600, max_cost_usd: 0.5 },
      env: { DATABASE_URL: 'env://DB' },
    });
  });

  it('refuses a docker runtime without an image, bad seats and a bad budget', () => {
    const base = draftsFrom(squadStatus()).backend;

    expect(() => payloadFromDraft('backend', { ...base, runtime: 'docker', image: ' ' })).toThrow(/image/);
    expect(() => payloadFromDraft('backend', { ...base, seats: 0 })).toThrow(/seats/);
    expect(() => payloadFromDraft('backend', { ...base, seats: 17 })).toThrow(/seats/);
    expect(() => payloadFromDraft('backend', { ...base, timeout_secs: 0 })).toThrow(/timeout/);
    expect(() => payloadFromDraft('backend', { ...base, max_cost_usd: '-1' })).toThrow(/cost budget/);
    expect(() => payloadFromDraft('backend', { ...base, max_cost_usd: 'abc' })).toThrow(/cost budget/);
  });
});

describe('draftsFrom', () => {
  it('reads a role the daemon sent without env, as it does when the role has no secret references', () => {
    const drafts = draftsFrom(squadStatus());

    expect(drafts.backend.env).toBe('');
    expect(squadPayload(squadStatus(), drafts).backend.env).toEqual({});
  });

  it('lists the secret references of a role that has some, sorted by name', () => {
    const status = squadStatus({ roles: [roleStatus('backend', { env: { B: 'env://B', A: 'env://A' } })] });

    expect(draftsFrom(status).backend.env).toBe('A = env://A\nB = env://B');
  });
});

describe('squadPayload', () => {
  it('builds all nine roles and carries the mcp servers over from the status', () => {
    const status = squadStatus();
    status.roles = status.roles.map((role) =>
      role.role === 'backend'
        ? roleStatus('backend', {
            agent: {
              ...role.agent,
              mcp_servers: { docs: { type: 'http', url: 'https://mcp.example.com/mcp' } },
            },
          })
        : role,
    );

    const payload = squadPayload(status, draftsFrom(status));

    expect(Object.keys(payload)).toHaveLength(9);
    expect(payload.backend.agent.mcp_servers).toEqual({
      docs: { type: 'http', url: 'https://mcp.example.com/mcp' },
    });
    expect(payload.pm.agent.mcp_servers).toEqual({});
  });
});

describe('serverFromDraft', () => {
  it('builds a stdio server', () => {
    expect(
      serverFromDraft({ name: 'memory', type: 'stdio', command: 'harness-memory', args: 'mcp, serve', env: 'DB = team', url: '' }),
    ).toEqual({
      name: 'memory',
      server: { type: 'stdio', command: 'harness-memory', args: ['mcp', 'serve'], env: { DB: 'team' } },
    });
  });

  it('builds an http server', () => {
    expect(serverFromDraft({ name: 'docs', type: 'http', command: '', args: '', env: '', url: 'https://mcp.example.com/mcp' })).toEqual({
      name: 'docs',
      server: { type: 'http', url: 'https://mcp.example.com/mcp' },
    });
  });

  it('refuses a bad name, command and URL', () => {
    const stdio = { name: '', type: 'stdio' as const, command: 'srv', args: '', env: '', url: '' };

    expect(() => serverFromDraft(stdio)).toThrow(/name/);
    expect(() => serverFromDraft({ ...stdio, name: 'a b' })).toThrow(/name/);
    expect(() => serverFromDraft({ ...stdio, name: 'srv', command: '--evil' })).toThrow(/command/);
    expect(() =>
      serverFromDraft({ name: 'docs', type: 'http', command: '', args: '', env: '', url: 'ftp://x' }),
    ).toThrow(/URL/);
  });
});
