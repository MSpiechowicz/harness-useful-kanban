import { api, UnauthorizedError } from '$lib/api/client';
import type { SignInBody } from '$lib/api/types';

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
    await this.submit({ token: token.trim() }, 'That token was not accepted.');
  }

  async signInPassword(username: string, password: string): Promise<void> {
    await this.submit({ username: username.trim(), password }, 'That username or password was not accepted.');
  }

  private async submit(body: SignInBody, rejected: string): Promise<void> {
    this.error = null;

    try {
      await api.createSession(body);
    } catch (error) {
      this.error = error instanceof UnauthorizedError ? rejected : 'Could not reach the daemon.';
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
