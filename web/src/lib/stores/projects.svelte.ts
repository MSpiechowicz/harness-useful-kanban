import { api } from '$lib/api/client';
import type { ProjectInfo } from '$lib/api/types';

/** The board's projects, read once and refreshed when a `project.*` event arrives. */
class ProjectsStore {
  list = $state.raw<ProjectInfo[]>([]);
  loaded = $state(false);

  /** More than one project: the ticket form asks which one, and cards and tickets name theirs. */
  get several(): boolean {
    return this.list.length >= 2;
  }

  async load(): Promise<void> {
    const projects = await api.projects();

    // A daemon that does not know projects answers something else; keep the board usable without them.
    this.list = Array.isArray(projects) ? projects : [];
    this.loaded = true;
  }

  /** A project's name when the board shows more than one project; null otherwise (or for an unknown id). */
  labelOf(id: number | null | undefined): string | null {
    if (id === null || id === undefined || !this.several) {
      return null;
    }

    return this.list.find((project) => project.id === id)?.name ?? null;
  }

  /** Replaces the list after the editor changed it, without another request. */
  set(projects: ProjectInfo[]): void {
    this.list = projects;
    this.loaded = true;
  }

  reset(): void {
    this.list = [];
    this.loaded = false;
  }
}

export const projects = new ProjectsStore();
