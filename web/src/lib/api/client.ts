import type {
  ActivityPage,
  Attachment,
  ApiErrorBody,
  BoardSnapshot,
  Comment,
  CommentPage,
  DataInfo,
  DataUpdate,
  DetectedProject,
  FolderListing,
  Job,
  JobEventPage,
  JobPage,
  Preferences,
  PreferencesUpdate,
  ProjectInfo,
  PrStatus,
  PrAction,
  ProjectPayload,
  QueueStatus,
  SessionInfo,
  SignInBody,
  SquadPayload,
  SquadStatus,
  StationId,
  Ticket,
} from './types';

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = 'ApiError';
  }
}

export class UnauthorizedError extends ApiError {
  constructor(message: string) {
    super(401, 'unauthorized', message);
    this.name = 'UnauthorizedError';
  }
}

interface RequestOptions {
  body?: unknown;
  /** A raw body sent as it is, with its own content type (an upload); `body` is JSON. */
  blob?: Blob;
  /** Whether the outcome says anything about being signed in (false for the sign-out call). */
  trackAuth?: boolean;
}

/**
 * Thin fetch wrapper for `/api`. The session cookie is HttpOnly, so "signed in" is only learned from the
 * answers: a 401 means signed out, any other success means signed in. `onAuthChange` reports both.
 */
export class ApiClient {
  onAuthChange: (signedIn: boolean) => void = () => {};

  board(): Promise<BoardSnapshot> {
    return this.request('GET', '/api/board');
  }

  ticket(id: number): Promise<Ticket> {
    return this.request('GET', `/api/tickets/${id}`);
  }

  createTicket(title: string, description?: string, project?: number): Promise<Ticket> {
    return this.request('POST', '/api/tickets', {
      body: { title, ...(description ? { description } : {}), ...(project === undefined ? {} : { project }) },
    });
  }

  /** Stores an image the daemon then serves at `url` (`GET /api/attachments/<id>`); a 413 when it is too big, a 415 when it is not an image. */
  uploadAttachment(file: Blob): Promise<Attachment> {
    return this.request('POST', '/api/attachments', { blob: file });
  }

  prStatus(id: number): Promise<PrStatus> {
    return this.request('GET', `/api/tickets/${id}/pr`);
  }

  prAction(id: number, body: PrAction): Promise<Ticket> {
    return this.request('POST', `/api/tickets/${id}/pr`, { body });
  }

  moveTicket(id: number, station: StationId): Promise<Ticket> {
    return this.request('POST', `/api/tickets/${id}/move`, { body: { station } });
  }

  /** The activity log, newest first; `before` pages back. */
  activity(before?: number, limit?: number): Promise<ActivityPage> {
    const params = new URLSearchParams();

    if (before !== undefined) {
      params.set('before', String(before));
    }
    if (limit !== undefined) {
      params.set('limit', String(limit));
    }

    const query = params.size > 0 ? `?${params}` : '';

    return this.request('GET', `/api/activity${query}`);
  }

  ticketActivity(id: number, before?: number): Promise<ActivityPage> {
    const query = before === undefined ? '' : `?before=${before}`;

    return this.request('GET', `/api/tickets/${id}/activity${query}`);
  }

  /** A ticket's comments, oldest first; `after` is the id of the last comment already held. */
  comments(id: number, after?: number): Promise<CommentPage> {
    const query = after === undefined ? '' : `?after=${after}`;

    return this.request('GET', `/api/tickets/${id}/comments${query}`);
  }

  addComment(id: number, body: string): Promise<Comment> {
    return this.request('POST', `/api/tickets/${id}/comments`, { body: { body } });
  }

  /** A ticket's jobs, newest first. */
  jobs(options: { ticket: number; before?: number }): Promise<JobPage> {
    const query = new URLSearchParams({ ticket: String(options.ticket) });

    if (options.before !== undefined) {
      query.set('before', String(options.before));
    }

    return this.request('GET', `/api/jobs?${query}`);
  }

  dispatchJob(ticketId: number): Promise<Job> {
    return this.request('POST', '/api/jobs', { body: { ticket: ticketId } });
  }

  /** What a job's agent did, oldest first; `after` is the id of the last event already held. */
  jobEvents(id: number, options: { after?: number; limit?: number } = {}): Promise<JobEventPage> {
    const query = new URLSearchParams();

    if (options.after !== undefined) {
      query.set('after', String(options.after));
    }
    if (options.limit !== undefined) {
      query.set('limit', String(options.limit));
    }

    const suffix = query.size > 0 ? `?${query}` : '';

    return this.request('GET', `/api/jobs/${id}/events${suffix}`);
  }

  answerQuestion(ticket: number, answer: string): Promise<Ticket> {
    return this.request('POST', `/api/tickets/${ticket}/answer`, { body: { answer } });
  }

  cancelJob(id: number): Promise<Job> {
    return this.request('POST', `/api/jobs/${id}/cancel`);
  }

  /** Every queued job with the reason it still waits. */
  queue(): Promise<QueueStatus> {
    return this.request('GET', '/api/queue');
  }

  /** The squad as it stands: every role with its seats and queue. */
  squad(): Promise<SquadStatus> {
    return this.request('GET', '/api/squad');
  }

  /** Replaces the whole squad; applies to jobs queued from then on. A 400 changes nothing. */
  setSquad(squad: SquadPayload): Promise<SquadStatus> {
    return this.request('PUT', '/api/squad', { body: squad });
  }

  /** Re-reads the `[squad]` tables from the daemon's config file into the database. */
  importSquad(): Promise<SquadStatus> {
    return this.request('POST', '/api/squad/import', { body: {} });
  }

  /** Every project, ordered by id. */
  projects(): Promise<ProjectInfo[]> {
    return this.request('GET', '/api/projects');
  }

  projectById(id: number): Promise<ProjectInfo> {
    return this.request('GET', `/api/projects/${id}`);
  }

  /** Adds a project; a 400 (a plain forge without a repo, a name already taken) changes nothing. */
  createProject(project: ProjectPayload): Promise<ProjectInfo> {
    return this.request('POST', '/api/projects', { body: project });
  }

  /** Reads a local git checkout for the project form; a 400 when the path is not one. Nothing is saved. */
  detectProject(repo: string): Promise<DetectedProject> {
    return this.request('POST', '/api/projects/detect', { body: { repo } });
  }

  /** The sub-folders of `path` (the daemon user's home when left out); a 400 when it cannot be read. */
  listFolders(path?: string): Promise<FolderListing> {
    return this.request('POST', '/api/projects/folders', { body: path ? { path } : {} });
  }

  /** Replaces the whole project, name included; applies without a restart. A 400 changes nothing. */
  updateProject(id: number, project: ProjectPayload): Promise<ProjectInfo> {
    return this.request('PUT', `/api/projects/${id}`, { body: project });
  }

  /** Removes a project; a 409 when tickets still use it. */
  async deleteProject(id: number): Promise<void> {
    await this.request('DELETE', `/api/projects/${id}`);
  }

  /** The default project, the `[project]` table as the daemon runs with it. */
  project(): Promise<ProjectInfo> {
    return this.request('GET', '/api/project');
  }

  /** Replaces the whole project; applies without a restart. A 400 changes nothing. */
  setProject(project: ProjectPayload): Promise<ProjectInfo> {
    return this.request('PUT', '/api/project', { body: project });
  }

  /** Re-reads the `[project]` table from the daemon's config file into the database. */
  importProject(): Promise<ProjectInfo> {
    return this.request('POST', '/api/project/import', { body: {} });
  }

  /** Where the daemon keeps its files: data dir, database, token file, config file. */
  data(): Promise<DataInfo> {
    return this.request('GET', '/api/data');
  }

  updateData(update: DataUpdate): Promise<DataInfo> {
    return this.request('PUT', '/api/data', { body: update });
  }

  autopilot(): Promise<{ enabled: boolean }> {
    return this.request('GET', '/api/autopilot');
  }

  setAutopilot(enabled: boolean): Promise<{ enabled: boolean }> {
    return this.request('PUT', '/api/autopilot', { body: { enabled } });
  }

  preferences(): Promise<Preferences> {
    return this.request('GET', '/api/preferences');
  }

  setPreferences(preferences: PreferencesUpdate): Promise<Preferences> {
    return this.request('PUT', '/api/preferences', { body: preferences });
  }

  async createSession(body: SignInBody): Promise<void> {
    await this.request('POST', '/api/session', { body });
  }

  session(): Promise<SessionInfo> {
    return this.request('GET', '/api/session');
  }

  async deleteSession(): Promise<void> {
    await this.request('DELETE', '/api/session', { trackAuth: false });
  }

  private async request<T>(method: string, path: string, options: RequestOptions = {}): Promise<T> {
    const { body, blob, trackAuth = true } = options;
    const headers: Record<string, string> = {};

    if (method !== 'GET') {
      headers['X-Harness-Kanban'] = '1';
    }
    if (blob !== undefined) {
      headers['Content-Type'] = blob.type;
    } else if (body !== undefined) {
      headers['Content-Type'] = 'application/json';
    }

    const response = await fetch(path, {
      method,
      headers,
      credentials: 'same-origin',
      body: blob ?? (body === undefined ? undefined : JSON.stringify(body)),
    });

    if (response.status === 401) {
      if (trackAuth) {
        this.onAuthChange(false);
      }

      throw new UnauthorizedError((await readError(response)).message);
    }

    if (!response.ok) {
      const error = await readError(response);

      throw new ApiError(response.status, error.error, error.message);
    }

    if (trackAuth) {
      this.onAuthChange(true);
    }

    if (response.status === 204) {
      return undefined as T;
    }

    return (await response.json()) as T;
  }
}

async function readError(response: Response): Promise<ApiErrorBody> {
  try {
    const body = (await response.json()) as Partial<ApiErrorBody>;

    return { error: body.error ?? 'internal', message: body.message ?? response.statusText };
  } catch {
    return { error: 'internal', message: response.statusText };
  }
}

export const api = new ApiClient();
