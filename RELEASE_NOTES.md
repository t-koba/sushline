## Upgrading

- `history::expansion::command_words` now returns an iterator over borrowed
  byte slices. Use `history_tokenize` for an owned `Vec<Vec<u8>>`.
- If you specify every `Config` field, add `paren_blink_timeout` or use
  `..Config::default()`. The default pause is 500 ms. Call
  `set_paren_blink_timeout` to change it between or during reads. Use
  `Duration::ZERO` to show the cursor movement without waiting.

## Editing and replay

- Counted keyboard macros now finish all repetitions across prompts before
  returning to typed input. If rebinding makes a macro call itself, the editor
  stops the recursion and continues with your next key.
- `yank-pop` selects the text for subsequent yanks, even at the next prompt,
  until another kill. Undo once to remove the new yank and again to restore
  the previous one.
- Undo keeps character and word transpositions separate from earlier edits,
  even when the two characters or words are identical.
- Undo after changing word case returns the cursor to the end of the word,
  even if some or all letters already had the requested case.
- In Emacs overwrite mode, undo reverses the last key and restores the
  starting cursor position, even past the end of the line. A counted replacement
  undoes as one command. Counted Backspace inside the line leaves spaces
  and saves the replaced text for yank. Ctrl-V can undo together
  with surrounding typing. A multi-byte paste starts its own undo group.
- Character-limited reads no longer recount the entire line after every
  character typed at the end.
- Bracketed paste inserts once, even with a numeric prefix or in overwrite
  mode. Large pastes bypass per-key dispatch, and the next typed character
  still overwrites as usual.
- Vi `.` repeats pasted and quoted text literally, including newlines, even
  across consecutive repeats. Repeating `R` replaces the recorded number of
  characters rather than bytes. After the first Escape or an insert-mode
  rubout or kill, `.` uses the last insertion group. Undo returns to the
  start of a repeated insertion even when the following text is identical.
- If the line buffer cannot reserve space for repeated text, the read
  returns `ReadlineError::Io` (`OutOfMemory`) instead of panicking.
- Browsing unchanged history entries no longer writes them back or saves
  extra copies for `revert-all-at-newline`. Fetching the displayed entry
  again keeps its live undo history separate from the stored command.
- Undo stops if a recalled history edit would remove bytes that no longer
  match, leaving the current command intact. Live application edits still
  undo by range.
- Accepting a line now returns the edit buffer directly, avoiding an extra
  copy even for large pastes. Reading multiple queued lines no longer
  copies all remaining input after each line.
- Undo restores the cursor at the original deletion, word kill, yank or vi
  put even when identical text follows. In vi mode, `3.` after `P` inserts
  three intact copies of the text.
- Case changes preserve non-UTF-8 bytes and leave the cursor in the right
  place even when a letter changes byte length. `LineBuffer::len_chars`
  stays accurate after line kills.
- `forward-byte` and `backward-byte` reverse for negative counts and ring
  once on overshoot. `next-screen-line` and `previous-screen-line` move one
  terminal width in characters regardless of count.
- `blink-matching-paren` also matches brackets and braces. An explicit
  numeric argument suppresses the blink. Buffered input and macro playback
  no longer pause at each match.
- Keyboard macros replay individually typed letters, multibyte characters,
  quoted input, pastes and history searches. Esc can end a search without
  turning the next key into a Meta command. Inputrc macros can search and
  accept a match.
- Bracketed paste preserves high bytes even with `convert-meta` enabled.
  Ctrl-V can quote a Ctrl-C byte in searches and the named-command prompt;
  SIGINT still follows your interrupt policy.

## History and completion

- Truncating history through a symlink keeps the original target path if
  the link changes during truncation, protecting the new target from overwrite.
  On Unix and Windows, truncation and append both recheck the locked file
  before writing so a waiting append follows a replacement.
- `read_file` and `read_file_range` stream directly into the new history,
  including multiline entries. Timestamp detection no longer rereads the
  first line. Failed `load_file` reads leave existing history intact.
- Reverting an edit after a joined range import no longer makes
  `append_new_to_file` duplicate a continuation. Unix appends respect
  the umask for new files and preserve existing permissions.
- Start a non-incremental history search with `^` to match only the start
  of a line, including in vi `/` and `?` searches and their repeats.
  Ctrl-W kills the last query word, Ctrl-U kills the whole query, and
  Backspace on an empty query returns to editing. Search Backspace also
  removes a whole UTF-8 character after raw bytes.
- After `fetch-history` or a non-incremental search, moving past the newest
  entry restores your draft and its undo history.
- With a negative count, `history-search-backward` now skips an unrelated
  saved draft just like `history-search-forward`.
- Repeating Meta-. past a missing numbered argument preserves the draft and
  continues through history. A negative repeat reverses the search direction
  until you reverse it again.
- Dynamic completion skips entries removed by hooks before it reaches them.
  If a hook supplies a sort key containing NUL, completion sorts the whole
  list by byte order. Listings preserve trailing spaces in labels, and
  `visible-stats` no longer widens columns for nonfilename matches.

## Long commands and large inputs

Redisplay and horizontal scrolling use less temporary memory. Large pastes,
counted edits, word motions, transpositions and bracket searches avoid repeated
work. History expansion and argument extraction no longer build a table of
all words to select a range. Numeric ranges stop at the requested endpoint.
Chained path modifiers and field quoting avoid per-step and per-word copies.
Ending a search no longer copies the saved undo stack,
and new reads reuse previous queries without copying their text.
Repeated case-insensitive history searches avoid redundant scans.
Completion handles long shared prefixes faster and uses less
memory when matching filenames, users, hosts and glob patterns, completing quoted words,
editing mid-word, removing duplicates, listing or exporting matches and
cycling through menu choices. The pager formats rows only as you reach them.
Filename completion skips redundant directory checks, and command completion
checks executability only for names that match the typed prefix in `PATH`.
