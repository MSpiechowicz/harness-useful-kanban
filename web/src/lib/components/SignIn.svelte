<script lang="ts">
  import { session } from '$lib/stores/session.svelte';

  let mode = $state<'token' | 'password'>('token');
  let token = $state('');
  let username = $state('');
  let password = $state('');
  let busy = $state(false);

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();

    busy = true;

    if (mode === 'token') {
      if (token.trim() !== '') {
        await session.signIn(token);
      }
    } else if (username.trim() !== '' && password !== '') {
      await session.signInPassword(username, password);
    }

    busy = false;
  }
</script>

<div class="grid h-full place-items-center p-gutter">
  <form class="w-full max-w-sm rounded-lg border border-line bg-surface-1 p-5 shadow-raised" onsubmit={submit}>
    <h1 class="text-xl">Sign in</h1>

    <div class="mt-4 grid grid-cols-2 gap-1 rounded-md border border-line bg-surface-2 p-1" role="tablist" aria-label="Sign-in method">
      <button
        type="button"
        role="tab"
        class="btn btn-ghost btn-sm"
        class:btn-primary={mode === 'token'}
        aria-selected={mode === 'token'}
        onclick={() => (mode = 'token')}>Token</button
      >
      <button
        type="button"
        role="tab"
        class="btn btn-ghost btn-sm"
        class:btn-primary={mode === 'password'}
        aria-selected={mode === 'password'}
        onclick={() => (mode = 'password')}>Password</button
      >
    </div>

    {#if mode === 'token'}
      <p class="mt-4 text-sm text-fg-2">
        Paste the daemon token. <code class="font-mono text-xs">harness-useful-kanban token</code> prints it.
      </p>

      <label class="label mt-4" for="token">Token</label>
      <input
        id="token"
        class="field font-mono"
        type="password"
        autocomplete="off"
        spellcheck="false"
        aria-invalid={session.error ? 'true' : undefined}
        bind:value={token}
      />
    {:else}
      <p class="mt-4 text-sm text-fg-2">
        Sign in as a board user. <code class="font-mono text-xs">harness-useful-kanban user add NAME</code> adds one.
      </p>

      <label class="label mt-4" for="username">Username</label>
      <input
        id="username"
        class="field"
        type="text"
        autocomplete="username"
        spellcheck="false"
        aria-invalid={session.error ? 'true' : undefined}
        bind:value={username}
      />

      <label class="label mt-3" for="password">Password</label>
      <input
        id="password"
        class="field"
        type="password"
        autocomplete="current-password"
        aria-invalid={session.error ? 'true' : undefined}
        bind:value={password}
      />
    {/if}

    {#if session.error}
      <p role="alert" class="notice-error mt-3">{session.error}</p>
    {/if}

    <button type="submit" class="btn btn-primary mt-5 w-full" disabled={busy}>Sign in</button>
  </form>
</div>
