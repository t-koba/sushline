## History

- `history::expansion::command_words` now iterates over borrowed words.
  Use `history_tokenize` for an owned list. Extracting or yanking an argument
  and expanding `!$` no longer copy every word of the command.
  Substring searches (`!?text?`) and substitutions are faster on long, repetitive commands.
- If a history file read fails partway through, `load_file` leaves your
  existing history unchanged, even without an entry limit.
- Reverting an edit after a joined history range import no longer causes
  `append_new_to_file` to write an imported continuation a second time.
- On Unix, history appends respect the process umask when creating a file
  and leave existing file permissions unchanged. Full writes and truncations
  set permissions directly on the temporary file they created.

## Editing and completion

- Redisplay uses less temporary memory on long lines by processing characters
  as it renders them. Horizontal scrolling stores the line in one text
  buffer, including byte-oriented and octal output. Ordinary
  UTF-8 output goes directly to the terminal without a second copy.
- `blink-matching-paren` also matches square brackets and braces, and skips
  blinking when you supply a numeric argument. Set `Config::paren_blink_timeout`
  or call `set_paren_blink_timeout` to change the 500 ms pause. Use
  `Duration::ZERO` for cursor movement without a wait.
- `forward-byte` and `backward-byte` reverse direction for negative counts
  and ring once if the requested movement goes past either end.
  `next-screen-line` and `previous-screen-line` move by one terminal width
  in characters, regardless of the numeric argument.
- Changing word case keeps the cursor in the right place when a letter
  changes UTF-8 length, and preserves non-UTF-8 bytes in the word.
- Counted inserts, character deletions, word kills and Unix rubouts shift
  the rest of the draft just once, even with a large numeric argument.
  Ctrl-T and backward word motions no longer scan the whole line to find
  a neighboring character. Counted Emacs and vi word motions stop as soon
  as they reach a boundary. Character searches and bracket matching now stop
  at the requested match without building a character list for the line.
  Shell word commands no longer copy the draft for each step or keep
  calling `shell_word_spans` when a motion or kill cannot advance.
- Undo restores the cursor at the original edit even when identical text
  follows a character deletion, word kill, yank or vi put. In vi mode,
  `3.` after `P` inserts three intact copies, even for multi-character text.
- `LineBuffer::len_chars` stays current after killing part or all of a line.
- Repeating Meta-. past a missing numbered argument preserves the rest of
  the line and continues to the next history entry. A negative repeat
  reverses direction until you reverse it again.
- Dynamic completion scans history one line at a time and skips entries
  removed by a hook before it reaches them.
- Keyboard macros retain separately typed letters, multibyte characters,
  quoted input, history searches and bracketed pastes. A standalone Esc still
  ends a search on replay without turning the next key into a Meta command.
  Inputrc macros can also search and accept a match.
- New prompts reuse the kill ring, completed keyboard macro and vi repeat
  text without copying their contents.
- Incremental history search avoids repeated scans and large lists of
  match positions on long, repetitive lines.
- Ctrl-V now quotes a Ctrl-C input byte in history searches and the named
  command prompt. SIGINT still follows the configured interrupt policy.
- Bracketed paste now preserves high bytes even with `convert-meta` on,
  preventing pasted text from ending the paste prematurely. Large pastes
  also avoid repeated scans of the buffered text.
- Completion handles large match lists and long shared prefixes faster.
  If a hook supplies a sort key containing a NUL byte, the whole list
  now uses byte order.
