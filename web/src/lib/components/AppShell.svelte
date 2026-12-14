<script lang="ts">
  import { tick, untrack } from 'svelte';

  import { isDraftTarget, isTypingTarget, isWidgetTarget } from '$lib/format';
  import { board } from '$lib/stores/board.svelte';
  import { preferences } from '$lib/stores/preferences.svelte';
import { projects } from '$lib/stores/projects.svelte';
  import { BOARD_HREF, router } from '$lib/stores/route.svelte';
  import { session } from '$lib/stores/session.svelte';

  import Board from './Board.svelte';
  import Reactor from './hud/Reactor.svelte';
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

  // The projects are read once signed in, and again whenever one is created, updated or deleted.
  $effect(() => {
    if (session.state !== 'signed-in') {
      untrack(() => projects.reset());

      return;
    }

    untrack(() => void projects.load().catch(() => {}));

    return board.onActivity((event) => {
      if (event.activity.kind.startsWith('project.')) {
        void projects.load().catch(() => {});
      }
    });
  });

  // The ticket whose card gets the focus once the board is showing again.
  let focusAfterBack: number | null = null;
  // The element that had the focus when the detail opened: the card or node the user chose, not just its ticket.
  let opener: HTMLElement | null = null;

  $effect.pre(() => {
    if (router.route.name === 'ticket') {
      const active = document.activeElement;

      if (active instanceof HTMLElement && active.closest('[data-ticket-id]') && !opener) {
        opener = active.closest<HTMLElement>('[data-ticket-id]');
      }
    } else if (router.route.name === 'board' && focusAfterBack === null) {
      opener = null;
    }
  });


  $effect(() => {
    if (router.route.name !== 'board' || focusAfterBack === null) {
      return;
    }

    const id = focusAfterBack;

    focusAfterBack = null;
    const target = opener?.isConnected ? opener : null;

    opener = null;
    void tick().then(() => (target ?? document.querySelector<HTMLElement>(`[data-ticket-id="${id}"]`))?.focus());
  });

  function closeDetail(): void {
    const route = router.route;

    if (route.name === 'ticket') {
      focusAfterBack = route.id;
    }

    router.go(BOARD_HREF);
  }

  function onKeydown(event: KeyboardEvent): void {
    if (session.state !== 'signed-in') {
      return;
    }

    if (event.key === 'Escape') {
      // A Select, menu or dialog that used the key has said so; typing in a field keeps it too.
      if (event.defaultPrevented) {
        return;
      }

      if (newTicketOpen) {
        newTicketOpen = false;
      } else if (router.route.name === 'ticket' && !isTypingTarget(event.target) && !isDraftTarget(event.target)) {
        closeDetail();
      }

      return;
    }

    const plainKey = !event.ctrlKey && !event.metaKey && !event.altKey;

    const shortcutFree = !event.defaultPrevented && !isTypingTarget(event.target) && !isWidgetTarget(event.target);

    if (event.key === 'n' && plainKey && !newTicketOpen && shortcutFree) {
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
        <div class="h-full overflow-y-auto [scrollbar-gutter:stable]">
          <div class="mx-auto max-w-6xl p-gutter">
            <Settings page={router.route.page} />
          </div>
        </div>
      {:else if preferences.boardView === 'reactor' && (router.route.name === 'board' || router.route.name === 'ticket')}
        <Reactor inert={router.route.name === 'ticket'} />
        {#if router.route.name === 'ticket'}
          <div class="hud-detail absolute inset-0 z-10" data-hud-detail>
            {#key router.route.id}
              <TicketDetail id={router.route.id} onBack={closeDetail} />
            {/key}
          </div>
        {/if}
      {:else if router.route.name === 'ticket'}
        {#key router.route.id}
          <TicketDetail id={router.route.id} onBack={closeDetail} />
        {/key}
      {:else}
        <Board />
      {/if}
    </main>
  </div>

  {#if newTicketOpen}
    <NewTicketForm onClose={() => (newTicketOpen = false)} />
  {/if}
{/if}

<style>
  /* The HUD only restyles the shell around the unchanged ticket detail. */
  .hud-detail {
    background: color-mix(in srgb, var(--canvas) 94%, transparent);
    backdrop-filter: blur(6px);
    box-shadow: inset 0 0 0 1px rgb(56 225 255 / 0.45);
  }
</style>
