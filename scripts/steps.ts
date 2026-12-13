// The step list `bun dev` prints while it gets the harness ready: one line per step, a spinner while it runs, then
// ✓ (done), ⚠ (done with a warning, startup goes on) or ✗ (failed, startup stops) with what it found and how long it
// took. Without a terminal (piped into a file or CI) each step prints a start line and an end line instead.

const tty = Boolean(process.stdout.isTTY);
const color = tty && !process.env.NO_COLOR;
const frames = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
const labelWidth = 14;

function paint(code: number, text: string): string {
  return color ? `\x1b[${code}m${text}\x1b[0m` : text;
}

export const dim = (text: string) => paint(2, text);
export const bold = (text: string) => paint(1, text);
export const green = (text: string) => paint(32, text);
export const yellow = (text: string) => paint(33, text);
export const red = (text: string) => paint(31, text);
export const cyan = (text: string) => paint(36, text);

/** Strips colour codes, so lines of other programs can be read and shown in a step's detail. */
export function plain(text: string): string {
  // eslint-disable-next-line no-control-regex
  return text.replace(/\x1b\[[0-9;?]*[A-Za-z]/g, '');
}

function seconds(started: number): string {
  return `${((performance.now() - started) / 1000).toFixed(1)}s`;
}

/** Cuts `text` to what fits on the rest of the terminal line after the label. */
function fit(text: string): string {
  const width = (process.stdout.columns || 100) - labelWidth - 14;

  return text.length > width ? `${text.slice(0, Math.max(0, width - 1))}…` : text;
}

/** A step that is running; finish it with `done`, `warn` or `fail`. */
export class Step {
  private readonly started = performance.now();
  private detail = '';
  private frame = 0;
  private readonly timer: ReturnType<typeof setInterval> | undefined;
  private ended = false;

  constructor(private readonly label: string) {
    if (tty) {
      this.timer = setInterval(() => this.draw(), 80);
      this.draw();
    } else {
      console.log(`… ${label}`);
    }
  }

  /** What the step is doing right now, shown next to the spinner. */
  update(detail: string): void {
    this.detail = plain(detail).trim();
  }

  done(result = ''): void {
    this.end(green('✓'), result);
  }

  /** Done, but something is not as it should be; startup goes on. */
  warn(result: string): void {
    this.end(yellow('⚠'), yellow(result));
  }

  fail(result: string): void {
    this.end(red('✗'), red(result));
  }

  private draw(): void {
    const spinner = cyan(frames[this.frame++ % frames.length]);
    const line = `  ${spinner} ${this.label.padEnd(labelWidth)} ${dim(fit(this.detail))}`;

    process.stdout.write(`\r\x1b[2K${line}`);
  }

  private end(mark: string, result: string): void {
    if (this.ended) {
      return;
    }

    this.ended = true;
    clearInterval(this.timer);

    const line = `  ${mark} ${this.label.padEnd(labelWidth)} ${result} ${dim(seconds(this.started))}`;

    process.stdout.write(tty ? `\r\x1b[2K${line}\n` : `${line}\n`);
  }
}

/** Runs `work` as one step: ✓ with what it returns, ✗ (and the error passed on) when it throws. */
export async function step<T>(
  label: string,
  work: (step: Step) => Promise<T>,
  result?: (value: T) => string,
): Promise<T> {
  const current = new Step(label);

  try {
    const value = await work(current);

    current.done(result ? result(value) : '');

    return value;
  } catch (error) {
    current.fail(error instanceof Error ? error.message.split('\n')[0] : String(error));

    throw error;
  }
}
