## Editing and hooks

- The built-in Unix terminal now reads non-terminal input, such as a pipe or a
  file, instead of failing: it skips raw mode and its signal handlers, keeps
  normal editing semantics for the input bytes, and discards display output
  when neither side is a terminal, so piped output stays clean.
- Startup, pre-input, and idle hooks now redraw the prompt and draft correctly after clearing or moving the line. Hooks share one `HookAccess` capability shape for the operations available at each point; embedders can also resize the active read, set a per-editor timeout, and get the byte count queued by `insert_text`.
- `BindApi::apply_builtin_args` returns a `BindOutcome` that keeps output, ordered diagnostics, and invocation success separate. Recoverable `bind` diagnostics no longer discard output; an unreadable `-f` file still fails.
- After an explicit numeric count, digit and minus keys now compose the count
  rather than inserting as literal text as GNU does in that sequence, and
  `universal-argument` leaves an explicit count unchanged instead of
  multiplying it on repetition. Plain `universal-argument` followed by digits
  or minus is unchanged.
- UTF-8 character-mode incremental search now ignores an unquoted NUL and stays active, so later input extends the query; quoted NUL still enters the query literally.
- Impossible partial UTF-8 input is processed as raw bytes without waiting for a continuation that cannot make it valid.
- A long paste or macro replay into the line stays fast: a self-insert run
  records its undo span directly instead of copying or rescanning the whole
  line every 20 bytes, so undo bookkeeping for appended text no longer grows
  quadratically with line length.
- Redisplay of a long line stays linear and allocation-light: rows and the
  point position are computed in one streaming pass instead of building a
  table with an entry per byte, and rendered characters are appended to the
  output instead of allocated one by one.
- Non-incremental history search now removes one whole UTF-8 character for
  both Ctrl-H and Backspace/DEL, matching incremental search and GNU behavior.
- Unused line-buffer methods for single-step case conversion, transposition,
  character replacement, command-word killing, and character search were
  removed; the corresponding editor commands are unchanged.
- The public `LineBuffer` length API now matches its names: `len_bytes` is
  the byte length, `len_chars` is the cached character count (each valid UTF-8
  scalar, invalid byte, or incomplete trailing sequence counts once), and the
  identity `byte_index_for_char_index` conversion was removed.
- UTF-8 character mode renders and edits using extended grapheme clusters,
  including joined emoji, skin-tone sequences, flags, keycaps, variation
  selectors and accented bases. Cursor steps, deletion, replacement and
  inclusive vi endpoints do not split a rendered cluster; interior scalar
  positions share its trailing display cell. Leading combining marks remain
  separate from the next base, and control scalars and malformed bytes remain
  individual steps. Byte-oriented and non-UTF-8 rendering and editing use
  raw-byte boundaries consistently for uncounted deletes, overwrite backspace,
  vi append/delete/redo, replace and undo.

## Bindings and inputrc

- Startup init-file lookup now checks `$XDG_CONFIG_HOME/readline/inputrc` (or `~/.config/readline/inputrc`) after `~/.inputrc` and before `/etc/inputrc`, following GNU Readline's current order; `INPUTRC` still wins.
- `bind -p`, `-P`, `-s`, and `-X` now match GNU ordering and formatting; `-p` lists functions rather than macros. Binding names resolve case-insensitively, aliases work in name queries, and `bind -v`/`-V` report canonical keymap names.
- Inputrc parsing and `bind -f` now follow GNU's binding grammar, condition rules, and diagnostics for invalid values, malformed conditions, and unreadable files. Unknown functions unbind their keys, bad lines are reported without aborting the file, and an empty path is ignored.
- The inputrc parser and its error type are no longer exported: inputrc loads go through `Editor::load_inputrc_str`/`load_inputrc_file`, `BindApi`, or an active read's configuration, while `InputrcDiagnostic` stays public for reported diagnostics.

## Completion quoting

- ANSI-C `$'…'` words remain recognized for matching, but default completion
  insertion uses ordinary quote handling instead of Bash-specific ANSI-C quoting.
  Applications can customize shell-specific output with `Hooks::quote_completion`.

## Completion display

- Filename listings apply GNU-compatible `LS_COLORS` styling to hard-linked files, set-ID files, symlinks, and sockets. Directory-target symlinks show only `@`, and literal U+200B in color values renders like its escaped spelling. Colored listings reuse one `LS_COLORS` setting across candidates, and complex completion globs stay responsive.

## History

- History file writes and appends buffer their output instead of issuing a write per entry, so saving a large history no longer scales with system-call overhead.
- `History::revert_current_edit` was removed as an alias of `reset_cursor`.
- `History::file_version()` reports format version 1. History entries are exposed as a borrowed ordered deque rather than a contiguous slice; stifled appends discard only the oldest entries instead of shifting every survivor. New entries receive their timestamp from the current comment character, and later writes preserve stored records. A default file load with a custom marker timestamps only imported commands; resident entries keep their stored timestamps. Timestamped reads group according to the read-side option and the file's leading marker.
- Appends and truncation now serialize across threads and processes for the same
  history file, preventing appended commands from disappearing during atomic
  replacement. Full writes and external writers remain uncoordinated.

## Unix terminal signals

- Caught signals wake blocked Unix reads even when delivered to another thread, so signal handling and terminal restoration do not depend on a keystroke. `SIGWINCH` continues to reach the editor while saved embedder handlers are chained and restored safely across raw-terminal setup and teardown, including concurrent delivery.

## Examples

- `examples/mini-shell.rs` is a runnable embedding example (`cargo run --example mini-shell`) that reads lines with history and completes command names from a hook.
- The mini-shell example keeps running on Ctrl-C: it opts out of fatal SIGINT re-delivery and asks the read to return `Interrupted`, so Ctrl-C abandons the current line as its comment says, without an extra blank line.

## Compatibility guide

- The compatibility guide now clarifies that the built-in terminal does not enable a meta-key mode, while custom backends may implement one; its GNU-to-Rust API map and intentional differences remain in `COMPATIBILITY.md`.
