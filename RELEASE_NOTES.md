## Upgrading

- `CompletionCandidate::display` is private; use `display_text()` to read it
  and `set_display()` to replace it, keeping built-in rendered-text provenance
  coherent.
- `history::expansion::command_words` now yields borrowed byte slices; use
  `history_tokenize` for owned words. `HistoryRangePolicy` and
  `HistoryReadOptions::range_policy` are removed: range calls now include FROM
  and exclude TO; equal bounds are empty, and a reversed TO or `None` reads
  through EOF. If you list every `Config` field, add
  `paren_blink_timeout` (default 500 ms); its setter accepts `Duration::ZERO`
  to show matching-parenthesis motion without a pause.

## Editing and input

- Keymap prefix checks scale with the queried key instead of scanning every
  binding for each input byte.
- Inputrc files accept CRLF endings for bindings, settings, conditionals and
  includes instead of carrying the carriage return into their contents.
- Shell-style prompt octal escapes preserve their exact output bytes; valid
  UTF-8 sequences keep their grapheme width and invalid bytes count individually.
- Automatic widening of a wrapped prompt with multiple Readline invisible-marker
  spans preserves prompt, input, and cursor placement without a forced redraw.
  Long wrapped lines also keep their cursor position under marked ANSI prompts
  in the C locale.
- Undo restores the edit before deletions, kills, yanks, vi puts and counted
  replacements, even when the resulting text looks identical. Counted
  overwrite replacements undo as one command; counted Backspace inside the
  line leaves spaces and saves replaced text for yank. `yank-pop` keeps
  its selection across prompts until the next kill; undo first removes the
  replacement yank, then restores the previous one. Case changes preserve raw
  bytes and cursor alignment; undo lands at the word's end.
- Bracketed paste is inserted once in counted and overwrite modes, preserves
  high bytes, and forms its own undo group. Quoted input and paste replay
  literally in vi repeat and keyboard macros, including newlines and corrected
  insertions. Macros replay history searches and retain character-search
  targets, vi replacements, marks and registers; recursive bindings stop
  safely without losing the next key.
- Negative counts reverse byte motions; screen-line motions move one terminal
  width in characters, and matching-parenthesis display handles brackets and
  braces. Search supports line-start anchors; Ctrl-W deletes a word, Ctrl-U
  clears the query, and Backspace deletes a character or exits an empty query.
  Ending a search no longer turns the next key into Meta input or carries
  partial UTF-8 into later queries. Unquoted invalid high bytes stay in UTF-8
  search queries, preserving the last match when an extension fails. Ctrl-V
  quotes Ctrl-C in searches and named commands without changing signal
  handling.
- In single-byte locales, replacing a multi-row history entry with a short one
  redraws the full invisible-marker prompt instead of exposing prompt escape
  bytes as GNU Readline 8.3-p6 can. History navigation preserves drafts and
  live undo state. Prefix and substring history-search commands keep recalled
  edits available while
  navigating, then restore an edit if another line is accepted or the read
  ends without acceptance; returning to and accepting the edited entry keeps
  it when `revert-all-at-newline` is off. Ordinary
  navigation still preserves recalled edits, and turning the setting on
  restores them all on acceptance. Unchanged entries are not rewritten, and
  changing an entry's bytes clears stale undo data; undo also stops before
  removing mismatched recalled text. Repeated `history-search-backward` skips
  unrelated drafts, and `Meta-.` skips missing arguments on later repeats.
  Forward and reverse prefix and substring history searches stay responsive
  across large lists.
  History files stream multiline reads, failed loads preserve existing
  history, and reverting a joined range import no longer duplicates
  continuations.
  Locked append/truncate operations recheck their target; Unix appends honor
  umask and preserve existing permissions. Cursor snapshots return to the end
  after explicit entry removal while preserving the saved draft.

## Completion and large inputs

- Windows command completion filters `PATH` entries by `PATHEXT`; Windows
  visible and colored filename stats use Readline's fixed `.EXE`, `.CMD`,
  `.BAT` and `.COM` executable extensions, case-insensitively. Native filename
  completion preserves path separators when quoting punctuation and brace names.
- Completion handles long shared prefixes with less work, checks only
  matching `PATH` entries for executability, reuses file metadata during
  filename coloring, shares default classification between directory marking
  and visible stats, and avoids extra filesystem calls when directory-entry
  types are available. Exported completions retain typed
  text when candidates have no common prefix. Hook-removed entries are skipped;
  NUL in a sort key selects byte order, labels keep trailing spaces, and
  nonfilename matches do not widen `visible-stats` columns. Case-insensitive
  matching no longer skips typed characters when case pairs differ in UTF-8
  length.
- Long horizontal lines redraw with less allocation. Long pastes and queued
  reads need fewer scans and copies: character searches and vi `r` avoid
  copying full input batches; history searches reuse queries, and expansion
  streams word ranges, stops at numeric endpoints and avoids repeated copies.
  Character counts remain accurate after line kills, and repeated-text
  allocation failure returns `ReadlineError::Io` (`OutOfMemory`).

## Terminal ownership and signals

- Final Windows console cleanup retries mode restoration and releases its
  process-wide lease if restoration still fails, so a stale lease cannot block
  later terminals.
- Unix signal events and pending resize notifications remain with the
  terminal that caught them through restoration, re-entry and saved-handler
  delivery. End-of-read handoff releases ownership without an extra raw-mode
  cycle, so another built-in terminal cannot consume an event in between.
