# Release notes

## Unreleased

- Readline: Add an opt-in right-side prompt that hides when it would overlap or wrap.
- History: Large per-line history files now load faster with less temporary memory.
- Readline: Keep cursor placement accurate with wide prompt glyphs, preserve wrapped multiline prompts through consecutive terminal widenings, and retain the prompt tail SGR style during automatic widening.
- Readline: Keep ANSI-colored prompts intact when recalling a short entry after a wrapped history entry in the C locale.
- Readline: Preserve the full green prompt and cursor when returning to the start of a 90-byte ASCII line across an 80-column wrap in the C locale; Readline 8.3 patch 6 clips the first four prompt cells and resets its color in this case.
