<script lang="ts">
  import { session } from '$lib/stores/session.svelte';

  let token = $state('');
  let busy = $state(false);

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();

    if (token.trim() === '') {
      return;
    }

    busy = true;
    await session.signIn(token);
    busy = false;
  }
</script>

<div class="grid h-full place-items-center p-gutter">
  <form class="w-full max-w-sm rounded-lg border border-line bg-surface-1 p-6 shadow-raised" onsubmit={submit}>
    <h1 class="text-xl">Sign in</h1>
    <p class="mt-1 text-sm text-fg-2">
      Paste the daemon token. <code class="font-mono text-xs">harness-useful-kanban token</code> prints it.
    </p>

    <label class="label mt-6" for="token">Token</label>
    <input
      id="token"
      class="field font-mono"
      type="password"
      autocomplete="off"
      spellcheck="false"
      aria-invalid={session.error ? 'true' : undefined}
      bind:value={token}
    />

    {#if session.error}
      <p role="alert" class="notice-error mt-3">{session.error}</p>
    {/if}

    <button type="submit" class="btn btn-primary mt-6 w-full" disabled={busy}>Sign in</button>
  </form>
</div>
