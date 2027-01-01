## Upgrading

- `history::expansion::command_words` now returns an iterator over borrowed
  byte slices. Use `history_tokenize` for an owned `Vec<Vec<u8>>`.
- If you specify every `Config` field, add `paren_blink_timeout` or use
  `..Config::default()`. The default pause is 500 ms. Call
  `set_paren_blink_timeout` to change it between or during reads. Use
  `Duration::ZERO` to show the cursor movement without waiting.

## Editing and undo

- Undo returns to the original edit even when identical text follows a
  deletion, kill, yank or vi put. Transposing identical characters or words
  still counts as an edit. Undoing a case change lands at the word’s end,
  even if its case was already correct.
- `yank-pop` selects what you’ll yank until the next kill, even across
  prompts. Undo once to remove the new yank and again to restore the old one.
- In Emacs overwrite mode, undo reverses one replacement command, including
  counted replacements extending past the line. Counted Backspace inside
  the line leaves spaces and saves the replaced text for yank.
- Bracketed paste inserts once even with a count or in overwrite mode, and
  preserves high bytes with `convert-meta`. A multi-byte paste has its own
  undo group; Ctrl-V can undo with surrounding typing.
- Case changes preserve raw bytes and keep the cursor aligned when letters change length in
  bytes. `LineBuffer::len_chars` stays accurate after line kills. Failed
  allocation for repeated text returns `ReadlineError::Io` (`OutOfMemory`).

## Repeating commands

- Vi `.` repeats pasted and quoted text literally, including newlines,
  and the complete final insertion after corrections, including
  insertions made by macros. `R` repeats
  by character, not byte. After `P`, `3.`
  puts three intact copies. Undo returns to the start of a repeated insertion
  and steps through a counted `~` one letter at a time. Counted `r` replaces
  the selected text in one pass without copying the rest of the line.
- Keyboard macros replay typing, quoted input, pastes and history searches.
  They keep character-search targets, vi replacements and mark or register
  names. Recording vi `.` no longer duplicates the change it repeats. Counts
  carry across prompts. Recursive bindings stop macro or vi replay without
  losing your next key. Inputrc macros can search and accept a match.
- Negative counts reverse byte motions; overshooting rings once. Screen-line
  motions move one terminal width in characters regardless of count.
  `blink-matching-paren` includes brackets and braces. Numeric arguments
  suppress blinking; buffered input and macros skip the pause.

## Searching and recalling history

- Start a non-incremental query with `^` to match line starts, including
  vi `/`, `?` and repeats. Ctrl-W removes a word, Ctrl-U clears the query,
  and Backspace removes a character or exits an empty query. Esc can end a
  search without making the next key a Meta command. A Meta command that
  ends a search no longer leaves partial UTF-8 input for the next search.
  Ctrl-V quotes Ctrl-C bytes in searches and named commands without
  changing SIGINT handling.
- Move past the newest entry after `fetch-history` or non-incremental search
  to recover your draft and undo history. Negative `history-search-backward`
  skips unrelated drafts. Meta-. skips missing arguments on further repeats
  without losing the draft; a negative repeat reverses direction until reversed again.
- Browsing no longer rewrites unchanged entries. Refetching the current entry
  keeps live undo history. Changing a history entry's bytes clears its old undo
  history, so undo cannot restore text from the replaced line. Undo stops before
  removing mismatched bytes from recalled edits; live application edits still
  undo by range.

## History files

- `read_file` and `read_file_range` stream multiline entries. Failed
  `load_file` reads leave existing history intact. Reverting a joined range
  import no longer duplicates continuations on append.
- Truncation keeps the original target path if a symlink changes. On Unix
  and Windows, append and truncation recheck the locked file before writing.
  Unix appends honor the umask and preserve existing permissions.

## Terminal signals

- Unix terminal signal events stay with their owning terminal through mode
  restoration, re-entry, saved-handler delivery and acknowledgement. At read
  end, the terminal handoff releases ownership without an extra raw-mode cycle;
  another built-in terminal cannot consume an event in between. Pending resize
  notifications stay with the terminal that caught them; repeated signals of
  one kind can coalesce.

## Completion and large inputs

- Dynamic completion skips entries removed by hooks. A NUL in a hook’s sort
  key switches the list to byte order. Labels keep trailing spaces, and
  `visible-stats` no longer widens columns for nonfilename matches.
- Completion handles long shared prefixes with less work, checks only matching
  `PATH` names for executability and formats rows as you page through them.
  Filename matching uses directory entry types when available to avoid
  extra filesystem calls for ordinary matches. Completion exports retain the
  typed text as the prefix record when candidates have no shared prefix.
  Case-insensitive completion
  no longer skips typed characters when case pairs differ in UTF-8 length.
- Long lines, large pastes and queued reads need fewer scans and copies, from
  character counting and redisplay through acceptance. Character searches
  and vi `r` read their target without copying a complete input batch.
  History searches reuse queries. Expansion streams word ranges, stops at
  numeric endpoints and avoids repeated copies when quoting fields or
  chaining path modifiers.
