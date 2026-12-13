// `bun dev`: get the whole harness ready to work with one command, showing each step as it goes:
//
//   1. dependencies, the web bundle and the daemon and runner builds;
//   2. the claude and codex job images: brought up to the CLIs' latest npm versions (scripts/update-cli-images.sh),
//      skipped with a warning when docker or npm cannot be reached;
//   3. the daemon (one already listening is reused), then the squad roles moved to the images just updated;
//   4. a runner that takes the board's jobs, and the web dev server, both signed with the daemon token.
//
//   bun dev                 everything
//   bun dev --no-runner     no runner (run one yourself, e.g. on another machine)
//   bun dev --no-images     leave the job images as they are
//   bun dev --slots 2       any other argument goes to the runner (`harness-useful-runner run --help`)
//
// Once all is up, the services' logs follow, each line marked [daemon], [runner] or [web]. Ctrl+C stops them all.
// A runner that stops (another one already holds its work folder, say) leaves the board running.

import { execFile, spawn, type ChildProcess } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

import type { RoleStatus } from '../web/src/lib/api/types';
import { draftsFrom, squadPayload } from '../web/src/lib/squad';
import { bold, cyan, dim, green, plain, red, step, yellow, type Step } from './steps';

const root = fileURLToPath(new URL('..', import.meta.url));
const onWindows = process.platform === 'win32';
const exe = onWindows ? '.exe' : '';
const daemonBin = path.join(root, 'target', 'debug', `harness-useful-kanban${exe}`);
const runnerBin = path.join(root, 'target', 'debug', `harness-useful-runner${exe}`);
const listen = process.env.HARNESS_KANBAN_LISTEN ?? '127.0.0.1:4327';
const [host, port] = listen.split(':');
const base = `http://${host}:${port}`;
const docker = process.env.DOCKER ?? 'docker';

const args = process.argv.slice(2);
const withRunner = !args.includes('--no-runner');
const withImages = !args.includes('--no-images');
const runnerArgs = args.filter((arg) => arg !== '--no-runner' && arg !== '--no-images');

/** The job images: the CLI, and the Dockerfile ARG that pins its version. */
const IMAGES = [
  { cli: 'codex', arg: 'CODEX_VERSION' },
  { cli: 'claude', arg: 'CLAUDE_CODE_VERSION' },
] as const;

const run = promisify(execFile);

/** Runs a command to completion, showing each line it prints as the step's detail; its output goes with the error. */
function command(current: Step, program: string, programArgs: string[]): Promise<string> {
  return new Promise((resolve, reject) => {
    const child = spawn(program, programArgs, { cwd: root, stdio: 'pipe', shell: onWindows });
    let output = '';

    const take = (chunk: Buffer) => {
      output += chunk;

      const lines = plain(String(chunk))
        .split(/\r?\n/)
        .filter((line) => line.trim());

      if (lines.length > 0) {
        current.update(lines[lines.length - 1]);
      }
    };

    child.stdout?.on('data', take);
    child.stderr?.on('data', take);
    child.on('error', reject);
    child.on('exit', (code) => {
      if (code === 0) {
        resolve(output);
      } else {
        reject(new Error(`${program} ${programArgs.join(' ')} failed (exit code ${code})\n${output}`));
      }
    });
  });
}

/** The version each job image's Dockerfile pins. */
function pins(): Record<string, string> {
  const found: Record<string, string> = {};

  for (const { cli, arg } of IMAGES) {
    const file = readFileSync(path.join(root, 'images', `cli-${cli}`, 'Dockerfile'), 'utf8');
    const pin = file.match(new RegExp(`^ARG ${arg}=(.+)$`, 'm'));

    if (pin) {
      found[cli] = pin[1].trim();
    }
  }

  return found;
}

/** True when something already answers on the daemon's address. */
async function daemonUp(): Promise<boolean> {
  try {
    await fetch(base + '/', { signal: AbortSignal.timeout(1000) });

    return true;
  } catch {
    return false;
  }
}

/** Waits until `ready` says yes, trying every 100 ms for `seconds`. */
async function until(ready: () => Promise<boolean> | boolean, seconds: number): Promise<boolean> {
  for (let attempt = 0; attempt < seconds * 10; attempt++) {
    if (await ready()) {
      return true;
    }

    await new Promise((resolve) => setTimeout(resolve, 100));
  }

  return false;
}

/**
 * A long-running service. Its output is held back until the harness is ready (so it does not tear through the step
 * list), then printed and followed, each line marked with the service's name.
 */
class Service {
  readonly lines: string[] = [];
  private live = false;
  private partial = '';
  exited: number | null | undefined = undefined;

  constructor(
    readonly name: string,
    readonly child: ChildProcess,
    private readonly mark: (text: string) => string,
  ) {
    child.stdout?.on('data', (chunk) => this.take(chunk));
    child.stderr?.on('data', (chunk) => this.take(chunk));
    child.on('exit', (code) => (this.exited = code));
  }

  /** Whether a line it printed so far matches `pattern`; the line when it does. */
  said(pattern: RegExp): string | undefined {
    return this.lines.map(plain).find((line) => pattern.test(line));
  }

  /** The last thing it printed, for a step that failed because of it. */
  last(): string {
    return plain(this.lines[this.lines.length - 1] ?? '').trim();
  }

  /** Prints what it held back and follows from then on. */
  follow(): void {
    this.live = true;

    for (const line of this.lines) {
      this.print(line);
    }
  }

  private take(chunk: Buffer): void {
    const text = this.partial + String(chunk);
    const lines = text.split(/\r?\n/);

    this.partial = lines.pop() ?? '';

    for (const line of lines) {
      this.lines.push(line);

      if (this.live) {
        this.print(line);
      }
    }
  }

  private print(line: string): void {
    process.stdout.write(`${this.mark(`[${this.name}]`.padEnd(9))}${line}\n`);
  }
}

const services: Service[] = [];
let shuttingDown = false;
/** Set once everything is up: from then on a service that stops says so itself (before, its step does). */
let ready = false;

/** Stops every service this script started, then exits with `code`. */
function shutdown(code: number): void {
  if (shuttingDown) {
    return;
  }

  shuttingDown = true;

  for (const service of services) {
    service.child.kill('SIGTERM');
  }

  process.exit(code);
}

process.on('SIGINT', () => shutdown(130));
process.on('SIGTERM', () => shutdown(143));

/** Brings the job images up to date; the CLIs whose pinned version moved, with the old and the new version. */
async function updateImages(current: Step): Promise<{ moved: Map<string, [string, string]>; summary: string }> {
  const moved = new Map<string, [string, string]>();

  if (onWindows) {
    current.warn('skipped: the image script needs a POSIX shell');

    return { moved, summary: '' };
  }

  current.update('asking docker');

  try {
    await run(docker, ['version', '--format', '{{.Server.Version}}'], { timeout: 10_000 });
  } catch {
    current.warn('docker is not running: images not checked, and docker jobs wait until it is (the runner re-checks)');

    return { moved, summary: '' };
  }

  const before = pins();

  try {
    await command(current, 'sh', [path.join(root, 'scripts', 'update-cli-images.sh')]);
  } catch (error) {
    const reason = error instanceof Error ? error.message.split('\n').filter(Boolean).slice(-1)[0] : String(error);

    current.warn(`not updated, the images stay as they were: ${reason}`);

    return { moved, summary: '' };
  }

  const after = pins();
  const parts: string[] = [];

  for (const { cli } of IMAGES) {
    if (before[cli] && after[cli] && before[cli] !== after[cli]) {
      moved.set(cli, [before[cli], after[cli]]);
      parts.push(`${cli} ${before[cli]} → ${green(after[cli])}`);
    } else {
      parts.push(`${cli} ${after[cli] ?? '?'} ${dim('current')}`);
    }
  }

  return { moved, summary: parts.join(dim(' · ')) };
}

/** Points every squad role that named an old image tag at the new one; how many roles moved. */
async function moveRoles(token: string, moved: Map<string, [string, string]>): Promise<number> {
  const headers = { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' };
  const response = await fetch(`${base}/api/squad`, { headers });

  if (!response.ok) {
    throw new Error(`GET /api/squad answered ${response.status}`);
  }

  const status = (await response.json()) as { roles: RoleStatus[] };
  const drafts = draftsFrom(status);
  let count = 0;

  for (const draft of Object.values(drafts)) {
    for (const [cli, [from, to]] of moved) {
      if (draft.runtime === 'docker' && draft.image.trim() === `harness-useful-cli-${cli}:${from}`) {
        draft.image = `harness-useful-cli-${cli}:${to}`;
        count++;
      }
    }
  }

  if (count === 0) {
    return 0;
  }

  const saved = await fetch(`${base}/api/squad`, {
    method: 'PUT',
    headers,
    body: JSON.stringify(squadPayload(status, drafts)),
  });

  if (!saved.ok) {
    throw new Error(`PUT /api/squad answered ${saved.status}: ${await saved.text()}`);
  }

  return count;
}

async function main(): Promise<void> {
  console.log(`\n${bold('harness-useful-kanban')} ${dim('· getting the harness ready')}\n`);

  await step(
    'dependencies',
    async (current) => {
      if (existsSync(path.join(root, 'node_modules'))) {
        return 'installed';
      }

      await command(current, 'bun', ['install', '--frozen-lockfile']);

      return 'installed now';
    },
    (result) => dim(result),
  );

  // The daemon embeds web/dist at compile time; a debug build tolerates it missing, but build it when absent.
  await step(
    'web bundle',
    async (current) => {
      if (existsSync(path.join(root, 'web', 'dist', 'index.html'))) {
        return 'built';
      }

      await command(current, 'bun', ['run', 'build']);

      return 'built now';
    },
    (result) => dim(result),
  );

  const crates = withRunner ? ['harness_useful_kanban', 'harness_useful_runner'] : ['harness_useful_kanban'];

  await step(
    'cargo build',
    (current) => command(current, 'cargo', ['build', ...crates.flatMap((name) => ['-p', name])]),
    () => dim(withRunner ? 'daemon and runner' : 'daemon'),
  );

  let moved = new Map<string, [string, string]>();

  if (withImages) {
    await step(
      'job images',
      async (current) => {
        const update = await updateImages(current);

        moved = update.moved;

        return update.summary;
      },
      (summary) => summary,
    );
  }

  // The token is read from the daemon's data folder, so this works whether we start the daemon or reuse one.
  const token = (await run(daemonBin, ['token'])).stdout.trim();

  const start = (name: string, program: string, programArgs: string[], mark: (text: string) => string, env = {}) => {
    const child = spawn(program, programArgs, {
      cwd: root,
      stdio: ['ignore', 'pipe', 'pipe'],
      shell: onWindows,
      env: { ...process.env, ...env },
    });
    const service = new Service(name, child, mark);

    services.push(service);

    return service;
  };

  await step('daemon', async (current) => {
    if (await daemonUp()) {
      current.warn(`reused the one already on ${base}: restart it to run this build`);

      return;
    }

    const daemon = start('daemon', daemonBin, ['serve', '--listen', listen], cyan);

    daemon.child.on('exit', (code) => {
      if (ready && !shuttingDown) {
        console.error(red(`the daemon stopped (exit code ${code}); stopping the rest`));
        shutdown(code ?? 1);
      }
    });

    const up = await until(async () => daemon.exited === undefined && (await daemonUp()), 30);

    if (!up) {
      throw new Error(`it did not start listening on ${base}: ${daemon.last()}`);
    }

    current.done(base);
  });

  if (moved.size > 0) {
    await step('squad images', async (current) => {
      try {
        const count = await moveRoles(token, moved);
        const tags = [...moved].map(([cli, [, to]]) => `harness-useful-cli-${cli}:${to}`).join(', ');

        current.done(count === 0 ? dim('no role named the old tags') : `${count} role(s) now run ${tags}`);
      } catch (error) {
        current.warn(`roles keep their old images: ${error instanceof Error ? error.message : error}`);
      }
    });
  }

  if (withRunner) {
    await step('runner', async (current) => {
      // The token goes in the environment, never on the command line where `ps` would show it.
      const runner = start('runner', runnerBin, ['run', '--daemon', base, ...runnerArgs], yellow, {
        HARNESS_KANBAN_TOKEN: token,
      });

      runner.child.on('exit', (code, signal) => {
        if (ready && !shuttingDown) {
          console.error(red(`runner stopped (${signal ?? `exit code ${code}`}); the board keeps running without it`));
        }
      });

      current.update('connecting');

      const connected = await until(
        () => runner.exited !== undefined || Boolean(runner.said(/connected to the daemon/)),
        30,
      );

      if (runner.exited !== undefined) {
        current.warn(`stopped: ${runner.last()}`);
      } else if (!connected) {
        current.warn(`not connected yet: ${runner.last() || 'no word from it'}`);
      } else {
        const protocol = runner.said(/connected to the daemon/)?.match(/protocol [\d.]+/)?.[0] ?? '';
        const noDocker = runner.said(/docker jobs stay queued/) ? yellow(' · no docker: docker jobs wait') : '';

        current.done(`connected ${dim(protocol)}${noDocker}`);
      }
    });
  }

  let boardUrl = 'http://localhost:5173';

  await step('board', async (current) => {
    const web = start('web', 'bun', ['run', 'dev:web'], green, { HARNESS_KANBAN_TOKEN: token });

    web.child.on('exit', (code) => {
      if (ready && !shuttingDown) {
        console.error(red(`the web dev server stopped (exit code ${code}); stopping the rest`));
        shutdown(code ?? 1);
      }
    });

    const ready = await until(() => web.exited !== undefined || Boolean(web.said(/Local:\s+http/)), 60);
    const local = web.said(/Local:\s+http/)?.match(/http\S+/)?.[0];

    if (!ready || !local) {
      throw new Error(`the dev server did not start: ${web.last()}`);
    }

    boardUrl = local;
    current.done(`${bold(boardUrl)} ${dim(`(api proxied to ${base})`)}`);
  });

  ready = true;

  console.log(
    `\n${green('ready')} ${dim('·')} open ${bold(boardUrl)} ${dim('· Ctrl+C stops everything · logs follow')}\n`,
  );

  for (const service of services) {
    service.follow();
  }
}

main().catch((error) => {
  console.error(`\n${red('bun dev stopped:')} ${error instanceof Error ? error.message : error}`);
  shutdown(1);
});
