# Reactor round 2 browser report

Tested a2dfcda with Playwright, a built Vite preview, fixture API responses, a preference handler retaining PUT values across reloads and simulated EventSource messages.

## Reproduced in Chromium and Firefox

1. At 1440×900 with normal motion, put two tickets in Development and leave Test empty.
2. Send separate `ticket.moved` updates to Test about 100 ms apart, one for each ticket. Use increasing activity IDs and include each updated ticket.
3. Compare the first landing reticle with the diamond after the flights disappear. Both browsers targeted (708.906, 748.964) then placed the diamond at (727.796, 731.806). The second diamond stayed at its target. The first jumps about 25.5 SVG units when the flight ends.

Run `bun run test Reactor.test.ts -t "lands concurrent arrivals"` for the same failure from Backlog to Spec. The test compares landing shockwave centers with the final slots. The other concurrent move test verifies cancellation on unmount.

## Browser matrix

Run `bun run build` then `bunx vite preview --config web/vite.config.ts`. Use tickets in all nine columns and two in Development. For each size and motion setting, choose Reactor from Classic, reload, then move one Development ticket to Test. Confirm a single flight and activity entry. Reduced motion should have the entry with zero flights and zero active document animations. Use Enter on Test, then Enter and Escape on the moved diamond and its focus card separately. Check that the background becomes inert and focus returns to the exact opener. All twelve runs passed these checks without console errors or page exceptions.

Columns show 1024×768, 1440×900 and 1920×1080. Rows show Chromium and Firefox mid-flight, then Chromium and Firefox with reduced motion.

![Reactor browser matrix](reactor-r2.jpg)

## Coverage limits

The browser runs used programmatic focus and Enter. They did not traverse the whole Tab order, submit detail actions, connect to a live daemon, benchmark frame times, measure contrast or compare Classic pixel by pixel. The web suites cover layout boundaries, overflow, grouped filtering, replay, transitions, metrics and preference rollback. Daemon tests check preference storage and invalid updates separately.
