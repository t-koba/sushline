## Editing and terminal behavior

- Read limits share `ReadLimit` and `ReadOptions` across blocking, suspended,
  and host-driven reads. Embedders can choose post-dispatch byte, per-input-byte,
  or character-count limits and update the limit during a read.
- On Unix terminals whose terminfo advertises a meta-key mode, `enable-meta-key`
  now uses it. Read cleanup tracks changes made during a read and restores the
  requested meta-key, keypad, and bracketed-paste modes.
- `vi-unix-word-rubout` now removes the word and its separating boundary
  together.
- The built-in terminal can send prompts and redisplay to stderr, keeping
  redirected command output on stdout free of interactive display bytes.

## History

- Shared-history range imports preserve pending local commands;
  `append_new_to_file` does not append imported records or joined
  continuations twice.
- `History::set_state` now returns no status flag: restoring its saved
  cursor offset and stifling cap is infallible.
- History event numbers stay stable for surviving entries across stifling,
  capped imports, and `history-size` reductions; lookups for trimmed entries
  fail. A zero-entry cap discards pushes and automatic additions without
  consuming an event number; custom backends advance the base on front trims.
- History word extraction uses inclusive numeric ranges and an explicit
  `HistoryWordIndex::Last` selector; numeric index 36 remains an ordinary index.
- History-file API docs clarify that full writes replace the file rather than
  merging concurrent session changes; incremental appends coordinate only when
  all writers use Sushline's append/truncate operations.

## Completion

- Completion hooks can inspect GNU-compatible operation and invoking-key
  metadata separately from provider mode and the actual triggering key.
- The compatibility map distinguishes empty-key startup and idle completion
  listings from command-hook listings that use the invoking key; display and
  picker hooks receive the finalized candidates.

## Inputrc and hooks

- Users can optionally bind `Ctrl-V` to an empty macro to avoid accidental
  quoted-insert before terminal paste; the default Emacs bindings remain intact.
- Command hooks can reload the selected inputrc while a line is being read;
  disabled inputrc remains a no-op, and selected-file errors are reported.
- When default inputrc discovery finds no file, the editor keeps its built-in
  configuration. Explicit inputrc paths still report load errors.
- The compatibility map names GNU binding and unbinding entry points,
  explains keymap targeting and per-command numeric arguments, and keeps each
  known difference beside the behavior it describes.
