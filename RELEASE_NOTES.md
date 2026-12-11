# Release notes

## Unreleased

- History: Large per-line history files now load faster with less temporary memory.
- Readline: Keep cursor placement accurate with wide prompt glyphs, preserve wrapped multiline prompts through consecutive terminal widenings, and retain the prompt tail SGR style during automatic widening.
- Readline: Keep ANSI-colored prompts intact when recalling a short entry after a wrapped history entry in the C locale.
