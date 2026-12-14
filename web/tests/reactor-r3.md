# Reactor round 3 browser report

Tested e4d5cbe. The two-arrival regression from round 2 passes. Moving **one ticket twice** during flight still flashes the wrong sector in Chromium and Firefox.

## Reproduce the landing error

Run `bun run test Reactor.test.ts -t "flashes the current sector"` or follow these steps at 1440×900 with normal motion.

1. Move ticket 1 from Backlog to Spec with a fresh `ticket.moved` event containing its updated ticket.
2. After 900 ms, while the comet is visible, move ticket 1 to Development with a higher activity ID.
3. At landing, inspect `.sector.flash`. The shockwaves are in Development, but Spec lights up. The test expects Development. As a control, moving to Design instead correctly flashes the shared Spec sector.

![Firefox shows a bright Spec sector above the landing rings in Development](reactor-r3-landing.jpg)

## Browser matrix

Run `bun run build` and `bunx vite preview --config web/vite.config.ts`. I used Playwright with fixture API responses, a preference handler retaining PUT values across reloads and simulated EventSource messages.

- Put one ticket each in Backlog, Design, Security Review, Awaiting Approval, Merge, Done and Cancelled. Put two in Development and leave Test empty.
- Choose Reactor on Classic, verify the saved value, reload and check for nine sectors and zero flights. Move both Development tickets to Test 100 ms apart. Verify the second activity entry and two flights at about 1.2 seconds. With reduced motion expect zero flights and zero document animations.
- Compare the pill and tiles widths with the corresponding side panels. After landing, press Enter on Test. Open the moved diamond and its focus card separately with Enter. Check the inert background and Escape focus return to each opener.

All twelve cases passed with no console errors or page exceptions using complete fixtures. The initial test stub omitted the detail route array and caused exceptions. I corrected the fixture and reran the matrix.

In a separate reduced-motion pass at all six browser sizes, Tab from the first sector reached all nine ticket IDs. Both core text bounding boxes fit within the 108-unit disc radius with the furthest corner under 75 units from the center.

Columns are 1024×768, 1440×900 and 1920×1080. Rows show Chromium and Firefox mid-flight, then Chromium and Firefox with reduced motion.

![Reactor at three sizes in both browsers and motion settings](reactor-r3.jpg)

## Coverage and limits

The existing layout tests cover 5/12 row boundaries, overflow, spacing, tones and curve timing. Component and store tests cover filtered grouping, replay, cleanup, request failures and preference rollback. Metric tests cover board and usage calculations. Daemon API tests check independent preference updates and invalid values. The dependency manifests and lockfiles are unchanged from the pre-ticket branch.

Browser checks used simulated events and did not submit detail mutations, benchmark Firefox frames, audit WCAG contrast or pixel-compare Classic.
