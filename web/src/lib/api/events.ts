import { UnauthorizedError } from './client';
import { ACTIVITY_KINDS, type JobEventNotice, type StreamEvent } from './types';

export type StreamStatus = 'connecting' | 'live' | 'reconnecting';

export interface StreamOptions {
  /** Runs before every connection, the first included: refetches the board so the cursor is current. */
  prepare: () => Promise<void>;
  /** The activity id to resume after, read when each connection opens. */
  cursor: () => number;
  onEvent: (event: StreamEvent) => void;
  /** A job's agent did something. These have no id: they are not replayed, so a log reloads its history on `onOpen`. */
  onJobEvent?: (event: JobEventNotice) => void;
  /** The set of connected runners changed (connected, left, or offers something new). No id: not replayed. */
  onRunners?: () => void;
  /** Runs when a connection opens, so what was missed before it can be read again. */
  onOpen?: () => void;
  onStatus: (status: StreamStatus) => void;
  createSource?: (url: string) => EventSource;
  retryDelays?: { min: number; max: number };
}

/**
 * Keeps one `/api/events` connection alive and returns a function that stops it.
 *
 * Every (re)connection is: refetch the board, then open the stream with `?after=<cursor>`. A `resync` event
 * or a dropped connection restarts that loop, so the board never depends on the browser's own retry. A 401
 * from the refetch ends the loop; the API client has already reported the sign-out.
 */
export function connectEvents(options: StreamOptions): () => void {
  const createSource = options.createSource ?? ((url: string) => new EventSource(url));
  const { min, max } = options.retryDelays ?? { min: 1000, max: 15000 };

  let stopped = false;
  let source: EventSource | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let delay = min;

  function scheduleRetry(): void {
    options.onStatus('reconnecting');
    timer = setTimeout(() => void connect(), delay);
    delay = Math.min(delay * 2, max);
  }

  function dropSource(): void {
    source?.close();
    source = null;
  }

  function restart(): void {
    dropSource();

    if (!stopped) {
      scheduleRetry();
    }
  }

  function resync(): void {
    dropSource();

    if (!stopped) {
      void connect();
    }
  }

  async function connect(): Promise<void> {
    try {
      await options.prepare();
    } catch (error) {
      if (error instanceof UnauthorizedError) {
        return;
      }
      if (!stopped) {
        scheduleRetry();
      }

      return;
    }

    if (stopped) {
      return;
    }

    source = createSource(`/api/events?after=${options.cursor()}`);
    source.onopen = () => {
      delay = min;
      options.onStatus('live');
      options.onOpen?.();
    };
    source.onerror = restart;
    source.addEventListener('resync', resync);

    source.addEventListener('job.event', (message) => {
      const event = parseJobEvent((message as MessageEvent<string>).data);

      if (event) {
        options.onJobEvent?.(event);
      }
    });

    source.addEventListener('runners.changed', () => options.onRunners?.());

    for (const kind of ACTIVITY_KINDS) {
      source.addEventListener(kind, (message) => {
        const event = parseEvent((message as MessageEvent<string>).data);

        if (event) {
          options.onEvent(event);
        }
      });
    }
  }

  void connect();

  return () => {
    stopped = true;
    clearTimeout(timer);
    dropSource();
  };
}

function parseEvent(data: string): StreamEvent | null {
  try {
    const parsed = JSON.parse(data) as Partial<StreamEvent>;

    return parsed.activity ? { activity: parsed.activity, ticket: parsed.ticket ?? null } : null;
  } catch {
    return null;
  }
}

function parseJobEvent(data: string): JobEventNotice | null {
  try {
    const parsed = JSON.parse(data) as Partial<JobEventNotice>;

    return typeof parsed.id === 'number' && typeof parsed.job_id === 'number' && parsed.data
      ? (parsed as JobEventNotice)
      : null;
  } catch {
    return null;
  }
}
