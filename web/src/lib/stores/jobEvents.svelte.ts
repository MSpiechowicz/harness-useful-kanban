import type { JobEventNotice } from '$lib/api/types';

type Listener = (event: JobEventNotice) => void;

/**
 * Hands the live `job.event` messages of the stream to the logs that show them. A log subscribes to one job and
 * watches `epoch`: it changes whenever the stream (re)opens, because events are not replayed and the log then
 * reads its history again.
 */
class JobEventBus {
  epoch = $state(0);

  private listeners = new Map<number, Set<Listener>>();

  /** Returns a function that stops listening. */
  subscribe(jobId: number, listener: Listener): () => void {
    const forJob = this.listeners.get(jobId) ?? new Set<Listener>();

    forJob.add(listener);
    this.listeners.set(jobId, forJob);

    return () => {
      forJob.delete(listener);

      if (forJob.size === 0) {
        this.listeners.delete(jobId);
      }
    };
  }

  publish(event: JobEventNotice): void {
    for (const listener of this.listeners.get(event.job_id) ?? []) {
      listener(event);
    }
  }

  reset(): void {
    this.epoch += 1;
  }
}

export const jobEvents = new JobEventBus();
