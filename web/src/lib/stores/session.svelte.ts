import { api, UnauthorizedError } from '$lib/api/client';

export type SessionState = 'unknown' | 'signed-in' | 'signed-out';

class SessionStore {
  state = $state<SessionState>('unknown');
  error = $state<string | null>(null);

  constructor() {
    api.onAuthChange = (signedIn) => {
      this.state = signedIn ? 'signed-in' : 'signed-out';
    };
  }

  async signIn(token: string): Promise<void> {
    this.error = null;

    try {
      await api.createSession(token.trim());
    } catch (error) {
      this.error =
        error instanceof UnauthorizedError ? 'That token was not accepted.' : 'Could not reach the daemon.';
    }
  }

  async signOut(): Promise<void> {
    try {
      await api.deleteSession();
      this.state = 'signed-out';
    } catch (error) {
      // A 401 means the session was already revoked or expired: the user is signed out either way.
      if (error instanceof UnauthorizedError) {
        this.state = 'signed-out';
        return;
      }

      this.error = 'Could not sign out.';
    }
  }
}

export const session = new SessionStore();
