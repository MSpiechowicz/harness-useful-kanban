import { api } from '$lib/api/client';
import type { WaitingReason } from '$lib/api/types';
import { blockedLabel } from '$lib/jobs';

/** How long `refresh` waits for more changes before it asks, so a burst of events costs one request. */
const REFRESH_DELAY_MS = 200;

/** Why each queued job still waits, by job id; kept apart from the board's cards, which are rebuilt by every event. */
class QueueStore {
  private reasons = $state.raw(new Map<number, WaitingReason>());
  private request = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;

  /** Reads the queue now. A failure keeps what is shown: the reasons are secondary to the board. */
  async load(): Promise<void> {
    clearTimeout(this.timer);

    const current = ++this.request;

    try {
      const status = await api.queue();

      if (current === this.request) {
        this.reasons = new Map(status.waiting.map((entry) => [entry.job_id, entry.reason]));
      }
    } catch {
      // Keep the last reasons.
    }
  }

  /** Reads the queue soon; calls close together share one request. */
  refresh(): void {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.load(), REFRESH_DELAY_MS);
  }

  /** How many queued jobs the daemon last reported. */
  get count(): number {
    return this.reasons.size;
  }

  /** Why the queued job waits; undefined when it is not queued or the reason is not known yet. */
  reasonFor(jobId: number): WaitingReason | undefined {
    return this.reasons.get(jobId);
  }

  /** The reason a job cannot start, only when something must change first; undefined for ordinary queueing. */
  blockingFor(jobId: number): WaitingReason | undefined {
    const reason = this.reasons.get(jobId);

    return reason && blockedLabel(reason) !== undefined ? reason : undefined;
  }

  reset(): void {
    clearTimeout(this.timer);
    this.request += 1;
    this.reasons = new Map();
  }
}

export const queue = new QueueStore();
