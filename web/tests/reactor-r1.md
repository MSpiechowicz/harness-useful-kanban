# Reactor round 1 browser report

Tested build 7636d3c using Playwright with Chromium and Firefox. The built UI ran against fixture API responses, a preference handler retaining PUT values across reloads, and a simulated EventSource. No browser console errors or uncaught exceptions were observed.

1. Run `bun run build` and `bunx vite preview --config web/vite.config.ts`. Use a signed-in board with tickets in all stations and two in Development.
2. Start on Classic, choose Reactor and reload. Repeat at 1024×768, 1440×900 and 1920×1080 with normal and reduced motion. Check the stage, core, side panels and dock. The left pill and right tiles matched their respective column widths at all sizes.
3. Deliver a fresh `ticket.moved` event from Dev to Test with the updated ticket. Check Activity and capture the stage after about 1.2 seconds. Both engines showed one flight and logged the move. With reduced motion both logged the move with no flight or active document animations.
4. At 1920×1080 with reduced motion, select Test with Enter, Tab to the moved ticket's diamond, press Enter, then Esc. Repeat from its focus card. The detail opened with the background inert. Both paths returned focus to the diamond. The second should return to the card.

![Chromium and Firefox at three sizes, mid-flight and with reduced motion](reactor-r1.jpg)

## Automated coverage

Run `bun run test --maxWorkers=2`. Reactor.test.ts checks grouped overflow, filtering, replay, transition phases, cleanup after landing, snapshot replacement, reduced motion and rejected switch UI. AppShell.test.ts reproduces the focus failure. preferences.test.ts reproduces a second failure by switching Classic → Reactor → Classic before either save completes and returning HTTP 503 twice. The store ends on Reactor despite neither save succeeding.

The browser checks did not exercise a live daemon connection or submit move, approval or comment actions. Contrast, animation frame times, exact Classic visual parity and simultaneous flights were not independently measured.
