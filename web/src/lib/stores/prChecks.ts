import { api } from '$lib/api/client';
import type { PrStatus } from '$lib/api/types';

/** Both views share the result and any request still running during navigation. */
class Checks {
  status: PrStatus | null = null;
  updated = 0;
  pending?: Promise<PrStatus>;

  constructor(readonly key: string) {}

  load(id: number): Promise<PrStatus> {
    this.pending ??= api.prStatus(id).then((status) => {
      this.status = status;
      this.updated = Date.now();
      return status;
    }).catch((error) => {
      this.status = null;
      this.updated = 0;
      throw error;
    }).finally(() => {
      this.pending = undefined;
    });
    return this.pending;
  }
}

export const prChecks = new Map<number, Checks>();

export function checksFor(id: number, key: string): Checks {
  const existing = prChecks.get(id);
  if (existing?.key === key) return existing;
  const entry = new Checks(key);
  prChecks.set(id, entry);
  return entry;
}
