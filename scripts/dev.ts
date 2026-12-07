// `bun dev`: start the daemon and the web dev server together, with the daemon token already wired into the
// dev server's proxy. The runner stays a separate command (`cargo run -p harness_useful_runner -- run`).
//
// Ctrl+C stops both. When a daemon is already listening on the address, it is reused and no second one is started.

import { spawn, type ChildProcess } from 'node:child_process';
import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const onWindows = process.platform === 'win32';
const exe = onWindows ? '.exe' : '';
const daemonBin = path.join(root, 'target', 'debug', `harness-useful-kanban${exe}`);
const listen = process.env.HARNESS_KANBAN_LISTEN ?? '127.0.0.1:4327';
const [host, port] = listen.split(':');
const base = `http://${host}:${port}`;

/** Runs a setup step to completion, showing its output only when it fails. */
async function step(command: string, args: string[]): Promise<void> {
  const child = spawn(command, args, { cwd: root, stdio: 'pipe', shell: onWindows });
  let output = '';

  child.stdout?.on('data', (chunk) => (output += chunk));
  child.stderr?.on('data', (chunk) => (output += chunk));

  const code = await new Promise<number | null>((resolve) => child.on('exit', resolve));

  if (code !== 0) {
    process.stdout.write(output);
    throw new Error(`${command} ${args.join(' ')} failed with exit code ${code}`);
  }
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

/** Waits until the daemon answers, so the dev server's proxy never starts against a dead port. */
async function waitForDaemon(): Promise<void> {
  for (let attempt = 0; attempt < 300; attempt++) {
    if (await daemonUp()) {
      return;
    }

    await new Promise((resolve) => setTimeout(resolve, 100));
  }

  throw new Error(`the daemon did not start listening on ${base}`);
}

async function main(): Promise<void> {
  if (!existsSync(path.join(root, 'node_modules'))) {
    await step('bun', ['install', '--frozen-lockfile']);
  }

  // The daemon embeds web/dist at compile time; a debug build tolerates it missing, but build it when absent.
  if (!existsSync(path.join(root, 'web', 'dist', 'index.html'))) {
    await step('bun', ['run', 'build']);
  }

  await step('cargo', ['build', '-p', 'harness_useful_kanban']);

  // The token is read from the daemon's data folder, so this works whether we start the daemon or reuse one.
  const token = execFileSync(daemonBin, ['token'], { encoding: 'utf8' }).trim();

  const children: ChildProcess[] = [];
  let shuttingDown = false;

  const shutdown = (code: number) => {
    if (shuttingDown) {
      return;
    }

    shuttingDown = true;

    for (const child of children) {
      child.kill('SIGTERM');
    }

    process.exit(code);
  };

  process.on('SIGINT', () => shutdown(130));
  process.on('SIGTERM', () => shutdown(143));

  if (!(await daemonUp())) {
    const daemon = spawn(daemonBin, ['serve', '--listen', listen], {
      cwd: root,
      stdio: 'inherit',
      shell: onWindows,
    });

    children.push(daemon);
    daemon.on('exit', (code) => shutdown(code ?? 1));

    await waitForDaemon();
  }

  const web = spawn('bun', ['run', 'dev:web'], {
    cwd: root,
    stdio: 'inherit',
    shell: onWindows,
    env: { ...process.env, HARNESS_KANBAN_TOKEN: token },
  });

  children.push(web);
  web.on('exit', (code) => shutdown(code ?? 1));

  console.log(`board: http://localhost:5173 (api proxied to ${base})`);
}

main().catch((error) => {
  console.error(error instanceof Error ? error.message : error);
  process.exit(1);
});
