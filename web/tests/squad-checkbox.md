# Squad checkbox browser checks

Use a disposable board in dark mode. Open Settings → Squad → Backend → Agent.
Repeat at viewport widths of 320, 639, 640 and 1280 CSS pixels.

1. Check that the CLAUDE.md title and checkbox have the same vertical center.
   The box should fit inside the viewport and the description should start below
   both elements, including when it wraps.
2. With the box unchecked, look for a visible border on the dark surface.
   Hover to check the accent border, then move the pointer away.
3. Focus Disallowed tools and press Tab. Look for an outline around the box.
   Press Space and check for an accent background and a white tick. Press Space
   again to clear it. Click the title and then the box to toggle twice.
4. Save the opposite of the original value. Reload and reopen the same role
   and tab. Verify the saved value, then restore and save the original.
5. Compare against the previous build at the same width. Permission mode should
   stack below its label through 639px and sit beside it from 640px. Disallowed
   tools and Extra prompt should stay below their labels. Compare default and
   stacked rows in the remaining settings sections for spacing or width changes.

Run `bun run test Squad.test.ts` for both saved boolean values, isolation of
other roles, and the rejected PUT followed by discard.
