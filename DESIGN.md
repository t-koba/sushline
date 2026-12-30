# Sushline Design

Sushline is a facade crate over separate line-editing and history
implementations.

## Crate Layout

```text
sushline/
  Cargo.toml
  src/lib.rs
  readline/
  history/
```

Public modules:

- `sushline::readline`: editor, keymaps, inputrc, bind, completion, terminal
  I/O, prompt handling, hooks, and editor-owned history types.
- `sushline::history`: history entries, navigation, search, state/stifle APIs,
  file persistence, timestamps, and history expansion. This is a thin alias to
  the history crate; `sushline::readline::History` is the canonical path when
  embedding an `Editor`.

Embedders should depend on the root crate.

## Internal Crates

The `sushline-readline` package owns interactive line editing.

Important source areas: `editor.rs`, `state/`, `input.rs`, `keymap/`,
`bind.rs`, `inputrc.rs`, `buffer/`, `command/`, `completion/`, `display.rs`,
`prompt.rs`, `width.rs`, `terminal.rs`, `terminal/`, and `hooks.rs`.

The `sushline-history` package owns history data structures and algorithms.
Important source areas: `lib.rs`, `backend.rs`, `file.rs`, and `expansion.rs`.
History save policy belongs to the embedder.

## Text and Byte Model

Editable input is stored as bytes. `ReadlineResult::Line`, `LineBuffer`,
history entries, completion replacements, key sequences, keyboard macros, and
most hook payloads use `Vec<u8>` or `&[u8]`.

Rationale:

- Interactive command lines are not guaranteed to be valid UTF-8. History files,
  shell words, terminal input, and Unix pathnames can contain arbitrary bytes.
- Readline exposes several byte-oriented behaviors, including byte offsets,
  key-sequence matching, macros, quoted insert, and byte movement commands.
- Embedders often need to pass the accepted line to a parser or process layer
  without lossy transcoding.

## Keymap Ownership

Each `Editor` owns its built-in bindings and custom map registry. An embedder
can register an empty Emacs-style map with `create_keymap`, snapshot a map
with `copy_keymap`, and configure either kind with `bind_api_for_keymap`.
Names are case-sensitive and cannot shadow built-in names or aliases. Copies
own their bindings and explicit overrides, including unbinds. Copying an
Emacs Meta or Ctrl-X view makes its prefix-relative keys independent of the
built-in Emacs map. `remove_keymap` releases a custom map and frees its name for
reuse. Removing a selected default or retained runtime map resets that
reference to the map's built-in base as part of removal; built-in and
unknown maps are not removable. There is no file persistence for custom
maps.

`select_keymap` sets the starting map for later reads on that editor. The
active map has its own identity and editing semantics: a vi copy starts in
its source's insert or command mode. In-read mode switches still use the
built-in maps; the next read starts in the selected map again. Terminal
special characters are refreshed for the starting map's mode without
replacing explicit bindings or unbinds.

`KeyMapName::parse`, inputrc, and `bind -m` resolve only built-in names.
When inputrc is loaded while a custom map is active, unqualified bindings
start from that map's built-in base. Inputrc does not register custom maps,
change their bindings, or replace the editor's explicit Rust-side selection.

## Application Integration

Sushline accesses embedding-program behavior through
`sushline::readline::Hooks`.

Main hook types are `CommandContext`, `CommandEditor`, `HistoryExpansionContext`,
`LineExpansionContext`, `SpellCorrectionContext`, `QuoteContext`,
`CompletionRequest`, `CompletionContext`, `CompletionQuoteState`,
`CompletionResponse`, `CompletionCandidate`, `CompletionDisplayContext`, and
`Edit`. Hook methods cover line and history expansion, completion sources and
filtering, match-list
display, quoting, glob expansion, command/user/host/variable name sources,
shell word policy, application commands, status text, spelling correction,
signals, and version text.

`Hooks` is intentionally a single trait with default methods. `Editor` does
not store hooks; each `read_line` call receives `&mut impl Hooks`, which lets an
embedder borrow application state for exactly one read. Hook methods use
`&mut self` uniformly because real embedders commonly update shell state,
completion caches, or signal flags while answering a request.

`on_command` receives a read-only snapshot in `CommandContext`. Its
`CommandEditor` queues edits, display messages, bell requests, completion
listings, nested command invocations, raw-key continuations, and line acceptance.
The editor applies operations in order after the hook returns; nested invocations
run at their position, while key requests and configured completion paging
suspend the remaining chain until input arrives. A completion listing uses the
normal completion hooks and display path without a large-set confirmation or
line edit. Acceptance stops the chain, while terminal output and redisplay
remain editor-owned.

Interactive completion hooks comprise dequoting, application and filename
lookup word rewrites, both providers, candidate filter, picker and display hook. These and the command,
startup, input, idle, timeout and signal hooks share an ordered edit queue. Hook insertion and
self-insertion share one pending run, either active or paused by cursor motion.
Committing the pending edit clears the run. Only a deferred vi change lets typed
replacement text join a pending non-insert edit; an explicit hook edit stays
separate from subsequent typing. The queue’s
`register_undo_edit` operation validates against the current draft at execution
and changes only undo history, so it never triggers external-edit cleanup or
redisplay. `apply_edit_group` filters out default edits and skips empty groups. A nonempty
group closes the preceding pending edit, applies each
change to line bytes, byte point, and/or mark in order, then commits one undo
diff between the initial and final bytes. An unchanged line adds no record.
Built-in undo uses the existing editor path, including its mode-specific point
handling; the group is independent of neighboring edits. Applications can
register an inverse edit with `register_undo_edit` and invoke undo, but cannot
mutate the undo stack directly or supply undo callbacks.

`ReadLineSession::snapshot` inspects the active read without advancing input and
returns `None` after completion or failure. Both this snapshot and
`CommandContext` borrow `undo_list` directly from the committed editor stack:
oldest first, next to undo last. Each immutable `UndoRecord` describes a byte
offset, bytes to restore and remove, and an optional explicit restore point.
Pending coalesced edits may be absent; reading does not force a commit. Its typed
`runtime_flags` expose a pending numeric argument, keyboard-macro definition,
overwrite mode, pending vi motion or character-search arguments, active history
search, and completion confirmation or pager state between input events. They do
not mirror synchronous C-library lifecycle or terminal flags.

`ReadLineSession::apply_edit` and `apply_edit_group` use the same `Edit` values
between input events and redraw after the edit or group. The editor dismisses
completion confirmation as `n` or pagination as `q`, discards saved completion
state, cancels partial commands, searches, and key deadlines, and clears vi
replace backspace history while preserving replace mode. It tracks the final
line as a history edit when applicable. An in-progress bracketed paste keeps
its buffered bytes and completes at the edited point.

`ReadLineSession::write_message` posts UTF-8 text below the rendered line and
appends CRLF. Pass text without cursor-moving controls or a final newline;
use CRLF for internal line breaks. Unlike an edit, a message preserves the
line, mark, history, and key deadlines, and restores any active completion
question or pager prompt.

`ReadLineSession::set_prompt` replaces the active read's prompt and redraws
through the editor-owned renderer without consuming input or running hooks. It
preserves editing and pending-input state; a transient editor prompt, such as a
completion question, remains visible until dismissed, after which redisplay
uses the replacement prompt.

A blocking command uses the narrow `CommandEditor::set_prompt` operation on the
same editor-owned path. The hook queues the replacement `Prompt` without
mutable editor or terminal access and without manual display manipulation; the
editor applies it in operation order and redraws. Like the host-session
replacement, it leaves the line bytes, byte point, mark, undo records, and
acceptance state unchanged, so continued input edits the same line at the same
point. It does not run hooks or consume input.

A blocking command snapshots the active application prompt with
`CommandEditor::save_prompt` and restores it with
`CommandEditor::restore_prompt`. The snapshot is taken at hook entry, including
for nested application commands and `on_command_key` continuations, so a
prompt queued earlier in the same hook does not retroactively change it.
Restoration queues the same editor-owned `SetPrompt` path, replacing only the
application prompt, leaving any message overlay visible until cleared, and
preserving edit state. The measured GNU Readline 8.3 patchlevel 6 behavior here
is only the save/replace stage with visible `new> ` and line `616263`, the
restore stage with visible `old> ` and line `61626364`, and the accepted line
`6162636465`.

`ReadLineSession::set_deadline` sets or clears an absolute deadline without
resetting it on input. `next_timeout` reports the earliest line, partial-key,
or idle callback deadline, or zero for pending macro replay, input, or events.
When the line deadline is due, `poll` or `feed`
returns `ReadlineResult::TimedOut` before processing a later supplied event,
which is kept for the next read. A terminal timeout event is advisory; the
editor's clock determines which deadlines have expired. In the blocking driver,
`keyseq-timeout` also paces signal checks, which do not notify key-sequence
expiry when no prefix is pending.

The blocking driver sets the absolute line deadline before startup. Hooks
query the same deadline against the monotonic clock, not a cached interval.
On startup overrun, the driver dispatches only leading application bytes
queued before or during startup. Buffered remainders, macro replay and deferred
terminal events block this exception. A batch count snapshot ensures hooks and commands cannot
extend this grace period by queuing more input. Session deadlines have no
such exception and restoring an editing checkpoint retains the live deadline.

`HookEditor` is the shared non-suspending part of `StartupEditor` and
`EventEditor`. Input delivery, timeout, signal and interactive completion hooks
use the same hook frame replay as startup and idle, without completion
listing or acceptance. Their exact byte cutoff changes queue in operation
order like every other `HookEditor` operation.
A read deadline replays operations before ending the display, retaining
`TimedOut` and leaving queued input for a later read. The Rust key-sequence
extension replays before taking the pending prefix for fallback dispatch.

The per-read cutoff is a `ReadLimit` in `ReadOptions`: `AfterDispatch`
(complete-dispatch threshold), `PerInputByte` (bytewise default self-inserts,
so the count can stop inside a character), or `Characters` (line-buffer
characters). `Editor::read_line_with`, `Editor::start_read_line_with`, and
`SuspendedReadLine::start_nested_read_line_with` take `ReadOptions` for the
limit, timeout, and already-prompted handoff. The active cutoff can be set,
replaced, or cleared mid-read with `set_limit(Option<ReadLimit>)`: a blocking
hook queues the narrow `CommandEditor::set_limit` or `HookEditor::set_limit`
operation in order with other hook operations, and the editor checks the new
limit after the queued operations finish, including operations suspended for a
requested key or paged completion; an active host session calls
`ReadLineSession::set_limit` directly, and a lowered limit already reached is
observed before new host input is consumed, keeping a supplied event for the
next read when no command operations are suspended; a host change while a
requested key or paged completion is suspended defers acceptance until that
continuation and its queued operations finish. A lowered limit accepts
the current line with the batch tail left for the next read, while a raised
limit lets the read continue; threshold reads that never update the limit keep
their existing behavior. The only measured mid-read cutoff behavior is the
pinned 8.3-p6 change 2→4 from a bound command accepting `61626364` (`abcd`)
with terminal capture only `cutoff> `.

Blocking reads and sessions share an event dispatch path. It calls
`Hooks::input_available_hook` immediately before dispatch of each nonempty
`TerminalEvent::Bytes` event, including host-fed and queued input. Empty byte
events, timeout and wakeup events, and internal macro replay do not trigger it.
The notification observes input already delivered; it cannot consume or replace
that input and must not perform direct terminal I/O. Replay finishes before
byte dispatch, leaving the batch in place. Input queued by the callback goes
to the event tail, behind any undispatched suffix. An external edit reaching
the cutoff defers acceptance across suspended command and hook frames just
like a lowered cutoff. The separate
`Hooks::event_hook` runs on its interval when idle, even with no input.
`EventEditor` borrows the startup hook capabilities and adds a request to
accept after applying the tick's edits. Both drivers redraw changes through
the normal renderer, preserving pending keys, deadlines and completion
prompts, then use the same acceptance path as `ReadLineSession::accept_line`.
A tick with no operations skips history reconciliation and redisplay.

`ReadLineSession::suspend` moves the active read state into a `SuspendedReadLine`
token and restores terminal mode so the host can perform terminal work, such as
running an application-owned process. It can also start a nested session on the
same editor, so both reads share persistent kill, search, macro, and vi
memories; after the host action and any nested session complete or are dropped,
`resume` restores the outer keymap, editing-mode setting, history cursor/draft,
input queues, and current persistent editor state, then redraws the outer line
and any active completion confirmation or pager prompt without advancing it.
History stays shared and uses the editor's auto-add policy, while saved input,
replay bytes, and events precede nested leftovers. The outer deadline continues
to elapse while suspended.
Dropping the token cancels the outer read and returns its queued input to the
editor.

`ReadLineSession::save_state`/`restore_state` provide the separate in-read
checkpoint. `SavedReadLineState` is opaque, single-use, and non-`Clone`, tied by
low-overhead editor and read-generation identities that travel with a suspended
read. `save_state` clones the semantic editor state plus keymap, `editing-mode`
value, and history cursor without consuming input or changing the display.
`restore_state` validates the token before mutation, replaces that saved state,
keymap/mode, and history cursor, adjusting saved entry indexes if older history
entries were removed, and copies persistent memories from the restored state
into the editor. Before redrawing, it clears the current display frame using its
rendered geometry while preserving the cached terminal size and
`screen_size_override`. It never touches `pending_input`, `pending_events`, macro
replay, the initial line, deadlines, terminal modes, or screen geometry, so it
composes with `suspend`/`resume` without replaying or dropping nested input.

These operations redraw synchronously, without consuming host input or exposing
the terminal backend. Success leaves the read active; an I/O failure ends it and
runs terminal-mode cleanup, as with `feed` and `poll`. Calls after the session
ends fail without output.

The default `expand_history` implementation runs sushline's built-in history
expander with the `HistoryExpansionContext::expansion_state` session and returns
`HistoryExpansion`, including print-only status. Embedders that want to suppress
expansion return `HistoryExpansion::unchanged(line)`.
The `complete` hook is for programmable completion. `default_complete` is the
application-owned default path used when no compspec exists or when an empty
programmable result requests `bashdefault`. The application word rewrite and each provider use the completion
`HookEditor` frame and replays operations before its result is interpreted.
An explicit edit consumes generation, distinct from a provider declining or
returning zero candidates: no fallback, filtering, picker, insertion, listing,
export or menu follows. Feedback and configuration alone preserve the result.

`pre_prompt` and `pre_input` share `StartupEditor` and the same configuration
and edit path. Each hook can configure bindings and variables with `bind_api`,
select the dispatch map with `select_keymap`, and set the exact per-read byte
cutoff. After each hook, the editor reconciles active-read configuration,
then drains edits, prompt and message changes and display controls in order.
Commands and startup/input/idle/timeout/signal/interactive completion hooks share display operations. A forced update
applies pending feedback and satisfies outstanding redraw requests at that
point, without replacing the normal initial render. Idle display controls
leave the completion dialog and its cursor geometry alone.
Insertions, single edits, groups and undo use the command dispatcher’s edit path,
including mode-aware undo and bell handling. Explicit edits and successful
undos count as external edits. The initial render includes all `pre_prompt`
changes. `pre_input` runs after that display but before ordinary key dispatch.
A completion dialog retains either the command stack or the remaining hook
operations with their stage, pending message, redraw and acceptance state.
Queued input remains available to answer it. Dispatch resumes the continuation
before trailing keys, so a startup listing also delays rendering and `pre_input`.
Without a forced update, edits and visible changes
to the shared application message trigger a single redraw on hook return;
setting the same message or clearing an absent one does not. In `pre_input`,
a prompt change alone waits for the next normal redraw (typically the first key).
Startup, input, idle, timeout, signal and interactive completion hooks capture `SavedPrompt` on demand from the borrowed
hook-entry state. `restore_prompt` uses the same pending replacement as
`set_prompt`, so each redraw uses the latest prompt change.
The measured GNU Readline 8.3 patchlevel 6 replacement bytes with
source SHA-256
`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` are
`initial_prompt_hex=686f6f6b3e20`, `prompt_visible_before_first_key=false`,
`prompt_redrawn_after_first_key=true`, `accepted_hex=51516162`, and
`terminal_hex=686f6f6b3e200d7072652d696e7075743e20515161620d0a`.
Both hooks default to doing nothing; neither receives editor, terminal, or
line state through the hook API beyond its context.

`filter_completion_candidates` receives the original request context and the
combined candidate vector, including built-in filename matches. It runs once
per new response (even an empty one), after fallback selection and any
completion-option rewriting but before sorting, deduplication, display,
insertion, common-prefix selection, or menu setup. Cycling a saved menu uses
the already-filtered matches. Regular generation (including export) and
raw-prefix dynamic history replay the filter’s `HookEditor` operations before
using matches. A draft edit consumes the request; candidate mutations alone
do not. The default is a no-op; the hook cannot change
response options, and the editor still owns quoting and insertion.

`select_completion_candidate` shares `HookEditor` collection and replay with
`display_completion_matches`. The picker runs before insertion or listing;
an edit consumes the request even if the picker returns an index. Otherwise
feedback and configuration replay before index validation and normal quoting.

`display_completion_matches` receives the finalized candidates and layout widths
before any built-in large-list confirmation, without a terminal handle. For
`Some(text)`, the editor writes the text and restores the editing line without
confirmation, column layout, or pagination. Returning `None` keeps the normal
built-in path, including confirmation where applicable; named-command listing
still skips confirmation. Both paths replay `HookEditor` operations first,
leaving automatic redraw to the listing so startup output can precede the
first prompt. Replay reports edits, including point-only changes, so callers
never reuse invalidated replacement ranges or restore stale menu or retry state.

Most hook payloads are byte-oriented. Command, user, host, and variable name
sources return `Vec<Vec<u8>>`; `glob_expand` accepts bytes; shell word hooks are
split into `shell_word_spans` for editing by word ranges and `shell_words` for
history-word commands. The default `shell_words` derives words from valid
spans, but a words-only hook does not affect shell-word movement.

The current hook surface consists of signal/status hooks, command interception,
line expansion, alias expansion, external editing, spelling correction, history
expansion, programmable and default completion, candidate filtering,
match-list display, completion quoting, glob expansion, command/user/host/variable
name sources, completion/editing word breaks, and shell word spans/words.

`BindApi` and inputrc configure built-in function bindings and select the
built-in maps. `BindApi::bind_application_command` and its `bind -x` operation
install named application commands; inputrc does not install them.
`Hooks::on_command` receives the name with a read-only context and queues
changes through `CommandEditor`; it has no function pointer, mutable editor, or
terminal handle. `KeyMapName` identifies both built-in and registered custom
maps; their ownership and selection are per editor, as described in
[Keymap Ownership](#keymap-ownership).

## Editor Runtime State

`Editor<T, H>` owns configuration, terminal I/O, keymaps, variables, and the
concrete history backend `H` (default: `History`). A single `read_line` call
creates an `EditorState` for the active line.

`EditorState` holds per-line runtime state: the line buffer, pending key bytes,
numeric argument, mark, undo stack, search state, completion state,
vi state, keyboard macro replay flags, bracketed paste state,
display state, and the original line, plus per-line kill/yank flags and yank
ranges. This keeps mutable
editing state scoped to the active read while allowing keymaps, variables,
terminal setup, and history to persist across reads. History-expansion
substitution memory (`&` and empty-old reuse) plus the most-recent substring
search and its matched word (`!??` reuse, `%`, empty-old search fallback) is
`Editor`-owned `HistoryExpansionState` rather than per-line state, so
successive `history-expand-line` / `magic-space` expansions share GNU
History-library memory across commands and reads; direct
`history::expansion` callers keep one `HistoryExpansionState` per expansion
session and use the `*_with_state` APIs. Fresh states fail closed for both
unseeded `&` and unseeded `!??`; failed searches keep the remembered needle.
Killed text itself is `Editor`-owned: the kill-ring contents persist across
reads while each new read resets yank ranges and last-command flags, so kills
do not coalesce across prompts and `yank-pop` needs a fresh `yank`. The last
recorded keyboard macro and an unfinished keyboard-macro recording are
likewise `Editor`-owned, so `call-last-kbd-macro` replays across reads and a
recording started at one prompt continues at the next, like GNU Readline.
Replay flags stay per-line, and a macro replay that accepts a line keeps its
remaining bytes for the next prompt. Completed incremental and
non-incremental history-search memories (each query and direction, plus the
non-incremental match position used by `-again`) are likewise `Editor`-owned
and persist independently across reads; emacs and vi non-incremental search
share the latter, so vi `n`/`N` continues that query. Active searches, pending
operators, counts, marks, and insert recording stay per-line. The vi character-search target and last change
are also `Editor`-owned, so search-again, character-search repeat, and dot
repeat work on the next prompt.

## Terminal Boundary

Terminal access is isolated behind `TerminalIo`. The editor consumes
`TerminalEvent` values and writes through terminal methods instead of reading
from stdin or writing escape sequences directly throughout the command code.
`TerminalEvent` is non-exhaustive, so backends match it with a wildcard arm and
new event kinds can be added without breaking embedders.

On Unix, the concrete `Terminal` handles raw-mode setup and restoration,
terminal size, resize events, byte input, signal events, visible bell, keypad
mode, and display clearing. On Windows, the built-in console backend saves and
restores console modes, reads native key and resize records, converts Unicode
input to UTF-8 bytes, writes UTF-8 text through UTF-16 console output, and uses
VT output. It requires console standard input and output with VT output support;
Ctrl-C is console input, not a POSIX signal, so the Windows default SIGINT
policy is `Interrupted`. On targets that are neither Unix nor Windows, the
built-in backend remains available for compilation but returns `Unsupported`
for live terminal operations. `enable-meta-key` defaults on; the built-in
Unix backend enables and disables meta mode only when terminfo advertises `km`
and both `smm` and `rmm` sequences. A pinned Readline 8.3-p6 runtime
probe emits no meta-mode bytes for the same validated `km`/`smm=\E[?1034h`/
`rmm=\E[?1034l` entry, even when `enable-meta-key` is explicitly on; Sushline
follows the advertised capabilities instead. The guarded fixture
([driver](.github/scripts/readline-meta-key-mode.py)) checks the exact GNU
transcript and the Sushline default/on/off transition counts, but this is a
bounded runtime observation on one entry, not source-level proof or a claim
about every terminal. The editor notifies `TerminalIo::set_meta_key_enabled`
during setup, cleanup, and signal recovery; custom `TerminalIo` implementations
own whether and how to act on that notification. Tests and embedders can provide
their own `TerminalIo` implementation, including an in-memory terminal for
editor behavior tests without a real TTY.

The built-in terminal reads the input the terminal holds as one batch, like
GNU Readline, which processes the input that is available character by
character and redisplays once. The editor dispatches a batch character by
character, draws the pending text before a key that interrupts it, and keeps
the bytes that follow an accepted line in the input stream, so the next read
continues with them. A key that changes the display without running a command,
like an incremental-search query, redraws at once in Sushline. Current pinned
oracle fixtures do not establish GNU incremental-search query-redraw cadence.
A custom `TerminalIo` implementation owns its own read granularity; the editor
draws the text of an event once, when the event ends.

Every error text the editor writes goes through `TerminalIo::write_diagnostic`:
the inputrc diagnostics, the readline error messages, and the history
expansion failure message. The print-only history expansion result joins them
on that sink, because a GNU Bash 5.3 probe observed that result on standard
error. The built-in terminal writes them to standard
error, so an embedder's standard output stays free of
them. The inputrc diagnostics and the readline error messages are written
there like GNU Readline writes its own error text; the history expansion
failure message is the built-in terminal's own choice, because that
destination has not been observed on the GNU side with separated streams. A
custom backend keeps the default of writing the diagnostics to its own
output stream.

A diagnostic that reaches the terminal's own screen moves the terminal
cursor, so the display model follows it. `TerminalIo::diagnostics_use_terminal`
reports whether the diagnostic sink is that screen; the built-in terminal
compares standard error with standard output. A diagnostic written to another
stream leaves the display untouched, so the next redisplay starts at the
rendered line again instead of erasing what the terminal already showed.

The built-in `Terminal` has independent pre-read signal policies:
`set_catch_signals(bool)` selects the eight non-`SIGWINCH` signals and
`set_catch_sigwinch(bool)` selects resize catching; both default to `true`.
They apply on raw-mode entry, preserve inherited `SIG_IGN`, and restore only
changed dispositions on exit. Because termios and signal dispositions are
process-wide, the built-in backend allows only one active raw-mode session; a
second entry returns `WouldBlock`. Custom `TerminalIo` implementations own
their signal policy. The built-in backend retains each distinct pending signal
kind separately and drains them one at a time; repeated instances of one kind
can coalesce. Raw-mode release captures pending SIGINT for its existing
redelivery path, while other pending kinds remain available after re-entry. An
interrupted built-in poll/read without a caught event yields
`TerminalEvent::Wakeup` so the editor can recheck `Hooks::check_signals`.

During an active `read_line`, Sushline may translate terminal and signal events
into editor behavior; process-wide policy and post-read control flow remain the
embedder's responsibility. `TerminalIo::sigint_policy` supplies the editor's
initial SIGINT read-result policy: the built-in terminal selects `Continue`,
while custom backends default to `Interrupted`; the embedder
can override either through `Editor::set_sigint_policy`. `Continue` echoes
`^C` and processes queued bytes in the same read, while `Interrupted` returns
`ReadlineResult::Interrupted` and leaves queued suffix bytes for the next read.
This applies to SIGINT and unquoted Ctrl-C input only; other signals retain
their existing path, and the policy itself does not install or re-raise signals.
On Unix, the built-in terminal restores terminal/signal state before applying
the policy, then re-delivers a genuinely caught SIGINT once to the saved caller
handler or, by default, `SIG_DFL`. Fatal redelivery prevents either read-policy
result.
`Terminal::set_reraise_sigint_default(false)` opts out for `SIG_DFL`, allowing
the read policy to apply instead. `SIG_IGN` stays ignored; hook-only reports and
literal Ctrl-C bytes never trigger redelivery. When built-in catching is disabled,
caller-owned dispositions remain in force and hooks can report pending signals
through `Hooks::check_signals`.

Both read drivers use `ActiveRead` for queued work, editor deadlines, and
hook dispatch. Blocking reads fold the optional idle interval into the
backend wait; session hosts supply events and schedule their own poll using
the same timer state. Each read samples its initial cadence after startup;
an explicit startup setting (including disabled) takes precedence. Hook
changes are visible before replay. Idle return resets the timer using the
read clock before replay; other interval changes rearm at scheduling time.
Suspension and draft restoration do not rewind it. Zero still requires a
backend readiness check or a host poll, with at most one tick per poll.
Key and line expiration notify before fallback or
completion; terminal and application signals other than SIGINT replay hook
operations before handling. Signal cleanup and redelivery or application of
resize dimensions precede propagation of a replay error. Idle callbacks run only after ready work and do not expire editor
deadlines. Hooks do not own the terminal.

Terminal escape bytes that are not terminfo-backed live in
`terminal::escape`. Terminfo supplies clear, flash, keypad, active-region, and
Unix meta-key mode sequences; the built-in terminal does not invent fallback
meta-mode bytes when `km`, `smm`, or `rmm` is missing. Fixed ANSI helpers own
cursor movement, clear-to-end strings, bracketed paste toggles, cursor
save/restore, and fallback visible bell bytes.

## Display Ownership

Redisplay orchestration lives in `display.rs`. It combines prompts, buffer
rendering, completion display state, cursor placement, and terminal writes for
the active line. It does not own cell-width rules or escape string literals.

`buffer/render.rs` is pure buffer rendering: it converts editable bytes into a
rendered string plus point widths, including control-character and meta-byte
display semantics. A rendered string also carries the bytes the terminal is
to receive, and the two are told apart: a byte that spells out no character
is written as a marked placeholder, and a character is written as itself, so
a character an application uses for its own glyphs is never read as a byte. `prompt.rs` owns prompt marker parsing, including hidden
regions, and the prompt's escape policy: the prompt text is drawn as it is
given and only Readline's own invisible markers are read, while the shell's
prompt spelling is an explicit choice (`PromptEscapes::Shell`). That choice
reads the backslash sequences a shell reads in a prompt, in the two passes a
shell reads them: the escapes, then the quoting the shell's expansion removes.
`completion/display.rs` owns completion candidate layout and pagination.

`width.rs` centralizes shared cell-width primitives and ANSI-aware output
measurement. It intentionally keeps prompt marker parsing, completion-visible
width, and buffer control-character rendering as distinct semantics rather
than folding them into one generic rule.

## Keymaps, Variables, and Inputrc

Key bindings and Readline variables live in editor-owned `KeyMap` and
`Variables` structures. The inputrc parser mutates those structures by applying
`set` commands, function bindings, macros, conditionals, and includes.

`Config` selects the application name, initial editing mode, inputrc discovery
policy, key-sequence timeout, and automatic history insertion policy. Runtime
inputrc reloads update the same keymap and variable state used by the read
loop.

The inputrc parser separates fatal problems from the non-fatal diagnostics
that GNU Readline prints and keeps reading past. A `set` directive that names
an unknown variable, or a value that GNU Readline rejects, is reported as an
`InputrcDiagnostic` and ignored, so the rest of the file still applies. The
editor prints those diagnostics before the next prompt, like GNU Readline
prints them while it starts up, and keeps them available through
`Editor::inputrc_diagnostics`.

## Completion Boundary

Completion uses structured request and response values. `CompletionRequest`
carries a `CompletionContext` describing the current line, point, word range,
triggering key, completion type, quote metadata, and any application-supplied
quoted byte ranges. By default `quote_character` and `found_quote` reflect
Sushline's completion parser, including its apostrophe marker for ANSI-C `$'`
completion. ANSI-C delimiters are removed for matching while escape spellings
remain raw; default insertion uses ordinary quote handling rather than Bash-specific
ANSI-C quoting. Applications can provide shell-specific spelling through
`Hooks::quote_completion`. The opt-in `Hooks::completion_quote_state` can instead
supply absolute raw-line byte ranges and those two metadata fields for an application
parser; Sushline does not parse that syntax. Invalid ranges discard the entire
override. `Hooks::dequote_completion_word` remains responsible for any
application-specific decoded word bytes. `CompletionResponse`
returns byte replacements, optional display text, and completion options such as
filename quoting, suffix/prefix insertion, sorting, and append behavior. Its
optional `common_prefix` is an application-supplied raw-byte prefix used for
LCD insertion, list-prefix decoration or abbreviation, brace completion, and
exported matches. It is honored only when nonempty candidate sets all share it
as a byte prefix; an invalid override falls back to the derived longest
byte-prefix, and `Some(empty)` suppresses common-prefix insertion.
`CompletionOptions::preserve_duplicates` opts out of replacement-byte
deduplication; false keeps the existing first-occurrence behavior after sorting.
Boundary selection comes first. In the shared raw-byte completion scanner,
`Hooks::completion_word_breaks` selects break bytes and
`completion_quote_characters` selects delimiters (default apostrophe and
double quote; `Some` replaces the set). Without an application quote state,
`completion_word_break_is_quoted` can suppress a break at a specific raw-line
position. A valid `completion_quote_state` instead supplies quoted byte ranges
that take precedence when the scanner checks that callback for the current
completion operation. The scanner's configured delimiter and backslash rules
remain active; the ranges and metadata are copied into `CompletionContext`.
Windows native
filename lookup uses the same policies with its native separator handling.
Only an actual immediately preceding break in `completion_special_prefixes` is
added to the replacement range and prepended raw to the shell-dequoted word.
Custom boundary delimiters and retained prefixes are not fed into shell quote
metadata unless the embedder supplies that metadata. Editing and shell-word
commands do not use the new quote state; raw dynamic-history and
spell-correction prefixes continue to use the break set and quoted-break
predicate only.

After boundary selection and Bash-style dequoting, `Hooks::dequote_completion_word`
runs with `CompletionWordScope::Application` on the original full context for
each newly generated regular request. When supplied, `CompletionContext::quoted_ranges`
lets this hook interpret byte-level quoting without adding an editor-owned
shell parser. Built-in filename fallback reuses that
result only when the full pre-hook filename and application `CompletionContext`s
compare equal, including their word bytes; equal byte ranges alone are not
enough. Otherwise, the hook receives the selected filename context with
`CompletionWordScope::Filename` only when filesystem lookup is used. On Windows,
native filename dequoting can preserve a backslash that Bash dequoting removes
(for example, `dir\mat` versus `dirmat`), so equal offsets can still require a
second call. Each result belongs to its own context. `None` keeps existing
behavior, including native Windows filename lookup. `Hooks::rewrite_completion_word`
can then change the full word for application providers and candidate filtering
only. Both hooks receive `HookEditor`. Explicit draft edits stop further lookup
and discard any candidates already generated.
For a word substitution the editor retains the original raw line, point, byte range, quote
metadata, key, and completion type. Neither substitution changes the context
passed to `quote_completion`. Cycling a saved menu and filtering raw
dynamic-history prefixes bypass both hooks.

Built-in filename lookup keeps the editor's filename context separate from the
lookup bytes. `rewrite_filename_lookup_word` can rewrite the semantic word (or
by default the platform's dequoted filename word) with the selected quote
delimiter (`None` when unquoted) and `&mut HookEditor`. Replay precedes
reading filename options; an edit cancels generation. Before lookup, `glob_expand` runs with `&mut HookEditor<'_>` after the pattern; an explicit draft edit cancels glob insertion. Non-pattern glob fallback
uses the same path without a filename context, taking both lookup input and
display spelling from the original word. The rewrite result selects the lookup directory and
basename prefix without changing the request, source range, quote metadata, or
typed directory spelling. The `rewrite_filename_prefix` hook can then change
only the basename prefix. The `rewrite_filename_entry` hook transforms each raw
basename (including `.` and `..`) before hidden-file filtering and prefix
comparison. The result supplies the candidate basename; an empty prefix still
excludes the spellings `.` and `..`. Build candidates with
`CompletionCandidate::new` or `CompletionCandidate::plain` and read them with
`replacement_bytes` and `display_text`. With `CompletionOptions::filenames`
enabled, `CompletionCandidate::with_file_kind` supplies a portable
`CompletionFileKind` without a host path or stat lookup; `directory` is the
shorthand for `Directory`. It feeds the same directory insertion and listing
rules (including symlinks to directories) and visible-stats markers as filesystem
candidates. Annotated directories, symlinks, executables, and regular files
use the existing `LS_COLORS` classes. For an annotated custom label, the color
span is the label before adding any directory slash or visible-stats marker.
Default labels and filesystem rows retain basename-prefix coloring, and labels
with explicit SGR styling are not recolored. There are no new special-file
colors or link-target lookups for annotated rows.

Unannotated candidates still use spelling-based filesystem lookups. Built-in
filename rows keep private filesystem metadata when the lookup word or entry
was rewritten. Metadata belongs to the row: cloning, filtering, and sorting
preserve it, and deduplication keeps the surviving row's metadata. `set_display`
retains it; `set_replacement` drops it, and direct edits that change the original
replacement bytes make it inapplicable. The three discovery hooks default to
`None` and leave application-provided candidates alone.

Directory insertion and listing, `visible-stats`, and export classify filesystem
candidates. `rewrite_filename_stat_path` receives the resolved candidate
spelling, not the private lookup path. `None` preserves the cached filesystem
kind or the default spelling-based classification; without cached metadata,
visible stats continue to stat the replacement with trailing slashes removed.
An explicit file kind bypasses the hook. The filename rewrite hooks above each receive `&mut HookEditor<'_>` after their byte argument; an explicit draft edit cancels the surrounding completion. Ordinary directory insertion uses the
effective `mark-directories` value; symlink-to-directory insertion also requires
`mark-symlinked-directories`. Listing decoration can add suffixes but does not
rewrite labels, so alternate
classification cannot remove an existing slash. `LS_COLORS` continues to use the
original filename information, separate from these suffix checks.

On insertion, `quote_completion` receives `&mut HookEditor<'_>` after its context and owns the spelling when it returns bytes; an explicit draft edit cancels the insertion.
Only when it declines and filename quoting is enabled does
`filename_quote_characters` add bytes to the backslash-escaping pass for
unquoted filename candidates.
Existing shell escapes and quoted spellings, including the single-quoted
line-feed fallback, are unchanged. The default adds no escapes.

The editor owns the mechanics of applying completions, displaying candidates,
menu cycling, and repeated completion state. Completion sources may be built in
or supplied by hooks.

Internally, completion dispatch stays in `completion/engine.rs`; candidate
insertion and requoting live in `completion/insert.rs`; menu-completion state
cycling lives in `completion/menu.rs`; display layout, filename discovery, and
quoting helpers stay in their own sibling modules.

## History Storage and Files

`HistoryBackend` is the synchronous editor contract. Editor navigation and
search dispatch through `H` and borrow entries by resident index; expansion
hooks and binding configuration can borrow through the object-safe trait.
Persistence is not part of the contract.

The built-in `History` stores entries, timestamps, undo metadata, cursor state,
stifling state, and the loaded-file boundary used by append-new writes. Search,
navigation, expansion helpers, and file reads that preserve command-line bytes
operate on that state. Timestamp metadata retains its raw bytes, including
invalid UTF-8 and NUL suffixes under the default read policy; explicit NUL
truncation is available with `HistoryNulPolicy::TruncateAtNul`. The
`gnu_timestamp_bytes()` accessor exposes the bytes before the first NUL, and
`gnu_timestamp_text()` is the corresponding lossy UTF-8 view. Timestamped
writes preserve the stored timestamp bytes.

Full history writes are unlocked. For regular destinations, writes and
truncation rewrites write through a unique sibling temporary file created with
exclusive creation, set owner-only (`0600`) on Unix, and renamed into place;
concurrent full writes are last-writer-wins.

Append writes only the selected entry range. On Unix and Windows, an OS lock on
the current history file serializes cooperating Sushline appends and the entire
truncate read/modify/atomic-replace transaction across threads and processes for
the same history path. After locking, each operation verifies that the path
still names the locked file and retries otherwise, so a waiting append reaches
the replacement rather than a replaced inode. Unrelated paths do not contend;
full writes, reads, and external writers remain uncoordinated. Appends are not
crash-atomic. Sushline creates a missing append destination (owner-only on
Unix) even when no entries are selected. In the
pinned GNU History 8.3 missing-target fixtures, `append_history` instead returns
status 2 (`ENOENT`) without creating a file for both zero and one requested
entry. This is a Sushline convenience, not GNU compatibility.

For non-regular destinations (resolved through symlinks, for example
`history -> /dev/null`), full writes truncate and write in place with the link
preserved, and `truncate_file` rejects non-regular destinations with an error
like GNU. Reads (`read_file`/`load_file` and range variants) check the opened
descriptor and reject non-regular inputs with an error like GNU, while symlinks
resolve to their target descriptor. Full writes to regular destinations reset the mode to `0600` on Unix
even when the destination pre-existed with a wider mode. On Unix and Windows,
output files receive one explicit close attempt after successful writes; close
errors are returned and never retried. Atomic replacements are renamed only
following successful close, so a close error leaves the old destination unchanged
(or a missing destination absent) and removes the temporary sibling on a
best-effort basis without masking the error. Append and
non-regular in-place writes can already have changed the destination when close
fails; append-new does not advance its loaded-file boundary on failure. On other
Rust targets, writes retain drop-only close behavior and cannot report close
errors. No fsync or crash durability is promised on any target. Concurrent-writer
merging is embedder policy.

A history file's physical lines become entries through an explicit grouping
policy. The default, `HistoryMultiline::PerLine`, makes each physical command
line an entry of its own, which is GNU's default `history_multiline_entries`
mode: the first line after a timestamp record carries that timestamp, the lines
after it carry none, and blank lines carry no entry. `HistoryMultiline::Joined`
makes the lines that follow a timestamp record one entry, which is GNU's mode 1
for a file in GNU's timestamp format. In the pinned GNU 8.3 timestamped
joined-range fixture, selecting only the blank physical command line returns
an untimestamped empty entry in both
Sushline and GNU for `(1,1)` and `(1,2)`. With implicit/default `#`, a
first-line timestamp selects timestamped format in both.

Guarded GNU 8.3-p6 direct-History fixtures show that explicitly selecting `!`
recognizes `!` records as metadata and leaves `#` records as command text,
including a later `!` record after a plain-first command. A separate
`plain-first\n#1700000000\nhash-later\n` fixture distinguishes the implicit
zero marker from explicit `#`: zero leaves the `#` line as a third command
with empty timestamps, while explicit `#` yields two entries, a generated
`#<seconds>` timestamp on `plain-first`, and the literal `#1700000000`
timestamp on `hash-later`. Sushline's options readers retain first-line format
selection for implicit `None`/`Some(0)` and recognize explicitly selected
nonzero markers, including `#`, throughout the file. They generate
`<marker><current Unix seconds>` for entries without an explicit timestamp
record when the marker is explicit, matching the guarded `!` and `#` cases.
These are fixture-scoped observations, not a general GNU compatibility
guarantee. Writers emit a record before an entry that carries one, so a
timestamp-enabled write can begin with a command line and hold a timestamp
record later. With the implicit/default marker that later `#` is command text;
explicitly selecting `#` recognizes it as timestamp metadata.
`read_file`/`load_file` and their range variants take the default; the
`read_file_with_multiline`, `load_file_with_multiline`,
`read_file_range_with_multiline` and `load_file_range_with_multiline` entry
points take the grouping policy. The options-taking APIs also allow an explicit
timestamp marker. The default range policy is the pinned GNU
Readline 8.3 patch-level-6 edge behavior described by the public
`HistoryRangePolicy` rustdoc and exercised by the range-policy matrix in
`history/tests/history.rs`: equal/reversed bounds select at most one command
position, stopping at a timestamp boundary at FROM. The options-taking range
read/load APIs also accept `HistoryReadOptions::range_policy` with
`HistoryRangePolicy::Sushline` to keep the previous equal-position and
reversed-through-EOF selection. Forward ranges and explicit `None` suffixes
are unchanged. Full-file imports ignore this option.
The editor can add accepted lines automatically when configured, but long-term
save timing remains controlled by the embedder.

## Embedding Interface

The embedder supplies:

- Expanding prompts before passing them to `Editor::read_line`. The editor draws the prompt it is
  given; `PromptEscapes::Shell` reads the shell's spelling of a prompt instead, so a
  caller holding a prompt the shell would expand can hand it over as it is written.
- Initializing process locale state when locale-sensitive completion ordering
  is wanted. Completion sorting delegates ordering to libc `strcoll`, so the
  candidates are ordered by the process locale whichever path matches them.
  If a sort key contains a NUL, the entire list uses byte order instead.
  `completion-ignore-case` matches filename candidates by whole scalars
  through the locale the editor owns from the environment when that locale is
  UTF-8, and otherwise falls back to a byte-wise mapping - libc `tolower` on
  Unix, ASCII folding elsewhere - which is not multibyte case folding.
  The editor's history search honours `search-ignore-case` with the locale it
  owns from the environment, not the process locale: it takes the first non-empty of
  `LC_ALL`, `LC_CTYPE` and `LANG`, and
  falls back to ASCII byte folding when that locale is unavailable or the
  bytes are not valid UTF-8. The public History byte-search API stays
  ASCII-only and consults no locale.
- Supplying and persisting history according to the embedding program's policy.
- Programmable completion state and candidate generation.
- Shell-specific completion quoting, glob expansion, history expansion status,
  spelling correction, shell word ranges, and shell expansion through `Hooks`.
- Executing application commands for `bind -x`.
- `edit-and-execute-command` policy.
- Translating `ReadlineResult` into the embedding program's input and control
  flow model.
- Handling process, job-control, and signal policy outside an active
  line-editing session.

## Test Structure

Unit tests cover internal behavior. PTY oracle tests compare observable
Readline and History behavior against GNU Bash 5.3 on `PATH`. CI uses Bash 5.3
patch level 0 linked to Readline 8.3 patch level 6. The installer verifies the
base tarball, ordered patch series, and final source patch level; the runtime
probe checks the host version, the Readline release number where readable, and
the configured patch level. The runtime release number does not identify a patch
level; CI verifies the patch sources and the oracle gate refuses another
configured level. The test targets are behind the `oracle` feature of the
`readline` crate, so a host
without that Bash can run the rest of the suite with
`cargo test --workspace --no-default-features`. Embedding-program tests should
focus on application state, completion builtins, prompt expansion, and history
policy.
