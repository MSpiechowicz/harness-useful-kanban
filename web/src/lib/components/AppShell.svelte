<script lang="ts">
  import { untrack } from 'svelte';

  import { isTypingTarget } from '$lib/format';
  import { board } from '$lib/stores/board.svelte';
  import { preferences } from '$lib/stores/preferences.svelte';
  import { BOARD_HREF, router } from '$lib/stores/route.svelte';
  import { session } from '$lib/stores/session.svelte';

  import Board from './Board.svelte';
  import NewTicketForm from './NewTicketForm.svelte';
  import SignIn from './SignIn.svelte';
  import TicketDetail from './TicketDetail.svelte';
  import TopBar from './TopBar.svelte';
  import Settings from './settings/Settings.svelte';

  let newTicketOpen = $state(false);

  // Connected unless known to be signed out. The first board fetch is also the sign-in probe: a 401
  // flips the session to signed out, which stops the stream.
  const active = $derived(session.state !== 'signed-out');

  $effect(() => {
    if (!active) {
      untrack(() => board.reset());

      return;
    }

    return untrack(() => board.connect());
  });

  $effect(() => {
    if (session.state === 'signed-in') {
      untrack(() => void preferences.load().catch(() => {}));
    }
  });

  function closeDetail(): void {
    const route = router.route;

    router.go(BOARD_HREF);

    if (route.name === 'ticket') {
      document.querySelector<HTMLElement>(`[data-ticket-id="${route.id}"]`)?.focus();
    }
  }

  function onKeydown(event: KeyboardEvent): void {
    if (session.state !== 'signed-in') {
      return;
    }

    if (event.key === 'Escape') {
      if (newTicketOpen) {
        newTicketOpen = false;
      } else if (router.route.name !== 'board') {
        closeDetail();
      }

      return;
    }

    const plainKey = !event.ctrlKey && !event.metaKey && !event.altKey;

    if (event.key === 'n' && plainKey && !newTicketOpen && !isTypingTarget(event.target)) {
      event.preventDefault();
      newTicketOpen = true;
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

{#if session.state === 'signed-out'}
  <SignIn />
{:else if session.state === 'signed-in'}
  <div class="flex h-full flex-col">
    <TopBar onNewTicket={() => (newTicketOpen = true)} />

    <main class="relative min-h-0 flex-1">
      {#if router.route.name === 'settings'}
        <div class="mx-auto max-w-4xl overflow-y-auto p-gutter">
          <Settings page={router.route.page} />
        </div>
      {:else}
        <Board />

        {#if router.route.name === 'ticket'}
          {#key router.route.id}
            <TicketDetail id={router.route.id} onClose={closeDetail} />
          {/key}
        {/if}
      {/if}
    </main>
  </div>

  {#if newTicketOpen}
    <NewTicketForm onClose={() => (newTicketOpen = false)} />
  {/if}
{/if}
