# Readline and History Compatibility

[Target and API](#target-and-api) · [Implemented surfaces](#implemented-surfaces) ·
[Embedding API map](#embedding-api-map) ·
[Deliberate choices and known differences](#deliberate-choices-and-known-differences) ·
[Non-goals and evidence](#non-goals-and-evidence)

## Target and API

Sushline targets the observable behavior of GNU Readline **8.3 patch level 6** and the GNU History Library in
that release. It is an independent, pure Rust implementation: `sushline::readline` provides the editor and
application hooks; `sushline::history` provides Rust-owned history state, file I/O, and expansion.
Compatibility means behavior through these APIs, not source or binary compatibility with the C libraries.

CI runs pseudo-terminal (PTY) comparisons on GNU Bash **5.3 patch level 0** linked to the installed Readline
8.3-p6 library, not Bash's bundled copy. The [oracle installer](.github/scripts/install-readline-oracle.sh)
applies GNU patches 001–006 in order, verifies each source digest, and checks the final source patch level.
Runtime Readline version signals identify release 8.3, not the patch level; for CI, the pinned source digest
below establishes patch level 6:

`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`

For commands Bash registers itself, such as `magic-space` and `history-expand-line`, the reference is Bash's
editor command, not a standalone GNU Readline command. Sushline is not a Bash implementation.

## Implemented surfaces

The surfaces below describe Sushline's GNU Readline 8.3-p6 and GNU History behavior through Rust APIs.
The [embedding API map](#embedding-api-map) connects GNU application needs to Rust interfaces.

### Editing, keymaps, and inputrc

Emacs and vi keymaps provide common motion, editing, kill/yank, undo, numeric-argument, and keyboard-macro
operations; vi mode also supports operators, counts, and change replay. Per-editor inputrc and `BindApi`
configure bindings and variables, with conditionals, includes, reloads, and diagnostics for rejected settings.
`force-meta-prefix` makes `\M-` bindings use ESC independently of `convert-meta`. Inputrc is parsed as bytes
and treats LF and CRLF as line endings; unlike pinned GNU Readline 8.3-p6, CRLF does not become part of
bindings, values, conditionals or include paths. A bare CR is not a line separator. See
[editing](readline/tests/oracle/editing.rs), [inputrc](readline/tests/oracle/inputrc.rs), and
[binding tests](readline/tests/bind.rs).

In Emacs overwrite mode, counted Backspace inside the line blanks only the
characters available before the cursor, even if GNU would pad beyond them.

When recording a keyboard macro, consecutive ASCII self-inserts in one input batch group
as GNU typeahead (only the first is recorded). Separately delivered keys, quoted input and
non-ASCII bytes remain distinct so replay cannot truncate a multibyte character.
Where GNU can omit character-search targets, sushline records them along with vi replacements
and mark or register names, so replay does not consume the next key as an argument.
Keyboard replay and inputrc macros share GNU’s 17-level nesting limit. Overflow
discards the active expansions, not the remaining terminal input.

### Completion

The editor handles candidate insertion, listing and pagination, menu cycling, filename completion, and
built-in quoting. Hooks can provide and filter candidates, dequote words, adjust boundaries, redirect lookup
paths, rewrite candidate names, classify file kinds, and customize quoting and display. `CompletionContext`
keeps provider mode and the actual key sequence, with a separate `readline` snapshot for GNU's operation code
and most recently recorded invoking-key code. These hooks separate lookup, display, aliasing, and
classification: a display-directory rewrite changes only the prefix, while a rewritten basename classifies
from its visible spelling by default unless an explicit file kind or stat-path override applies.
`export-completions` returns candidate records with a byte range for host interfaces.

In UTF-8 locales, `completion-ignore-case` compares each filename character with
one typed character, even when their byte lengths differ. GNU can skip typed
bytes in this case: in C.UTF-8 it matches `kzz` to `Kelvin`, while sushline
rejects that match and accepts `ke`.

Built-in filename completion supports directory marking, visible file-kind suffixes, and configured
`LS_COLORS` styles. Command completion checks Unix execute bits; on Windows it filters `PATH` entries by
`PATHEXT`, defaulting to `.COM;.EXE;.BAT;.CMD` only when that variable is unset. Directory insertion and
listing use separate policy for symlinks to directories; file-kind annotations let providers supply portable
metadata without requiring a matching host path. Filesystem-derived
special-file and mode information is platform-dependent. Filename data remains byte-oriented, including
invalid Unix filename bytes. The paired [completion oracles](readline/tests/oracle/completion.rs) and
[completion tests](readline/tests/completion.rs) cover selected quoting, lookup, classification, display, and
export cases; they do not establish behavior for every filesystem or color map.

### History expansion and storage

The editor supports history navigation, prefix and substring search, incremental and non-incremental search,
and history expansion. A leading `^` anchors non-incremental queries (including vi `/` and `?`)
to the start of a line. Incremental search treats `^` literally. Search preserves the saved draft and its undo state across navigation; the history API
also provides event and word designators, modifiers, quick substitution, and print-only expansion.
Prefix and substring history-navigation searches keep an edit to a recalled entry available during the read,
then restore that entry if a different line is accepted or the read ends without acceptance; returning to and
accepting the edited entry keeps it when `revert-all-at-newline` is off. This avoids retaining an unaccepted
intermediate edit in saved history, unlike GNU.
Ordinary history navigation preserves edits when the setting is off. Incremental and prompted non-incremental search
keep their separate entry-edit behavior. When a short history line replaces a multi-row line under a prompt with
Readline invisible markers in a single-byte locale, Sushline clears and redraws the full prompt and line; this avoids
a GNU Readline 8.3-p6 redisplay defect that can leave prompt escape-sequence bytes visible. The paired PTY regression
is in `readline/tests/oracle/display.rs`.
`HistoryBackend` is a synchronous, byte-oriented embedding contract; persistence remains the host's
responsibility when using a custom backend. Cursor snapshots translate front trims and preserve the draft; after
an explicit entry removal or a clear, restoring a snapshot returns the cursor to the current end rather than
selecting a different entry at the saved numeric position.

The built-in `History` owns entries, cursor state, stifling, timestamps, and multiline metadata. It supports
full and ranged reads, writes, appends, and truncation, with configurable timestamp recognition and multiline
grouping. Its borrowed entry view is an ordered `VecDeque`: iteration and indexing do not copy, and callers
must not assume the entries form a contiguous slice. Case-insensitive editor search uses one-to-one lowercase
matching on supported UTF-8 locale paths and otherwise falls back to ASCII-byte matching; it is not full
Unicode case folding. The standalone byte-search helper folds ASCII only. In UTF-8 incremental search, an
unquoted NUL is ignored so the query can continue, while quoted NUL is literal; this is an intentional
difference from GNU Readline 8.3, which freezes the query. With UTF-8 input and `convert-meta` off, an
unquoted invalid high byte stays in Sushline's incremental-search query and preserves the last match when the
query fails; Readline 8.3-p6 inserts that byte into the recalled line instead. See [History tests](history/tests/history.rs), the [backend contract](history/tests/backend.rs),
and [paired history oracles](readline/tests/oracle/history.rs).

A separate [benchmark workflow](.github/workflows/history-benchmark.yml) measures large-file loading on its
configured host and fixtures. Its results are not a general performance guarantee.

### Terminal integration

`TerminalIo` separates editing from terminal transport. The built-in Unix backend manages raw mode, terminal
size, resize events, and signals; rendering uses terminfo where available and ANSI sequences for cursor
movement and bracketed paste. The built-in Windows backend requires VT output support; other targets can
provide a custom backend. Hosts that print unterminated output can provide a one-shot starting column with
`Editor::set_initial_column`.

`Prompt::new` recognizes Readline's invisible markers, not shell prompt expansion; `PromptEscapes::Shell`
decodes shell-style escape pairs and preserves three-digit octal output byte-for-byte. Adjacent octal bytes
that form valid UTF-8 are measured as text; invalid bytes count individually. Byte-based prompt APIs preserve
invalid bytes on byte-capable terminals; lossy UTF-8 accessors are explicitly separate, and the Windows
console substitutes U+FFFD for invalid bytes.
Bracketed paste is a byte-stream convention, not an authenticated clipboard boundary: the first matching
`ESC[201~` ends the paste, so untrusted clipboard input needs filtering or confirmation from the terminal or
host. Paste bytes bypass `convert-meta`, so only a literal end marker closes the paste.
In the default Emacs keymap, Ctrl-V and Ctrl-Q are both `quoted-insert`; users who want an accidental
Ctrl-V to leave the next terminal paste untouched can override only Ctrl-V in inputrc:

```inputrc
"\C-v": ""
```

Ctrl-Q remains available for literal input, and bracketed paste stays enabled.

The [session tests](readline/tests/session.rs), [display oracles](readline/tests/oracle/display.rs),
[horizontal-scroll oracles](readline/tests/oracle/horizontal_scroll.rs), and
[editing oracles](readline/tests/oracle/editing.rs) cover selected prompts, resize, redisplay, and terminal
input cases. Exact screen and cursor behavior remains terminal- and fixture-dependent.

## Embedding API map

Reference: [GNU Readline 8.3 manual](https://tiswww.case.edu/php/chet/readline/readline.html), Chapter 2,
“Programming with GNU Readline.” This map groups its functions, variables, callbacks, and terminal services by
application task; it is not a symbol-for-symbol C interface. “Supported” means the Rust surface exists and is
exercised by public Rust tests. Public exports are listed in [`readline/src/lib.rs`](readline/src/lib.rs).

### Application-interface crosswalk

Hook access follows the capability type, not the moment. `on_command` and `on_command_key` receive
`&mut CommandEditor`; `pre_prompt` and `pre_input` receive `&mut StartupEditor`; `event_hook` receives
`&mut EventEditor`; every other `Hooks` callback receives `&mut HookEditor` at its pipeline stage: input,
timeout/signal notifications, editing-moment hooks (version, status, macro text, expansion, alias,
edit-and-execute, spelling, history, word-break, quote, shell-word), and all interactive completion/filename
hooks (dequoting, word rewrites, providers, filters, filename lookup and
directory/display-directory/prefix/entry/stat-path rewrites, glob expansion, quoting and quote-configuration,
finalized-candidate picker, display hook, name providers). `StartupEditor` and `EventEditor` deref to
`HookEditor`.

Shared operations live once on the `HookAccess` trait: queued draft edits and undo registration, bell,
named-command invocation, synchronous configuration accessors (`bind_api`, `variables`/`variables_mut`,
`apply_edit`, `insert_text`), and prompt, message/feedback, display, geometry, input, cutoff, and
idle-interval operations (`set_prompt`/`save_prompt`/`restore_prompt`, `set_message`/`clear_message`/
`message`, `clear_visible_line`/`on_new_line`/`force_display_update`/`crlf`, `screen_size`/
`set_screen_size`, `queue_input`, `set_limit(Option<ReadLimit>)`,
`event_hook_interval`/`set_event_hook_interval`). Both `CommandEditor` and `HookEditor` (hence
`StartupEditor`/`EventEditor`) implement it, so one helper bounded by `HookAccess` runs in startup,
pre-input, idle/event, completion-adjacent, and command hooks. No callback receives `&mut BindApi`, and
`event_hook_interval` takes no editor. Moment-only operations stay on their editors: `snapshot` on
`HookEditor` (visible on `StartupEditor`/`EventEditor`), accept/request-key/application-command invocation
and keyed listing on `CommandEditor`, keyless listing on `StartupEditor` (also `EventEditor`), and
acceptance on `EventEditor`.

The fourth column gives callability during an active read — the callback or operation moment where one exists — together with the scope and precedence limits on that callability, not broader GNU claims beyond
linked fixtures/tests. Startup hooks run before the first render (`pre_prompt`) and after it before macro
replay/input (`pre_input`); command hooks run during dispatch, completion hooks only at candidate-pipeline
stages, event hooks when due. Hosts reach the same synchronous `ActiveReadConfiguration` value through
`HookAccess::configuration_mut` and `ReadLineSession::with_configuration` (`variables`/`variables_mut`,
`application_name`/`set_application_name`, `load_inputrc_str`/`load_inputrc_file`/`reload_inputrc`,
keymap binding through `bind_api`, redisplay replacement); queued operations keep their order. Host configuration reconciles
history indices and redraws before returning. See
[README startup and command hook contexts](README.md#startup-and-command-hook-contexts).

| GNU application need | Rust outcome | Public evidence | Callability during a read, scope and precedence |
| --- | --- | --- | --- |
| `readline`, `rl_instream`, `rl_outstream`, `rl_getc_function` | `Editor::read_line` uses per-editor `TerminalIo`; `Terminal::set_display_stream` selects standard output or error for built-in display (stdout by default); host sessions receive events; no global `FILE *`. | [sessions](readline/tests/session.rs), [split-stream display](readline/tests/non_terminal_input.rs), [host-driven session](README.md#host-driven-line-sessions) | Configure the built-in stream before raw-mode entry; blocking reads own stream I/O; hooks cannot touch streams or re-enter; hosts use `feed`/`poll`. |
| `rl_set_paren_blink_timeout` | `Config::paren_blink_timeout` defaults to 500 ms. Built-in redisplay skips the pause for buffered input, macro playback or zero duration. Otherwise it waits synchronously without polling for new input. | [display](readline/tests/display.rs) | `Editor::set_paren_blink_timeout` between reads; `ActiveReadConfiguration` through `HookAccess::configuration_mut` or `ReadLineSession::with_configuration` for the next blink. |
| `rl_redisplay_function` | `Editor::set_redisplay_callback`/`clear_redisplay_callback` with `RedisplayContext`, `RedisplayIo`, `RedisplayFrame`; no global. GNU p6 probe observes line/point and accepts `abc`. | [display](readline/tests/display.rs) | Shared `HookAccess` setters; next redraw; hosts via `ReadLineSession::with_configuration`. |
| `rl_readline_name` | `Config.application_name` selects application-conditioned inputrc stanzas; editor-owned. | [bind](readline/tests/bind.rs) | Shared `HookAccess::application_name`/`set_application_name`; affects later loads. |
| `rl_startup_hook`, `rl_pre_input_hook` | Both receive `&mut StartupEditor` for input/edits, prompt, message, cutoff, bindings/variables, dispatch map. GNU probe pins prompt replacement; startup binds `x` to `rl_beg_of_line`, pre-input binds `01` (`Ctrl-A`) to a custom application command. | [hooks](readline/tests/hooks.rs) | `pre_prompt` before first render; `pre_input` after display before key dispatch; edits redisplay, prompt replacement alone waits. |
| `rl_possible_completions` | `StartupEditor::list_completions` (also `EventEditor`) requests `PossibleCompletions` with an empty key and never invokes the picker; `CommandEditor::list_completions` uses the invoking key and, like ordinary completion, can invoke a configured picker that inserts its selection. | [hook listing](readline/tests/command_keys.rs) | Startup, pre-input and idle listing use an empty key; command listing runs at its operation position with the invocation key. Startup/idle listing uses threshold confirmation and paging (custom display bypasses confirmation); command listing pages without large-set confirmation. |
| `rl_prompt`, `rl_set_prompt` | `Prompt` supplies prompt; `ReadLineSession::set_prompt` and `HookAccess::set_prompt` replace/redraw without editing state. GNU probe pins replacement; SGR `shared-prefix`/point-2 cases confirm visibility only. | [sessions](readline/tests/session.rs), [application commands](readline/tests/command_keys.rs) | Active session `set_prompt`; `HookAccess::set_prompt` in `pre_prompt` or deferred in `pre_input`; in-read hooks redisplay on return, completion hooks defer, command hooks redraw. |
| `rl_already_prompted` | Rust-only `ReadOptions::already_prompted` with `Editor::read_line_with`, `Editor::start_read_line_with`, `SuspendedReadLine::start_nested_read_line_with`; host renders `Prompt` first; no global flag. | [sessions](readline/tests/session.rs), [host-driven session](README.md#host-driven-line-sessions) | Read-start only; cannot change after initial render. |
| Unterminated output before the prompt | `Editor::set_initial_column` one-shot starting column (default zero, no cursor query); geometry uses it; below-line output starts at column zero. | [display](readline/tests/display.rs), [oracle initial and reprint](readline/tests/oracle/editing.rs) | Set before next read or host session; consumed by that read. |
| `rl_line_buffer`, `rl_point`, `rl_end`, `rl_mark`, `rl_delete_text`, `rl_replace_line` | `ReadLineSnapshot` line bytes, byte point/mark; end is `line.len()`; `ReadLineSession::apply_edit` and command operations avoid mutable global buffer. | [hooks](readline/tests/hooks.rs), [sessions](readline/tests/session.rs) | Command dispatch gets `CommandContext`; edits queue via `CommandEditor`/`HookAccess::apply_edit`; `HookEditor::snapshot`; hosts `snapshot`/`apply_edit`. |
| `rl_add_defun`, `rl_bind_key`, `rl_bind_key_in_map`, `rl_bind_keyseq`, `rl_bind_keyseq_in_map`, `rl_unbind_key`, `rl_unbind_key_in_map`, `rl_unbind_function_in_map`, `rl_unbind_command_in_map` | `BindApi::bind_application_command` binds named application commands, `BindApi::apply_line` binds named functions, and `Hooks::on_command` handles application callbacks. `unbind_key` removes a parsed key sequence, `unbind_application_command` removes one application binding, and `unbind_command` removes bindings for a named built-in function in the current or target map. `bind_api_for_keymap` targets another map without selecting it. Pinned Bash 5.3 / Readline 8.3-p6 `bind -x` rebinds for the edited line. | [bind](readline/tests/bind.rs), [application commands](readline/tests/command_keys.rs), [pinned active-bind oracle](readline/tests/oracle/inputrc.rs) | In-read and command hooks share `HookAccess::bind_api`/`bind_api_for_keymap`; `select_keymap` chooses dispatch. |
| `rl_read_init_file`, `rl_parse_and_bind`, `rl_re_read_init_file` | `Editor::load_inputrc_file`, `Editor::load_inputrc_str`, `Editor::reload_inputrc`, `BindApi::apply_line`; parsing diagnoses unknown names/invalid values. | [bind](readline/tests/bind.rs), [hooks](readline/tests/hooks.rs), [inputrc oracle](readline/tests/oracle/inputrc.rs) | Hooks use `HookAccess::load_inputrc_file`/`load_inputrc_str`/`reload_inputrc`/`apply_line`; hosts use the same operations through `ReadLineSession::with_configuration`. Reload follows the configured path; disabled inputrc is a no-op, and file errors are returned. |
| `rl_set_keymap` | `Editor::select_keymap` and shared `HookAccess::select_keymap` choose map; Emacs selection persists, vi starts in insertion map. Keymap-targeted binding (`Editor::bind_api_for_keymap`, `HookAccess::bind_api_for_keymap`, `BindApi`) never changes dispatch. | [custom keymaps](readline/tests/custom_keymaps.rs), [hooks](readline/tests/hooks.rs) | Startup (first key), idle (next), command dispatch (later keys), hosts via `ReadLineSession::with_configuration`; input hooks before batch; timeout before `KeySequence`/`ReadDeadline`; other in-read hooks later keys. |
| `rl_variable_bind`, `rl_variable_value` | `Variables`, `Editor::variables_mut`; `BindApi`/inputrc apply settings and diagnose invalid; `enable-meta-key` uses the built-in Unix terminal's terminfo `km` flag and `smm`/`rmm` pair; an incomplete capability set is a no-op. The pinned Readline 8.3-p6 oracle does not emit these sequences for the same valid terminfo entry. | [variables](readline/tests/variables.rs), [bind](readline/tests/bind.rs), [meta-key capability fixture](.github/scripts/readline-meta-key-mode.py) | Hooks share `HookAccess::bind_api` and `variables`/`variables_mut`; hosts via `ReadLineSession::with_configuration`. |
| `rl_erase_empty_line` | Per-editor `erase-empty-line` defaults `off`, not inputrc; affects only normal empty-line `accept-line`, clearing visible display without changing bytes/history. | [session](readline/tests/session.rs) | Set during a read via `HookAccess::variables_mut().insert("erase-empty-line", "on")` (not an inputrc variable); read on `accept-line`; hosts via `ReadLineSession::with_configuration`. |
| `rl_callback_handler_install`, `rl_callback_read_char`, `rl_callback_handler_remove`, `rl_callback_sigcleanup` | `ReadLineSession` host-fed `feed`/`poll` and editor-owned cleanup; no C callback handler/cleanup. | [sessions](readline/tests/session.rs), [signals](readline/tests/signals.rs), [host-driven session](README.md#host-driven-line-sessions) | Event-loop alternative; not reentrant for blocking-read hooks. |
| `rl_filename_completion_desired`, `rl_filename_quoting_desired`, `rl_full_quoting_desired` | `CompletionOptions::filenames`, `noquote`, `fullquote`; `fullquote` forces filename-style quoting and applies `Hooks::filename_quote_characters` to non-filename candidates. GNU resets globals per attempt; Sushline scopes one `CompletionResponse`. | [completion](readline/tests/completion.rs), [hooks](readline/tests/hooks.rs) | `fullquote` overrides `noquote`; `filenames` + `noquote` disables default filename quoting. |
| `rl_filename_quoting_function`, `rl_filename_dequoting_function`, `rl_filename_quote_characters` | `Hooks::quote_completion` spelling (candidate, delimiter, type, `quote_filename`, match flag); `filename_quote_characters` escapes; `dequote_completion_word` semantic bytes (`Application` once per new request, reuse if equal, else `Filename`). | [completion](readline/tests/completion.rs), [hooks](readline/tests/hooks.rs) | At insertion; explicit edit cancels and stops generation/export incl `plusdirs`; menu/dynamic-history skip dequote. |
| `rl_completer_word_break_characters`, `rl_basic_word_break_characters`, `rl_completion_word_break_hook` | `Hooks::completion_word_breaks` splitting bytes (default space/tab/newline; GNU's `rl_basic_word_break_characters` starts `rl_completer_word_break_characters`); `Hooks::completion_word_break_is_quoted`/`CompletionQuoteState`; `Hooks::editing_word_breaks` for editing words. | [completion](readline/tests/completion.rs), [hooks](readline/tests/hooks.rs) | Hooks receive `&mut HookEditor`; explicit edit cancels command/completion and later hooks. |
| `rl_completer_quote_characters`, `rl_completion_quote_character`, `rl_completion_found_quote`, `rl_completion_quote_characters`, `rl_completion_suppress_quote` | `CompletionContext::quote_character`, `found_quote` (via `CompletionQuoteState`), `quoted_ranges`; `Hooks::completion_quote_characters` delimiters; `CompletionOptions::suppress_quote` suppresses closing quote. | [completion](readline/tests/completion.rs), [hooks](readline/tests/hooks.rs) | Per request/response; metadata does not dequote; delimiters affect boundaries only; explicit edit cancels completion. |
| `rl_filename_stat_hook` | `Hooks::rewrite_filename_stat_path` alternate resolved path only for classification (insertion slashes, listing, `visible-stats`), not matching/labels/spelling/quoting. | [completion](readline/tests/completion.rs) | Built-in and app candidates without explicit kind; explicit kinds/discovery/`LS_COLORS` bypass; explicit edit cancels. |
| `rl_completion_mark_directories`, `rl_variable_bind("mark-directories", ...)` | `mark-directories` policy; `CompletionOptions::mark_directories` overrides one response; gates ordinary/symlink insertion and listing, with `mark-symlinked-directories` extra insertion gate; `export-completions` keeps policy. GNU probe: `rl_variable_bind` changes both polarities; symlink listing follows callback, insertion needs both. | [completion](readline/tests/completion.rs) | Unset preserves policy; explicit values change insertion/listing slashes, never export/other policy. |
| `rl_completion_mark_symlink_dirs` | `mark-symlinked-directories` gated by `mark-directories`; `CompletionOptions::mark_symlinked_directories` overrides only insertion; listing/`export-completions` keep policy. `visible-stats on` shows symlink-to-directory `@` (real `/`), portable `/@`, off keeps display slash. | [completion](readline/tests/completion.rs) | Unset preserves policy; explicit values change only symlink insertion. |
| `visible-stats` | When enabled, filename completion listings and `export-completions` append type markers; Unix executable files use execute bits, while Windows uses case-insensitive `.EXE`, `.CMD`, `.BAT`, `.COM` markers. | [export](readline/tests/completion/export.rs), [filename](readline/src/completion/filename.rs) | Only filename rows receive filesystem type markers. |
| `colored-stats` | Filename listing colors use `LS_COLORS`; Unix executable files use execute bits, while Windows selects the `ex` class only for case-insensitive `.EXE`, `.CMD`, `.BAT`, `.COM` files. | [filename](readline/src/completion/filename.rs) | Windows PATH-search `PATHEXT` does not change this fixed color-class rule. |
| `rl_directory_rewrite_hook`, `rl_directory_completion_hook`, `rl_symbolic_link_hook` | `Hooks::rewrite_filename_directory` lookup enumeration; `Hooks::rewrite_filename_display_directory` replacement/export prefix. GNU `rl_directory_completion_hook` combines both; `rl_symbolic_link_hook` is alias. | [completion](readline/tests/completion.rs) | Built-in filename completion only; display rewrite preserves labels/kinds; explicit edit cancels. |
| `rl_completion_rewrite_hook` | `Hooks::rewrite_filename_lookup_word` rewrites dequoted filename word before matching, keeping request/range/quote metadata/typed spelling; `Hooks::rewrite_filename_prefix` is basename-only. | [completion](readline/tests/completion.rs), [pinned rewrite fixture](.github/scripts/readline-completion-rewrite.py) | Before matching; draft edit stops generation/export; `plusdirs` skips when supplementing app matches. |
| `rl_filename_rewrite_hook` | `Hooks::rewrite_filename_entry` rewrites raw directory-entry basenames before hidden checks, prefix matching, spelling; preserves typed line. | [completion](readline/tests/completion.rs), [pinned rewrite-entry fixture](.github/scripts/readline-completion-rewrite-entry.py) | Built-in fallback only; explicit edit cancels. |
| `rl_attempted_completion_function`, `rl_attempted_completion_over`, `rl_completion_entry_function`, `rl_filename_completion_function`, `rl_username_completion_function`, `rl_completion_display_matches_hook` | `Hooks` providers, `CompletionOptions`, display hook, picker; editor owns sorting/quoting/output; display hook replaces text/queues edits. | [completion](readline/tests/completion.rs) | Dequote/rewrite before `complete`/`default_complete`; filter after fallback before sort/dedup; display hook and candidate picker receive the finalized candidates in editor list order; `None` continues, `Some` suppresses fallback; `default`/`dirnames`/`plusdirs`. |
| `rl_completion_matches`, `rl_completion_type`, `rl_completion_invoking_key`, `rl_completion_append_character`, `rl_completion_suppress_append`, `rl_completion_query_items`, `rl_sort_completion_matches`, `rl_ignore_completion_duplicates` | `CompletionResponse::candidates` full list; `CompletionContext::readline.completion_type` and `.invoking_key` expose GNU's numeric operation and retained key; `CompletionContext::completion_type` remains provider mode and `.key` the actual sequence. Complete/retry/show-all use TAB/`?`/`!`/`@`; export uses `$`; menu and old-menu use `%`; menu/export preserve the invoking key while complete and old-menu update it; type-specific Bash wrappers change the operation code without replacing the retained key. `append_character`/`suppress_append`, `nosort`/`preserve_duplicates`, `completion-query-items`. | [completion](readline/tests/completion.rs), [variables](readline/tests/variables.rs) | Completion globals are editor-local and persist across reads; `nosort`/`preserve_duplicates` remain independent; app orders; no sort callback. |
| `rl_ignore_some_completions_function`, `rl_menu_completion_entry_function` | `Hooks::prune_completion_candidates` runs every response (GNU only with filename desire); `Hooks::menu_completion_entry(text, state, editor)` yields `MenuCompletionEntryResult::Entry(bytes)`/`End`/`FilenameEntry(bytes)`/`UseDefault`. After providers, before fallback; saved cycles reuse. | [completion](readline/tests/completion.rs) | Prune gets `&mut Vec<CompletionCandidate>`, `CompletionContext`, `&mut HookEditor`; edit discards; all removed = no match; menu/dynamic-history/`dabbrev` skip. |
| `rl_named_function`, `rl_prep_term_function`, `rl_deprep_term_function` | `HookAccess::invoke_named_command` exact-name built-in with count (`2` like `M-2`; negative reverses; zero prefix); ignores keymap bindings; unknown names (app names, `vi-set-register` with `sushline-vi-registers` off) return false; explicit edit only if line/point/mark changes; no prep hooks. | [hooks](readline/tests/hooks.rs), [bind](readline/tests/bind.rs), [sessions](readline/tests/session.rs) | Command dispatch and in-read hooks; queries via `BindApi::binding_for_key_sequence`. |
| `rl_macro_display_hook` | `Hooks::display_keyboard_macro` optional text; editor owns output. | [hooks](readline/tests/hooks.rs) | When `print-last-kbd-macro` calls `display_keyboard_macro`. |
| `rl_clear_visible_line`, `rl_on_new_line`, `rl_forced_update_display`/`rl_forced_update_display()`, `rl_crlf` | Queued `HookAccess` or immediate `ReadLineSession` controls. GNU p6 pipe probe pins clear/on-new-line/crlf/forced-update differences; Sushline uses CRLF and retains startup render without unconditional idle redraw. | [command keys](readline/tests/command_keys.rs), [sessions](readline/tests/session.rs) | Explicit updates draw at queue position; input/idle/timeout/signal controls yield to confirmation/paging. |
| `rl_set_screen_size`, `rl_get_screen_size`, `rl_resize_terminal` | `Editor::set_screen_size` future reads; `ReadLineSession::set_screen_size` active redraw; `ReadLineSession::resize_terminal` re-query/clear/redraw; `Editor::resize_terminal` returns dimensions; confirmation/paging preserves answer/page; zeros normalize; GNU probe `24x80`, `rl_set_screen_size(9, 17)` reports `9x17`; Sushline records queued resize until next render. | [sessions](readline/tests/session.rs) | Hooks queue `HookAccess::set_screen_size`/read `screen_size`; hosts immediate; `Editor` later reads. |
| `rl_message`, `rl_clear_message`, `rl_save_prompt`, `rl_restore_prompt` | `HookAccess::set_message`/`clear_message` preserve buffer/restore prompt; `HookAccess::message` writes below line and buffers; `SavedPrompt` owned, snapshot at entry, restores only app prompt keeping overlay; GNU probe pins stages; Sushline restores clean prompt. | [sessions](readline/tests/session.rs), [application commands](readline/tests/command_keys.rs) | Sessions/in-read hooks; visible changes redraw on return; restoration follows `set_prompt`. |
| `rl_ding` | `HookAccess::ring_bell`; GNU p6 probe: audible returns 0 in startup/pre-input/command/event hooks with BEL; visible flashes `ESC[?5h`/`ESC[?5l`, no BEL. | [sessions](readline/tests/session.rs), [command keys](readline/tests/command_keys.rs) | In-read and command hooks; routes both styles through editor terminal; bell does not interrupt search/request redisplay; returns no status. |
| `rl_insert_text` | `HookAccess::insert_text` queues bytes at point in call order and returns count; GNU probe: startup/bound-command/empty cases, one undo per call. | [application commands](readline/tests/command_keys.rs), [sessions](readline/tests/session.rs), [hooks](readline/tests/hooks.rs) | Returns count immediately (`text.len()`, `0` empty); applies on return; empty slices queue no undo. |
| `rl_do_undo()` | `HookAccess::undo` queues one undo; GNU probe returns 0 empty stack, 1 after insert in startup/pre-input/command/event contexts. | [sessions](readline/tests/session.rs), [command keys](readline/tests/command_keys.rs) | In-read and command hooks queue undo in order; empty stack rings bell. |
| `rl_add_undo`, `rl_begin_undo_group`, `rl_end_undo_group`, undo inspection | Editor-owned `apply_edit`/`apply_edit_group`; `HookAccess::register_undo_edit`; active sessions; read-only `UndoRecord`; no raw-record mutation. GNU `UNDO_DELETE`/`UNDO_INSERT` cases measure data/results; grouped inserts undo as one change, ungrouped separately. | [command keys](readline/tests/command_keys.rs), [sessions](readline/tests/session.rs), [guarded p6 probe](.github/scripts/readline-undo-records.py) | `HookEditor`, `StartupEditor`, `EventEditor` queue groups in order with single edits and `undo`. |
| `rl_done` (acceptance) | `ReadLineSession::accept_line` accepts current bytes without keymap dispatch or consuming queued input/events; Rust host operation. | [sessions](readline/tests/session.rs) | Idle `EventEditor::accept_line`; command `CommandEditor::accept_line`; host immediate while active. |
| `rl_stuff_char`, `rl_pending_input` | `queue_input` on `Editor` and shared `HookAccess::queue_input` in every hook. | [command keys](readline/tests/command_keys.rs), [sessions](readline/tests/session.rs) | Raw bytes follow buffered input; hosts receive events via `feed`. |
| `rl_read_key` | `CommandEditor::request_key` suspends later operations until `Hooks::on_command_key` gets one raw byte or EOF; continuation, not synchronous read. | [application commands](readline/tests/command_keys.rs) | Command dispatch; `on_command_key` before continuation resumes; hosts via `feed`/`poll`. |
| `rl_set_keyboard_input_timeout` | `HookAccess::set_event_hook_interval` changes current read interval, returns previous value. | [sessions](readline/tests/session.rs), [command keys](readline/tests/command_keys.rs) | `event_hook_interval()`; `None` disables, zero polls without sleeping; `keyseq-timeout` separate. |
| `rl_set_timeout`, `rl_clear_timeout`, `rl_timeout_remaining` | Per-editor persistent timeout, per-read deadlines, `next_timeout`; not global C state. | [sessions](readline/tests/session.rs) | `Editor::set_read_timeout`/`clear_read_timeout`/`read_timeout`; `HookAccess` via `ActiveReadConfiguration`; hosts `ReadLineSession::with_configuration`; reads sample at start unless `ReadOptions::timeout` is set; in-read changes affect later reads; `HookAccess::timeout_remaining`; only `ReadLineSession::set_deadline` changes active host deadline. |
| `rl_num_chars_to_read` | No global: `ReadOptions::with_limit` with `Editor::read_line_with`, `Editor::start_read_line_with`, `SuspendedReadLine::start_nested_read_line_with`; `HookAccess::set_limit`; `ReadLineSession::set_limit`; `ReadLimit::AfterDispatch` (post-dispatch raw bytes), `ReadLimit::PerInputByte` (bytewise default self-inserts), and `ReadLimit::Characters` (line-buffer characters). | [sessions](readline/tests/session.rs), [hooks](readline/tests/hooks.rs) | Startup/idle with host deferral; command/in-read in order; hosts active; char setters same moments. |
| `rl_executing_keyseq` | `ReadLineSnapshot::executing_key_sequence`; `CommandContext.key` includes `b"x"` from default `M-x`. | [sessions](readline/tests/session.rs), [application commands](readline/tests/command_keys.rs) | Command dispatch `CommandContext::key`; hosts/`HookEditor::snapshot`. |
| `rl_reparse_colors` | Reads `LS_COLORS` when building coloring; changes affect next listing; no cache. | [completion](readline/tests/completion.rs) | Environment/user policy via `std::env`, no editor API. |
| `rl_numeric_arg`, `rl_explicit_arg` | Per-command `CommandContext.argument`: `None` without a prefix and `Some(n)` for an explicit numeric argument (for example, `M-x <name>` versus `M-1 M-x <name>`); programmatic/key callbacks get `None`; `ReadLineSnapshot::runtime_flags` reports pending state. | [application commands](readline/tests/command_keys.rs), [sessions](readline/tests/session.rs) | Command dispatch; `ReadLineSnapshot` reports pending flag. |
| `rl_input_available_hook`, `rl_event_hook`, `rl_timeout_event_hook`, `rl_signal_event_hook` | `Hooks` explicit event/deadline callbacks. | [hooks](readline/tests/hooks.rs), [sessions](readline/tests/session.rs), [signals](readline/tests/signals.rs) | Input before each nonempty batch; event on due idle; timeout before fallback/`TimedOut`; signal before handling except `SIGINT`; `EventEditor` acceptance, `HookEditor` non-suspending; no readiness query/veto. |
| `rl_save_state`, `rl_restore_state` | Single-use `SavedReadLineState`; `SuspendedReadLine` owns nested queues/terminal state. | [sessions](readline/tests/session.rs) | Active host sessions; blocking command hooks get no whole-read tokens. |
| `rl_readline_state` | `ReadLineSnapshot::runtime_flags` + active mode/keymap/pending-key views. | [sessions](readline/tests/session.rs) | Hosts: `ReadLineRuntimeFlags`; in-read: `HookEditor::snapshot`; command: `CommandContext`. |

### Read a line and identify the application (§2.1, §2.3)

`Config.application_name` selects the inputrc application identity. `Prompt` and `Editor::read_line` provide
the prompt and blocking read; `Editor::start_read_line` starts the same editor-owned read for a host event
loop, and `ReadlineResult::Line` returns accepted raw bytes. The caller constructs an `Editor` with a
`TerminalIo` backend and a [`HistoryBackend`](history/src/backend.rs) implementation (default
[`History`](history/src/lib.rs)) for live history storage, navigation, and expansion; the chosen backend
participates in editing and nested reads, while custom backend persistence stays host-owned. There are no
process-global streams or editor state; this is the Rust-owned alternative to a C `readline()` call and its
`FILE *` streams. `TerminalIo` abstracts terminal input/output. Public tests:
[session](readline/tests/session.rs), [stream EOF](readline/tests/stream_eof.rs),
[hooks](readline/tests/hooks.rs).

Both startup hooks use `StartupEditor` without terminal or direct editor access; its `snapshot()` lets
`pre_input` inspect the draft left by `pre_prompt`. `Hooks::pre_prompt` can replace the prompt and prepare
the line before Sushline displays either; `Hooks::pre_input` can make the same changes after display. Sushline
batches changes on hook return rather than duplicating startup output. GNU p6 probes ([echo-area C](.github/scripts/readline-echo-area-message.c),
[driver](.github/scripts/readline-echo-area-message.py), [oracle](.github/scripts/install-readline-oracle.sh); [redisplay C](.github/scripts/readline-redisplay-primitives.c),
[driver](.github/scripts/readline-redisplay-primitives.py);
[save/restore C](.github/scripts/readline-save-restore-prompt.c),
[driver](.github/scripts/readline-save-restore-prompt.py)) cover hook-placed echo-area controls under
`TERM=dumb` and `LC_ALL=C`, `rl_redisplay` and redisplay primitives under `TERM=xterm`, and prompt
save/replace stages; Sushline differences are in the crosswalk.

`ReadOptions::already_prompted` with `Editor::read_line_with`,
`Editor::start_read_line_with`, and `SuspendedReadLine::start_nested_read_line_with` provides a Rust-only
already-displayed-prompt mode. The caller prints the nonempty prompt's visible form (for example, `prompt.visible()`) before starting
and supplies the same [`Prompt`](readline/src/prompt.rs); Sushline skips the initial prompt-only render and
retains it for editor-owned redisplay and geometry. Default reads still print the prompt, hooks never write to
the terminal, and `pre_prompt` remains distinct from `pre_input`. `ReadLineSession::set_prompt`
replaces/redraws the prompt during an active event-loop read without consuming input or changing editing
state; transient editor prompts remain visible until dismissed, then redisplay uses the replacement.

`Editor::set_line_highlighter` is an opt-in API: its `Send` callback receives raw line bytes and byte point,
then returns sorted, non-overlapping `HighlightSpan` ranges with ANSI SGR styles. Valid UTF-8 scalar
boundaries stay whole; invalid bytes remain individually addressable. It may run repeatedly during redraw and
must not write to the terminal. Invalid span sets are ignored; no callback or spans leaves default output
unchanged. Sushline emits styles itself, preserving ownership of terminal writes and cursor geometry;
applications provide syntax policy without a shell parser. Public tests: [hooks](readline/tests/hooks.rs),
[session](readline/tests/session.rs).

`Editor::set_line_hinter` optionally supplies a `LineHint`: raw suffix bytes and one ANSI SGR style. The
`Send + 'static` callback receives raw edit line, byte point, and a read-only reference to the concrete
history backend; it may run repeatedly during redraw and must not write to the terminal. In wrapped and
horizontal display, Sushline draws the suffix after the line without changing buffer, point, mark, undo, or
history; on submission it removes the preview from the final displayed line. Hidden search and named-command
lines do not show or offer a hint. Returning `None`, empty suffix, or invalid SGR leaves the line unadorned;
`Editor::clear_line_hinter` disables the callback. A command can queue `CommandEditor::accept_line_hint` to
append the last drawn suffix as one undoable edit only if line bytes and point still match at execution; it
does not submit the line and has no default binding.

The `erase-empty-line` boolean variable corresponds to GNU Readline 8.3's C-level `rl_erase_empty_line`
policy and defaults to `off`. Set it through `Editor::variables_mut`; it is not an inputrc variable, so
inputrc diagnoses attempts, and `bind -v`/`bind -V` omit it like GNU Readline. When enabled, normal
empty-line `accept-line` erases the visible rendered prompt and display, leaving the cursor at the first
visible row rather than advancing below it. If the display is taller than the terminal, offscreen scrollback
rows remain and erase does not scroll further; returned bytes and empty-line history policy are unchanged. It
does not apply to EOF, other acceptance commands, custom `CommandOperation::AcceptLine`, or nonempty lines.
Public tests: [session](readline/tests/session.rs).

### Variables and active-read state (§2.3)

`Config`, `Variables`, `Editor::variables`, `Editor::variables_mut`, inputrc, and `BindApi` configure
each editor. `ReadLineSession::snapshot` exposes raw line bytes, byte point, mark, effective Emacs-or-vi mode,
and active `KeyMapName` (including vi insert/command and custom-map transitions), plus `pending_key_sequence`
(raw prefix/incomplete character bytes, else empty) and `executing_key_sequence` (most recent dispatch bytes,
empty before first); neither decodes UTF-8 or includes synthetic Meta lookup bytes. Macro expansion/replay
updates the last dispatch; keymap changes do not clear it. `runtime_flags` gives typed counterparts for GNU
`rl_readline_state` application states: pending numeric argument, active macro definition, overwrite mode,
pending vi motion/character-search arguments, incremental/non-incremental search, and completion
confirmation/pager prompt. `editing_mode`, `keymap`, and key-sequence fields cover mode/pending-key states.

`ReadLineSession::apply_edit`/`apply_edit_group` apply [`Edit`](readline/src/hooks.rs) values. Sessions and
startup, input, idle, timeout, signal, interactive completion, and command hooks skip edits with all fields
absent, including groups; an explicit value, even `mark: Some(None)` to clear mark, counts as an edit.
`CommandContext` gives commands the same read-only state. Mode is separate from active keymap. Public tests:
[variables](readline/tests/variables.rs), [inputrc and binding](readline/tests/bind.rs),
[session](readline/tests/session.rs), [editing](readline/tests/editing.rs).

`Variables` exposes per-editor values; unknown inputrc names and invalid GNU-validated values are diagnosed.
The guarded p6 [bind oracle](readline/tests/bind_golden.rs) compares default `bind -v`/`bind -V` output
except two active-region color lines, and separate comparisons under the inherited `TERM` check those
variables in reusable/descriptive output and terminal-dependent defaults without a fixed line count. These
establish reported names/defaults; setting behaviors have their own tests. `sushline-vi-registers` is an
opt-in extension. `Editor::variables` exposes configured values, not a numeric `rl_readline_state` bitmask;
terminal, signal-handler, and dispatch bookkeeping stays editor-owned. `Editor::queue_input(&[u8])` appends
raw bytes between reads; a later read consumes them after buffered input before requesting terminal input,
with no terminal I/O; empty slices do nothing. It is per-editor, not a direct `rl_pending_input` equivalent.

GNU p6 queue-order probes ([C](.github/scripts/readline-pre-input-hook.c),
[driver](.github/scripts/readline-pre-input-hook.py),
[pinned build](.github/scripts/install-readline-oracle.sh)) queue bytes before the read and in
startup/pre-input/idle hooks: pre-input still sees an empty line, and queued bytes read in hook-return order.
Sushline dispatches queued bytes after both startup hooks or after the idle hook returns; completion dialogs
may consume answers first, and idle acceptance takes precedence over remaining replay.

`ReadOptions` carries per-read options and `ReadLimit` names the cutoff models; `Terminal` is the built-in backend type with
`TerminalIo::set_catch_signals`/`TerminalIo::set_catch_sigwinch` policy. Shared names include
`HookAccess::set_redisplay_callback`, `HookAccess::screen_size`, `HookAccess::save_prompt`,
`resize_terminal`, `input_available_hook`, `invoke_named_command`, `timeout_event_hook`,
`signal_event_hook`, and `ReadOptions::with_limit(ReadLimit::Characters(..))` with
`Editor::read_line_with` and `Editor::start_read_line_with`. No
process-global `rl_num_chars_to_read` exists: `Editor::read_line_with`,
`Editor::start_read_line_with`, and `SuspendedReadLine::start_nested_read_line_with` with
`ReadOptions::with_limit(ReadLimit::AfterDispatch(..))`
use a one-shot threshold after complete key dispatch over raw line-buffer bytes (a multibyte self-insert or
other command may pass); `ReadLimit::PerInputByte` checks default self-inserts at raw byte boundaries. GNU's
partial-scalar outcome is a recorded GNU fragility; at limit 2, GNU ignored non-inserting `C-a` and accepted
`6162`. Mid-read cutoffs use ordered `HookAccess::set_limit` and host
`ReadLineSession::set_limit`: a lowered limit is seen before new host input unless a
continuation awaits a requested key or paged completion, when host updates defer acceptance until it and
queued operations finish. The pinned cutoff-change probe ([C](.github/scripts/readline-num-chars-to-read-change.c),
[driver](.github/scripts/readline-num-chars-to-read-change.py),
[pinned build](.github/scripts/install-readline-oracle.sh)) changes cutoff 2→4 from a bound command and
accepts `abcd`; post-cutoff bytes stay queued. Byte limits count line-buffer bytes, not characters/columns, and
claim no symbol-for-symbol C parity; `ReadLimit::Characters` and `set_limit(Some(ReadLimit::Characters(..)))` follow GNU's
documented character unit (crosswalk details). The Bash 5.3.0 oracle ([driver](.github/scripts/bash-read-char-counts.py), [pinned build](.github/workflows/ci.yml), SHA-256
`0d5cd86965f869a26cf64f4b71be7b96f90a3ba8b3d74e27e8e9d9d5550f31ba`) under `LC_ALL=C.UTF-8`, `TERM=xterm`,
`INPUTRC=/dev/null` makes `read -e -n 2`/`read -e -N 2` return `e381` (first scalar of `e38182`) from `あ`;
without `-e` (`-n 2`/`-N 2`) they wait for `い` and return `e38182e38184`; all wait after `a` and return
`6162` after `b`. Public tests: [session](readline/tests/session.rs); observations:
[oracle fixture](.github/scripts/readline-num-chars-to-read.py),
[cutoff-change fixture](.github/scripts/readline-num-chars-to-read-change.py).

`ReadLineSession::set_deadline` sets an absolute host deadline; `ReadOptions::timeout` (with
`Editor::read_line_with`, `Editor::start_read_line_with`, or `SuspendedReadLine::start_nested_read_line_with`) uses a
per-read relative duration starting before startup hooks and prompt rendering. `Editor::set_read_timeout`
stores a persistent budget, `Editor::clear_read_timeout` clears it, and `Editor::read_timeout` reports it;
`ActiveReadConfiguration`, `CommandEditor`, and `HookEditor` (hence `StartupEditor`/`EventEditor`) expose
it, and `ReadLineSession::with_configuration` changes it without touching the active deadline. Blocking
`Editor::read_line` and host `Editor::start_read_line` (including nested reads) sample at start; explicit
`ReadOptions::timeout` wins for its read without changing the setting; default none. GNU p6 matches: changes
from bound commands or in-read hooks affect later reads only; nested reads sample fresh; suspended outer
deadlines elapse; ready input fires `rl_timeout_event_hook`, returns NULL with empty draft and leaves input
for the next read, while source input accepts without notification. The blocking
[regression test](readline/src/editor/tests/signals.rs) uses a controlled clock. Leading `Editor::queue_input`
bytes and startup-hook input get that exception, not buffered remainders, deferred events, pending replay, or
input queued during dispatch. Both timeout paths return `ReadlineResult::TimedOut` without accepting/adding
history, finalize display below the prompt, and restore terminal state. Host sessions preserve a non-advisory
event on the expiration call; blocking reads queue one after deadline for the next read. Per-read APIs expose
no global C timeout state; the persistent editor setting is its Rust counterpart. Probes:
[timeout change](.github/scripts/readline-timeout-change.py),
[startup budget C](.github/scripts/readline-timeout-startup-budget.c),
[driver](.github/scripts/readline-timeout-startup-budget.py),
[pinned build](.github/scripts/install-readline-oracle.sh).

`ReadLineSession::suspend` consumes an active session, returns `SuspendedReadLine`, and restores the
terminal. The host may run an application terminal action, then `resume` to redraw and continue outer line,
point, mark, keymap/mode, and history cursor; the library spawns/parses nothing. Finish or drop a second
`ReadLineSession` on the same editor before resuming. Suspension finalizes the current display; dropping a
pending nested session finalizes its display before the outer prompt redraws, while a completed nested read
adds no row. Pending completion confirmation/pager stays unadvanced and redraws on resume. Pending input,
macro replay, and events are isolated during the nested read and restored ahead of its leftovers; history uses
the same editor/auto-add policy. Deadlines stay absolute. Dropping the token cancels the outer read and
restores queued input. `SavedReadLineState` is the separate checkpoint; this token owns nested queues,
deadlines, cleanup, and display geometry. Tests: [session](readline/tests/session.rs),
[history](readline/tests/history.rs).

`ReadLineSession::save_state`/`restore_state` use `SavedReadLineState`: opaque, single-use, non- `Clone`,
bound to one editor and read generation (including suspension); mismatch/ended session fails before mutation.
Restore replaces saved editor state, keymap/mode, and history cursor, adjusting saved indexes if older entries
were removed; syncs persistent memories, clears the old frame using rendered geometry, and redraws
editor-owned output with cleanup on I/O failure. It leaves input/event/macro queues, deadlines, terminal
modes, and screen geometry to `SuspendedReadLine`, so `save` → `suspend` → nested read → `resume` → `restore`
preserves suspension input/event order while restoring the outer line.

### Application commands, bindings, and keymaps (§2.2; §2.4.1–2.4.4)

`BindApi::bind_application_command` binds an application command name; `Hooks::on_command` receives it and a
read-only `CommandContext` (invocation key/keymap) plus a `CommandEditor` to queue edits, `message`,
`ring_bell`, `list_completions`, `accept_line`, `invoke_application_command`, `queue_input`, or
`request_key`. Operations apply in order and stop at acceptance, including nested commands.
`HookAccess::queue_input` appends nonempty bytes to the same per-editor queue as `Editor::queue_input`; they
process after buffered bytes (including the rest of the current batch) and before more terminal input;
acceptance leaves the rest for the next read. Invocation precedes later operations. A key request suspends
later operations until `Hooks::on_command_key` gets one raw byte or EOF and its operations run. Listing uses
current completion hooks and default/custom display; a pager suspends later operations until dismissed,
without confirmation. `CommandEditor::invoke_application_command` and key callbacks see current state with no
numeric argument and empty invocation key. `execute-named-command` keeps explicit prefixes (`M-x <name>`
`None`, `M-1 M-x <name>` `Some(1)`); default `M-x` reports final byte `x` (120) not `ESC x`, so
`CommandContext.key` is `b"x"`, distinct from nested invocations and extra-key callbacks. EOF answers only
the request. `Editor::read_line` uses its normal driver; `ReadLineSession` reports
`pending_command_key_request` and takes input via `feed`; later bytes remain for normal dispatch including
macro replay. See [application-key tests](readline/tests/command_keys.rs).

Text edits are undoable but do not populate the kill ring. Application commands are Rust hooks, not C
function pointers, and do not access terminal or editor directly; `request_key` is a continuation, not a
synchronous `rl_read_key` call. `HookAccess::ring_bell` queues a bell through the editor-owned output path
following effective `bell-style` and `prefer-visible-bell` policy. `CommandEditor::list_completions` runs the
completion pipeline in operation order; completion hooks receive the originating invocation key. Without
a configured picker it does not edit line or point. Listing uses the configured pager but skips large-set
confirmation. For blocking commands,
`HookAccess::set_message`/`clear_message` queue a transient prompt-display message and removal; host-driven
sessions expose them immediately. Sessions, command hooks, and in-read hooks share an owned `SavedPrompt`
rather than a process-global prompt stack; the transient message occupies the prompt display area and
preserves the edit buffer. GNU p6 echo-area probes pin message and redisplay behavior; screen models render
active multi-line and wrapped messages with the same rows and cursor as Sushline, while p6 clear plus forced
redraw duplicates rows and Sushline restores a clean prompt. Active history-search feedback takes display
precedence while the message remains stored and reappears when search ends; restoring the prompt leaves the
message visible until cleared. `HookAccess::message` and `ReadLineSession::write_message` remain permanent
text posts below the line.

`Editor::create_keymap`/`Editor::copy_keymap` register editor-local maps identified by `KeyMapName::Custom`. `Editor::bind_api_for_keymap` configures/inspects without selecting; `Editor::select_keymap` sets the start
map for later reads. Copies preserve source mode and explicit binds/unbinds. Vi transitions use built-in
insert/command maps within a read without replacing the selected default. `Editor::remove_keymap` releases
bindings/name; removing a selected default or retained runtime map switches to its built-in base;
built-in/unknown maps are rejected. Maps/selections are per-editor, not serialized; a Rust capability, not GNU
parity. `KeyMapName::parse`, inputrc, and `bind -m` select built-in maps only. `CommandContext` exposes
invocation key, effective Emacs-or-vi mode, and active keymap; `ReadLineSnapshot` reports last binding and
current map independently ([active-read state](#variables-and-active-read-state-23)).
`BindApi::binding_for_key_sequence` returns the typed target for a raw sequence; `key_sequences_for_function`
returns sorted raw sequences for a named function in the selected map; both work with built-in/custom maps,
while formatted `print` remains for diagnostics/inputrc. `BindQuery::ListFunctionNames` reports GNU Readline
8.3-p6 `bind -l` names; the guarded p6 [bind oracle](readline/tests/bind_golden.rs) compares the complete
list. Public tests: [binding](readline/tests/bind.rs), [custom keymaps](readline/tests/custom_keymaps.rs),
[application commands](readline/tests/editing.rs), [hooks](readline/tests/hooks.rs).

### Application behavior and status output (§2.2; §2.4.10–2.4.11)

`Hooks::expand_history` uses built-in history expansion by default; `Hooks::expand_aliases`,
`Hooks::expand_line`, `Hooks::edit_and_execute`, and `Hooks::spell_correct` let the embedder supply shell
behavior. `Hooks::shell_word_spans` and `Hooks::shell_words` supply shell-aware boundaries/words.
`Hooks::version`, `Hooks::tty_status`, and `Hooks::display_keyboard_macro` supply version/status or custom
macro-display text. These hooks plus `Hooks::check_signals` receive `&mut HookEditor` after context/line/byte
arguments; an explicit draft edit cancels the returned effect, while a `check_signals` signal is still handled
after queued edits replay. History reaches `expand_history` via `HookAccess::history` and
`ActiveReadConfiguration::history`, not a context field; `HistoryExpansionContext` no longer carries one. The
editor owns output/redisplay; `Hooks::version` is not a library-version query. Sushline provides editing
mechanics and a history-expansion default, not a shell runtime; the embedder supplies shell behavior/status
policy. Tests: [hooks](readline/tests/hooks.rs), [history](readline/tests/history.rs),
[editing](readline/tests/editing.rs), [completion](readline/tests/completion.rs).

### Editing, undo, redisplay, and output (§2.4.5–2.4.7)

The editor owns the active line buffer, undo stack, and redisplay. Commands queue `insert_text`,
`apply_edit`, `apply_edit_group`, or `undo` through `CommandEditor`; hosts apply edits/groups between input
events through `ReadLineSession`. A group applies edits in order as one operation; one built-in undo reverses
its net text change without undoing neighbors. Point/mark-only changes or groups with no net text change add
no undo record. Host edits redraw synchronously without reading input or running hooks; they cancel stale
partial commands, searches, completion state, and key deadlines, clear vi replace-backspace history without
leaving replace mode, and rebase buffered bracketed paste at the edited point.

`CommandContext::undo_list` and `ReadLineSnapshot::undo_list` borrow committed `UndoRecord` s, oldest first
with the next to undo last. Each has a raw-byte start offset, bytes restored/removed, and optional restored
point; pending coalesced edits may be absent. GNU Readline 8.3-p6's pinned header defines four `undo_code`
kinds (`UNDO_DELETE`, `UNDO_INSERT`, `UNDO_BEGIN`, `UNDO_END`) and `rl_add_undo` with offsets/text; it
exposes no `UNDO_CODE` callback variant. A guarded p6 probe registers `DELETE` for `X` at `[1, 2)` on `ab`;
`rl_do_undo` inserts saved text, producing `aXb` at point 2; `INSERT` at `[1, 2)` on `aXb` undoes to `ab` at
point 1; both record lists end empty. These establish record data and edit results, not a need for public
raw-record mutation. Sushline keeps undo editor-owned; commands produce undoable changes via `insert_text`,
`apply_edit`, `apply_edit_group`. A validated application inverse edit (`register_undo_edit` queued on
`CommandEditor`/`StartupEditor`/`EventEditor` or validated immediately on `ReadLineSession`) adds one
undo boundary without changing line or point at registration or exposing the stack. Undo uses effective mode
and configured bell policy. Grouped edits on recalled history retain their undo boundary when recalled again,
with normal vi point clamping. Live edits undo by range, even when an application inverse changed
bytes inside an earlier edit. For records loaded from a history backend, if the span is out of bounds
or no longer matches the bytes it would remove, the editor rejects that undo and discards the remaining chain. See [application-command](readline/tests/command_keys.rs),
[session](readline/tests/session.rs) tests.

`Hooks::display_completion_matches` can replace built-in match-list confirmation, layout, and pagination (`None` keeps defaults). `HookAccess::message` and `ReadLineSession::write_message` post UTF-8 text below the
rendered line and redraw without advancing input (session appends CRLF). `HookAccess::set_message`/
`clear_message` and matching session methods control a temporary message in place of the prompt; saved prompt
tokens are owned values restoring only the application prompt. Public tests:
[editing](readline/tests/editing.rs), [session](readline/tests/session.rs),
[completion](readline/tests/completion.rs), [hooks](readline/tests/hooks.rs).

`HookAccess::clear_visible_line`, `HookAccess::on_new_line`, `HookAccess::force_display_update`, and
`HookAccess::crlf` queue those operations in every hook per the map above. Equivalent `ReadLineSession`
methods apply immediately between host events, so the host can clear the edit display, write to the same
terminal, reset geometry, and redraw without an intervening editor render. Active resize, forced redraw, or
state restore redraws completion confirmation or the current completion page and pager prompt without
advancing the pager. These preserve the buffer: clear-and-redraw uses the configured backend, while `crlf`
emits CRLF and starts a new display frame; normal post-command redisplay may follow a queued update.
`HookAccess::message`/`ReadLineSession::write_message` remain the editor-owned path below the line; command
hooks receive no raw terminal writer. Public tests: [command keys](readline/tests/command_keys.rs),
[session](readline/tests/session.rs).

### Input events, terminal management, and signals (§2.4.8–2.4.12; §2.5)

`Editor::read_line` drives `TerminalIo::read_event`; `ReadLineSession` consumes host `TerminalEvent` s via
`feed` and advances via `poll`, with host-owned wakeups/timers. `TerminalIo` is replaceable; `TerminalEvent`, `SigintPolicy`, and `Hooks::check_signals` model events/signal policy. Literal TABs use
`TerminalIo::tab_stop_interval` (default 8-column stops, clamped right; backends may override). Literal CR
resets redisplay column per terminal output without changing logical `Prompt::width()`, so irregular tabs
should be expanded; search prompts keep separate rules. Public tests: [session](readline/tests/session.rs),
[signals](readline/tests/signals.rs); [`TerminalIo`](readline/src/terminal.rs),
[README host-driven session](README.md#host-driven-line-sessions).

GNU `rl_input_available_hook` (`readline.h`) is a readiness query, not a call-count contract;
[GNU probes](.github/workflows/ci.yml) return polling results including a pre-input hook.
`Hooks::input_available_hook` receives `&mut HookEditor` immediately before each nonempty
`TerminalEvent::Bytes` batch (queued, host-fed, or tail input); empty events, timeouts, wakeups, and macro
replay skip it. It inspects the snapshot, configures dispatch, and queues edits before the first byte, but
cannot consume/replace input, report readiness, do terminal I/O, request acceptance, or pause for completion.
Exact cutoff queues in order; edits reaching it leave unused bytes for the next read, respecting suspended
continuations. `queue_input` follows buffered bytes without extending startup deadline exceptions.

`Hooks::event_hook` is the Rust counterpart to `rl_event_hook`, not a timing guarantee; it runs
synchronously when idle and due after queued input, signals, and deadlines. `EventEditor` queues input/edits,
replaces prompt, sets/clears message, sets exact cutoff, configures bindings/variables, selects dispatch map,
and requests acceptance. GNU p6 probes ([C](.github/scripts/readline-pre-input-hook.c),
[driver](.github/scripts/readline-pre-input-hook.py)) cover idle display and `rl_done`;
[Rust tests](readline/tests/session.rs) check outcomes, not bytes/callback counts. Rust replaces line bytes
via `apply_edit`. `rl_set_keyboard_input_timeout` maps to `set_event_hook_interval` on `HookEditor`/
`CommandEditor`, returning previous `Option<Duration>` not microseconds; commands/extra-key continuations
share it. The [clock test](readline/src/editor/tests/signals.rs) models 20 ms → zero → 30 ms idle changes
(zero checks ready input without sleeping); Rust keeps it per read. `Hooks::event_hook_interval` supplies the
initial value after startup unless overridden; `None` is default (no ticks). Blocking reads wake for it even
without a deadline; sessions schedule `poll` via `next_timeout`. No hook runs while suspended; ticks coalesce
and the interval restarts on return. `ReadLineSession::feed`/`poll` replace the C callback interface; no
separate `rl_callback_sigcleanup`.

`Hooks::timeout_event_hook(TimeoutEvent::ReadDeadline, editor)` runs before final display cleanup. The GNU p6
probe ([C](.github/scripts/readline-timeout-hook-draft.c),
[driver](.github/scripts/readline-timeout-hook-draft.py),
[pinned build](.github/scripts/install-readline-oracle.sh)) shows expiry with `draft` at point 4;
`rl_insert_text("!")` leaves `draf!t` at point 5, `readline` returns NULL, and the next read starts empty.
Sushline queues that edit on `&mut HookEditor`, redraws on return, retains hook-entry `snapshot()`, and
still returns `TimedOut`. It also calls the hook for `TimeoutEvent::KeySequence` with pending prefix before
fallback; this Rust extension never fires alongside `ReadDeadline`. `next_timeout` returns zero for pending
macro/input/events, else nearest deadline/idle wait; idle/signal waits are not timeout notifications, and
terminal timeout events are advisory until an editor deadline is due.

`Hooks::signal_event_hook` parallels `rl_signal_event_hook`. `rl_catch_signals`/`rl_catch_sigwinch` map to
`TerminalIo::set_catch_signals`/`TerminalIo::set_catch_sigwinch` (both default on); interrupt display maps
to `rl_echo_signal_char` under `echo-control-characters`. It runs before handling `TerminalEvent::Signal` and
`Hooks::check_signals` results, except `SIGINT` follows the interrupt path without it. Unix caught `SIGWINCH`
becomes `TerminalEvent::SignalResize` after chaining the saved action; handling invokes the hook once before
applying dimensions. A direct-library probe recorded one hook call per controlled signal; saved action chains
once with explicit mask, `SIG_IGN` preserved, resize not re-raised. A bounded PTY probe saw one `SIGINT` (2),
zero hook calls over five idle ticks; after `rl_done`, `readline()` returned a non-null empty line; that setup only.
The built-in Unix terminal retains its process-wide lease through pending and in-flight signal delivery, so
another terminal cannot drain its wake channel or replace saved dispositions before the event is acknowledged
or cleanup re-delivers it. A pending `SIGWINCH` resize stays with the terminal that caught it across mode
restoration. Ordinary `TerminalEvent::Resize` (including Windows console buffer notifications) never invokes
signal hooks. Sushline passes `&mut HookEditor` after the signal
number and replays queued changes synchronously before handling, even on replay failure.

Interrupt display follows `echo-control-characters` (default `on`): visible `^C` only when `on`;
cleanup/prompt restoration/newline unchanged. Quoted controls stay caret-visible. The paired PTY oracle guards
`on`/`off` with accepted `ok`.

`TerminalIo::size` reports geometry; `Resize` carries ordinary sizes; `SignalResize` carries caught-
`SIGWINCH` sizes. `Editor::set_screen_size` overrides future reads, completion lists, and already-prompted
handoffs; `ReadLineSession::set_screen_size` resizes/redraws active reads; `ReadLineSession::resize_terminal`
re-queries, clears override, redraws. During confirmation/paging either active API redraws the prompt without
consuming answer/resetting page; paired [session](readline/tests/session.rs) regressions cover both modes.
Backend resizes replace override. Methods control layout, not physical dimensions; zero rows/columns normalize
independently. `Editor::resize_terminal` clears override and returns usable dimensions. Editor owns redisplay;
backends own raw-mode setup/cleanup; no public `prep_terminal`/`deprep_terminal`. Custom `TerminalIo`
supplies behavior without exposing writes to hooks. A session is not a `Future`: host schedules
polling/input; I/O error ends with cleanup. Windows has native checks.

### Completion customization (§2.6)

Exact hook/context spellings include `CompletionContext::completion_type`, `CompletionContext::key`,
`CompletionContext::found_quote`, `CompletionOptions::append_character`, `CompletionOptions::nosort`,
`CompletionOptions::preserve_duplicates`, `completion_special_prefixes`, `completion_word_break_is_quoted`,
`quote_completion`, `rewrite_completion_word`, `display_completion_matches`, and `spell-correct-word`.

`Hooks::complete`/`default_complete` use `CompletionRequest`, `CompletionResponse`, `CompletionOptions`
and receive `&mut HookEditor` after the request; operations replay on return, including `bashdefault`. An
explicit edit (even moving point) clears retry/menu state and stops fallback, filtering, insertion, listing,
and export; feedback/configuration do not consume the request. Options cover quoting (`filenames`,
`fullquote`, `noquote`), append/suppress including `suppress_quote` (false default), replacement/filter
affixes, fallback controls, `nosort`, `action` (`CompletionAction::Replace`/
`CompletionAction::DisplayOnly`), and `preserve_duplicates` (false default removes duplicates). Raw-byte
response `common_prefix` applies only when candidates exist and all replacements share it, for insertion/list
decoration/abbreviation/brace/export; invalid overrides fall back, and `Some(empty)` suppresses common-prefix
insertion. Public tests: [completion](readline/tests/completion.rs), [hooks](readline/tests/hooks.rs),
[session](readline/tests/session.rs).

`Hooks::command_names`, `Hooks::user_names`, `Hooks::host_names`, and `Hooks::variable_names` supply
sources and receive `&mut HookEditor<'_>` last; an explicit edit cancels completion.
`Hooks::named_command_names` supplies `execute-named-command` names with `&mut HookEditor<'_>`; an explicit
edit cancels prompt completion/resolution. `Hooks::dequote_completion_word` receives the Bash-dequoted
`CompletionContext` with `CompletionWordScope::Application` once per new regular completion. Filename fallback
reuses it only if full pre-hook filename and application contexts equal (including `word` bytes; equal
`word_start`/`word_end` offsets insufficient); otherwise it calls with `CompletionWordScope::Filename`
(Windows dequoting can keep a backslash Bash removes, e.g. `dir\mat` vs `dirmat`, so equal-offset contexts
can get `Application` then `Filename`). `None` keeps the Bash-dequoted/platform-native word; filename results
cache per request including `plusdirs`. `Hooks::rewrite_completion_word` gets `&mut HookEditor` after the
context; an explicit edit cancels lookup before providers; its return changes only the word seen by
`Hooks::complete`, `Hooks::default_complete`, and `Hooks::filter_completion_candidates`, not filename
lookup. Neither substitution changes raw line, offsets, key, completion type, quote metadata, or
`Hooks::quote_completion` 's context; the editor controls replacement/quoting. Saved menu cycling and
raw-prefix dynamic-history completion bypass both.

Filtering runs after fallback/option rewriting and before sorting/dedup/display/insertion, also filtering
built-in filename, dynamic-history, and `dabbrev-expand` matches. It receives `&mut HookEditor` after the
vector; explicit edit discards; feedback/config preserve processing. `nosort` preserves post-filter order;
`preserve_duplicates` keeps duplicates; defaults sort/deduplicate. `Hooks::select_completion_candidate`
selects one finalized index with `CompletionPickerContext` (candidates, raw line, byte point, matched word,
requested type) before common-prefix mutation for multi-candidate regular completion and before listing for
`Possible*`/`GlobListExpansions` and list-completions, using original edit state. Queued `&mut HookEditor`
operations replay before validation; feedback/config allow selection; any edit clears retry/menu state and
skips selection/default insertion/listing; `None` keeps normal behavior including
`Hooks::display_completion_matches` override. `Some` inserts through normal insertion/quoting by cloning the
response with only that candidate, preserving options/filename metadata so `Hooks::quote_completion`/filename
quoting run; list types map to normal insertion types. Picker skips `DisplayOnly`/menu cycling; out-of-range
rings and falls back. Other hooks quote via `Hooks::quote_completion`, expand globs via `Hooks::glob_expand`
(`&mut HookEditor` after pattern; explicit edit cancels), and replace lists via
`Hooks::display_completion_matches` (no candidate modification/replacement selection). Explicit edits
invalidate pending menu insertion and saved completion state. The GNU Readline 8.3-p6 probe ([C](.github/scripts/readline-completion-display-matches.c),
[driver](.github/scripts/readline-completion-display-matches.py),
[installer](.github/scripts/install-readline-oracle.sh)) records display-hook input for an
out-of-order/duplicate generator and checks accepted input unchanged; no sorting/dedup claim.

Built-in filename rewrites are independent/opt-in and return `None` to keep input; application candidates
bypass them, built-in fallback uses them:

- `Hooks::rewrite_filename_lookup_word` gets the platform-dequoted word or `Hooks::dequote_completion_word`
bytes, selected delimiter (`None` unquoted), and `&mut HookEditor`; after `glob_expand` declines a
non-pattern it gets the original word with no delimiter or filename-scope dequoter. Return changes lookup
only.
- `Hooks::rewrite_filename_directory` gets the directory after lookup-word rewriting, tilde handling,
and splitting; lookup-only counterpart to `rl_directory_rewrite_hook`.
- `Hooks::rewrite_filename_display_directory` gets the dequoted display prefix after tilde/splitting; returned
prefix is verbatim (including separators) for replacement/export, keeping labels/kinds even for missing paths;
stat-path sees that spelling and overrides classification only. Covers GNU `rl_directory_completion_hook`
display role, not lookup.
- `Hooks::rewrite_filename_prefix` gets the resulting basename prefix; narrow
counterpart to `rl_completion_rewrite_hook`.
- `Hooks::rewrite_filename_entry` gets raw basenames (including
`.`/`..`) before hidden filtering/prefix matching; returned spelling drives comparison, display, export,
insertion. Rewritten basenames classify from visible spelling by default for directory insertion, listing
slashes, and `visible-stats`; unrewritten keep cached kind; `rewrite_filename_stat_path` overrides either.
[Pinned Readline 8.3 fixture](.github/scripts/readline-completion-rewrite.py) covers non-UTF-8 and
hidden-to-visible names; [pinned 8.3-p6 entry fixture](.github/scripts/readline-completion-rewrite-entry.py)
pins missing alias (`real-dir` to `alias-dir`): no insertion/export/listing slash.

Candidate kinds classify application rows without paths/stat metadata or changing built-in lookup.
`Hooks::completion_quote_state` supplies raw-byte quoted ranges and parser `quote_character`/`found_quote`
metadata for a line/point; valid ranges are sorted, nonempty, non-overlapping half-open byte offsets, empty
marks none, invalid state is ignored in full. State appears in `CompletionContext::quoted_ranges`, metadata
in context, and `quote_character` reaches `Hooks::quote_completion`. State is not a parser; the embedder
supplies syntax.

Word selection uses raw bytes. `Hooks::completion_word_breaks` defaults to space/tab/newline.
`Hooks::completion_quote_characters` replaces default apostrophe/double-quote delimiters for boundaries only
(empty disables). With no valid quote state, `Hooks::completion_word_break_is_quoted` can suppress a
configured break at a raw position; valid `completion_quote_state` replaces its answers for ordinary
completion breaks while delimiter scan/backslash rules stay active. `completion_quote_characters` configures
delimiters; the callback stays active for dynamic-history, spell-correction, and editing paths.
`Hooks::completion_special_prefixes` defaults none and includes only the immediately preceding splitting byte
if in both sets; replacement includes it and the callback word retains it. These apply to Windows-native
bounds without changing native separators; editing/shell-word boundaries are independent.

`CompletionContext::quote_character`/`found_quote` come from the built-in parser unless a valid quote state
supplies them; state does not dequote. `Hooks::dequote_completion_word` is the whole-word mechanism and can
use quoted ranges/metadata. No shell parser or general per-byte dequoting transform; GNU Bash 5.3 fixtures
validate built-in rules only. `Hooks::filename_quote_characters` adds bytes to shell backslash escapes for the
unquoted filename fallback (`None` adds none), only for filename candidates with quoting enabled;
quoted/single-quoted line-feed spellings stay unchanged; `Hooks::quote_completion` can override.

### History-interface crosswalk

Reference: [GNU History 8.3 manual](https://tiswww.case.edu/php/chet/readline/history.html). This map groups
the main `history.h` functions by application task; it is not symbol-for-symbol. A `History` value replaces
GNU's process-global list, entries are borrowed from it, and the Rust API preserves bytes rather than C
strings.

Exact Rust spellings include `History::load_file`, `History::event_base()`, `HistoryBackend::event_base()`, `HistoryBackend::get_event_entry`, `History::multiline_entries`, `History::set_multiline_entries`,
`History::write_timestamps`, `History::set_write_timestamps`, `History::comment_char`,
`History::set_comment_char`, `History::file_version()`, `HistoryReadOptions::multiline`,
`gnu_timestamp_seconds(comment_char)`, and `timestamp_seconds` (default `#` marker); `NoFile` is the home-unset policy variant,
`Option` and `Some(true)`/`Some(false)` describe option values, and GNU `HISTORY_STATE` has no entry array.
`HistoryAppendOptions::sync_data` requests `File::sync_data()`.

Probe settings and calls referenced by rows include `bell-style audible`, `bell-style visible`,
`mark-directories on`, `visible-stats off`, `configure-accepted-v1 --with-shared-termcap-library`,
`rl_redisplay`, `rl_forced_update_display`/`rl_forced_update_display()`, `rl_set_timeout(1, 0)`, and
`rl_signal_event_hook(SIGWINCH)`.

| GNU History need | Rust outcome | Public evidence | Difference |
| --- | --- | --- | --- |
| `using_history`, `history_get_history_state`, `history_set_history_state`, `history_base`, `history_length`, `history_offset` | One `History` owns list/cursor: `reset_cursor`, `History::new`, `state`, `set_state`, `where_history`, `len`; `HistoryState` offset/length/size/stifled; `cursor_state`/`restore_cursor_state` save navigation+draft. | [state tests](history/tests/history/state.rs), [event numbers](history/tests/history/expansion.rs), [state](history/src/lib.rs) | No GNU globals; `history_base` via `History::event_base`/`HistoryBackend::event_base`; zero-based. `HistoryState` has no entry array, cannot replace/transfer list. |
| `add_history`, `add_history_time`, `remove_history`, `replace_history_entry`, `clear_history` | `push`/`push_bytes`, `add_time`/`add_time_bytes`, `remove`, `replace`/`replace_bytes`, `clear`. | [history](history/tests/history.rs), [entries](history/src/lib.rs) | Empty lines added like GNU; byte variants preserve invalid UTF-8. `replace` takes UTF-8, `replace_bytes` raw bytes, both return previous owned `HistoryEntry`; invalid-UTF-8 case keeps `78 ff 79`; no opaque `histdata_t`. |
| `history_list`, `history_get`, `history_get_time`, `history_total_bytes`, `where_history`, `current_history`, `history_set_pos`, `previous_history`, `next_history` | `entries`, `get`/`get_1_based_entry`, `get_event_entry`, `event_base`, `HistoryEntry::gnu_timestamp_seconds`, `total_bytes`, `set_pos`; `navigate_bytes`/`beginning_bytes`/`end_bytes`. | [h](history/tests/history.rs), [b](history/tests/backend.rs), [l](history/src/lib.rs) | Absolute vs resident 1-based; `event_base()` `None` if unrepresentable; timestamps zero/Option; no NULL array; NULs counted. |
| `stifle_history`, `unstifle_history`, `history_is_stifled`, `history_max_entries` | `stifle`, `unstifle`, `is_stifled`, `max_entries`. | [event numbers](history/tests/history/expansion.rs), [stifling](history/src/lib.rs) | Retention trims preserve the absolute event numbers of surviving entries; evicted numbers fail rather than being reused. This deliberately avoids GNU History's base reset after stifling. Pushes discarded under a zero cap consume no event number; `clear` starts a new sequence. `unstifle` returns `Option<usize>` (distinguishes `Some(0)`); cap is per `History`, not global. |
| `history_search`, `history_search_prefix`, `history_search_pos` | `history_search_bytes`/`history_search_bytes_with_case`, `history_search_prefix`/`history_search_prefix_bytes`, `history_search_pos`/`history_search_pos_bytes`; `HistorySearchMatch`. | [search tests](history/tests/history.rs), [search API](history/src/lib.rs) | `_bytes` accept invalid UTF-8/NULs, `&str` remain; GNU C strings stop at NUL (`alpha\0suffix` searches `alpha`); start included; past-end backward starts newest, forward none; out-of-range uses cursor; ASCII-only option. |
| `read_history`, `read_history_range`, `write_history`, `append_history`, `history_truncate_file` | `load_file`/`load_file_range` append (capped suffix); `read_file`/`read_file_range` new `History`; `write_file`, `append_last_to_file`, `append_file`, `truncate_file`, `read_default_file`/`load_default_file`, `*_with_options`. | [files](history/tests/history.rs), [file API and capped-load parity test](history/src/file.rs) | `io::Result`; loads restore cursor offset; `HOME`/NUL policies, trailing count vs start index, and `create_missing` default in History file details below. |
| `history_expand`, `history_arg_extract`, `get_history_event`, `history_tokenize`, `history_inhibit_expansion_function` | `expand_history`, `expand_history_with_state`, `expand_history_with_status`, `expand_history_with_status_with_state`, `history_arg_extract`, `HistoryWordIndex::{Index, Last}`, `get_history_event`, `history_tokenize`; inhibit closure. | [expansion](history/tests/history/expansion.rs), [API](history/src/expansion.rs) | Plain bytes; `HistoryExpansion` (`line`, `HistoryExpansionStatus`); `HistoryExpansionError`; state reuse; `Result<Option<HistoryEvent>, HistoryExpansionError>`, `Option<Vec<u8>>` with inclusive zero-based ranges, reversed ranges as empty, and `None` for out-of-range endpoints; numeric index 36 stays numeric, unlike GNU C's overloaded `$` sentinel; `Vec<Vec<u8>>`. |
| `history_expansion_char`, `history_subst_char`, `history_word_delimiters`, `history_no_expand_chars`, `history_search_delimiter_chars`, `history_quotes_inhibit_expansion` | `HistoryChars`, `HistoryExpansionPolicy`, `HistoryExpansionState`. | [expansion](history/tests/history/expansion.rs), [expansion API](history/src/expansion.rs) | Configuration by values passed to calls or stored by the editor, not process-global variables. |
| `history_write_timestamps`, `history_multiline_entries`, `history_comment_char`, `history_file_version` | `multiline_entries`/`set_multiline_entries`, `write_timestamps`/`set_write_timestamps`, `comment_char`/`set_comment_char`; `HistoryReadOptions::write_timestamps`/`multiline`, `HistoryWriteOptions::write_timestamps`, `HistoryAppendOptions::write_timestamps`; `History::file_version`. | [opts](history/src/lib.rs), [file](history/src/file.rs) | Default reads/loads/writes; `push` stamps creation; writes emit stamps verbatim; `Option<bool>` follows `History`; `file_version` is 1. |

History file details: `History::load_file`/`load_file_range` restore numeric cursor offset; capped imports
may keep offset 3 at length 2 with no current entry. Capped imports preserve the absolute event numbers of
retained lines, including when the cap trims existing entries; the pinned GNU outputs remain in the
[import oracle](.github/scripts/history-import-cursor.expected). `append_new_to_file` preserves pending
local entries across range imports and does not append imported records or their unchanged joined
continuations a second time. Appends/truncation coordinate across processes/threads only;
full/external writes do not. `sync_data` is explicit; full writes/truncation use atomic
replacement; Unix writes follow symlinks and replace regular targets with mode
`0600`, while `preserve_symlink_target_mode=true` keeps a symlink target mode (pinned GNU `0644`).
Truncation counts physical LF lines including blank/timestamp records; nonzero limits retain an unterminated
tail; no-LF empties at limit zero and preserves at one. Range bounds count physical command lines (blank lines
yes, timestamps no); FROM is included, TO is excluded, equal bounds are empty, and TO below FROM reads through
EOF. Loads follow `History::multiline_entries`; plain timestamp writing follows `History::write_timestamps`,
with `HistoryWriteOptions`/`HistoryAppendOptions` overrides.
Unset Unix `HOME`: `read_default_file()` defaults `./.history`; `HistoryHomeUnsetPolicy::NoFile` matches
pinned `read_history(NULL)` (empty/unchanged); present-empty `HOME` selects `.history` (`HistoryReadOptions::home_unset_policy`). `HistoryReadOptions::nul_policy` defaults
`HistoryNulPolicy::Preserve`; `HistoryNulPolicy::TruncateAtNul` matches pinned `one\nignored\0tail\n`, both
discarding an unfinished final line without LF. `append_last_to_file(path, nelements)` uses trailing count,
`append_file(path, from)` zero-based start; `HistoryAppendOptions::create_missing` defaults to `true` (`false`
matches pinned count-0/1 missing failures). See
[History expansion and storage](#history-expansion-and-storage) for transition/stamp/write rules.

## Deliberate choices and known differences

- **Input and display.** Lines stay byte-oriented, including invalid UTF-8 and byte edits inside a character.
In UTF-8 character mode, character steps, deletion, replacement, and inclusive vi endpoints use rendering's
extended grapheme boundaries on each valid non-control UTF-8 run; each control scalar (even CR and LF in a
pair) and malformed byte is separate. A leading combining mark forms a separate cluster from the following
base, unlike GNU vi `x` and `r`; vi word classification stays separate. Explicit byte commands are bytewise.
Vi `.` repeats `R` by replacement units, keeping multibyte text intact. It also repeats the
complete final insertion rather than GNU's last undo chunk, which loses text split across undo
chunks or corrected with rubout. Bracketed paste inserts
even during `R`; its bytes never become commands or consume replacement units on replay.
Character motion is bytewise when `byte-oriented` is set or the locale is not UTF-8; GNU is bytewise only for
single-byte locales or `byte-oriented`, so in multibyte non-UTF-8 locales (EUC-JP, Shift_JIS, GB18030, Big5,
EUC-KR,...) it decodes with `mbrtowc` and moves/deletes by multibyte character while Sushline's UTF-8 mode
treats bytes as individual/malformed units. They agree in C/POSIX, UTF-8, and single-byte locales (deliberate
scope choice). Pinned GNU reports `✈️` as one display cell while Sushline counts two, and some GNU vi
inclusive operators leave a trailing combining mark or joiner where Sushline consumes the whole grapheme; not
general terminal Unicode-width parity.

PTY fixtures cover clean prompt tail/accepted input after an unterminated-output prelude (patch 004),
accepted input for a long wrapped prompt that previously aborted GNU (patch 005), and a wrapped prompt with
invisible runs after PTY growth. A paired Linux [display fixture](readline/tests/oracle/display.rs) checks a
width-2 `界` prompt wrapping from column 7 on an eight-column terminal (that case only). Patch 006 recomputes
wrapped-prompt metadata on handled `SIGWINCH`: widening `LONGPROMPT012\n3456789>` with `abcdefghijklmnop`
12→40 leaves GNU prior rows `["LONGPROMPT01", "2", "3456789>abcdefghijklmnop"]` at `(2, 24)`, while Sushline
redraws `["LONGPROMPT012", "3456789>abcdefghijklmnop"]` at `(1, 24)` with the same accepted line (skipped on
Readline 8.2). Further fixtures check 12→40 then 40→80 with no edits, explicit-redraw 12→40 at `(1, 24)`, and
12→40→12 final explicit-redraw rows/cursor. For a wrapped prompt with two Readline invisible-marker spans,
automatic widening also preserves the prompt/input alignment and cursor after the input without a forced
redraw. With green SGR prompt tail at 12→40, GNU leaves eight `3456789>` cells default foreground after
SIGWINCH while Sushline restores green; both render 16 input cells default. This rendering improvement is not
general prompt-color, resize, or terminal Unicode-width parity; redraw bytes are not compared.

A Sushline-only Linux [PTY fixture](readline/tests/oracle/display.rs) uses `LC_ALL=C`, an 80-column terminal,
a marked ANSI prompt, and a 120-byte line. Moving across and back over the wrap keeps the visible line intact and cursor placement correct.

A paired Linux PTY fixture uses `LC_ALL=C`, 80 columns, correctly bracketed green ANSI prompt, and a 90-byte
ASCII line. First four screen/cursor checkpoints match; at final point zero GNU shows `IC PROMPT> ` plus 69
`a` s at cursor `(0, 11)` default foreground, while Sushline keeps the full green prompt at `(0, 15)`; both
accept the line. It uses GNU Bash 5.3 with Readline 8.3-p6 and establishes no general parity.

A [bytewise-insertion fixture](readline/tests/oracle/editing.rs) uses `LC_ALL=C.UTF-8` and `forward-byte` to
insert ASCII `Z` between bytes of `ä` in `äb`; both accept `c3 5a a4 62`. At pre-Enter GNU emits a
partial-byte patch without painting `Z`; Sushline's frame includes the invalid line and `Z`; that frame
only. A [quoted-ESC incremental-search fixture](readline/tests/oracle/editing.rs) sends Ctrl-R, Ctrl-V, ESC
under `LC_ALL=C.UTF-8`: GNU emits quoted ESC as a raw byte plus cursor-right in its search query; Sushline
renders `^[` with no raw ESC; limited to that sequence.

- **Vi unix word rubout.** `vi-unix-word-rubout` uses GNU's boundary class (whitespace or ASCII punctuation)
and deletes the boundary run and word run behind point in one press, so it always makes progress. Pinned
Readline 8.3 deletes one run per press and can delete nothing when point sits between word and boundary
characters, leaving C-w stuck; upstream devel fixes this. Single-press word-end outcomes (`foo/bar` -> `foo/`) match 8.3.

- **Numeric arguments.** Digit and minus argument keys always compose the pending count in Sushline. GNU
agrees after a bare `universal-argument`, but after an explicit count (`M-3`) inserts following argument
keys as literal text repeated by that count; Sushline composes them. GNU multiplies an explicit count by four
on repeated `universal-argument` (`M-3 C-u C-u` counts twelve); Sushline leaves it unchanged.

- **Embedding and terminal policy.** Outcomes and ownership boundaries are mapped in
[Embedding API map](#embedding-api-map). On Unix the built-in terminal samples whether standard input and
its selected display stream are terminals when created or when the stream is changed. Non-terminal input
skips raw mode/signal handlers; the editor still processes bytes as keys, preserving editing semantics. When
neither stdin nor the selected display stream is a terminal, display bytes are discarded rather than writing
prompt/redraw/cursor sequences; diagnostics go to stderr. The default display stream is stdout; selecting
`DisplayStream::Stderr` keeps interactive display separate from command data written to stdout. The
[non-terminal input test](readline/tests/non_terminal_input.rs) covers piped lines, editing keys, a final
unterminated line, EOF, and split-stream PTY display. On Unix a caught `SIGINT` is redelivered to the saved
disposition by default; an application can opt out for `SIG_DFL` as described in [README](README.md).

- **Configuration and paths.** Recursive inputrc includes are bounded (default depth 32) with a diagnostic.
The [direct self-include fixture](readline/tests/oracle/inputrc.rs) shows pinned GNU Bash 5.3 with Readline
8.3-p6 exits by SIGSEGV before its first prompt, while Sushline fails with `inputrc include depth exceeded`;
limited to that fixture. Home/tilde lookup uses platform sources; named vi registers and `prefix-meta` are
opt-in extensions. Default init-file order: `INPUTRC` when non-empty, readable `~/.inputrc`,
`$XDG_CONFIG_HOME/readline/inputrc` (or `~/.config/readline/inputrc` when `XDG_CONFIG_HOME` is unset, empty,
or relative), then `/etc/inputrc`. With `INPUTRC` unset and no readable user or XDG file, an absent system
fallback leaves the built-in configuration in effect; explicit `InputrcPath` and non-empty `INPUTRC` paths still
report load errors. XDG comes from GNU devel, not pinned 8.3-p6; an application can choose an exact path through
`InputrcPath`.

- **History persistence.** Full writes/truncation use atomic replacement, Unix mode `0600` by default (safe
replacement over GNU's update mechanism). On Unix/Windows, concurrent Sushline appends/truncations of one path
serialize across threads/processes; waiting appends revalidate and update the current file after replacement.
Only append/truncate coordinate; full writes and external writers do not. Appends are not crash-atomic and
default to no synchronization. `HistoryAppendOptions::sync_data` requests `File::sync_data()` after writes
before lock release (before close elsewhere); metadata/parent directory may stay unsynchronized and new-path
crash durability is not guaranteed. Multiline and NUL handling are configurable; range reads use one contract:
FROM is included, TO is excluded, equal bounds are empty, and a reversed TO reads through EOF. GNU 8.3-p6
produces different timestamp-boundary results for equal/reversed bounds; Sushline does not reproduce that
patch-level behavior. Present `HOME` wins; missing on Windows uses `USERPROFILE`, then `HOMEDRIVE`/`HOMEPATH`;
with no source the path may be relative, with no GNU equivalence claimed.

## Non-goals and evidence

Sushline does not provide the C API or ABI, process-global GNU library state, Bash syntax or builtins, or a
shell runtime. Shell aliases and variables, jobs, exact shell parsing and expansion, external editing, and
`bind -x` execution belong to the embedding application; `Hooks` cover only the integration points the library
exposes.

- [Readline PTY oracle modules](readline/tests/oracle/) contain paired runtime comparisons for editing,
inputrc, completion, history, and display. They are not standalone-library measurements; if the host's linked
Readline release cannot be identified, its results are not evidence for a specific release.
- [Readline tests](readline/tests/) and [History tests](history/tests/) include Rust-side regressions; History
tests also check selected behavior against expected results measured directly from GNU.
[Direct probe scripts and expectations](.github/scripts/) hold additional bounded upstream comparisons.
Rust-only assertions establish Sushline behavior, not a GNU match.

Probe sources: [b](.github/scripts/bash-read-char-counts.py),
[L](.github/scripts/readline-completion-export-stats.py),
[mC](.github/scripts/readline-completion-mark-directories.c) /
[D](.github/scripts/readline-completion-mark-directories.py),
[mC](.github/scripts/readline-completion-mark-symlink-dirs.c) /
[D](.github/scripts/readline-completion-mark-symlink-dirs.py),
[pC](.github/scripts/readline-completion-pruning.c)/[D](.github/scripts/readline-completion-pruning.py),
[rC](.github/scripts/readline-custom-redisplay.c)/[D](.github/scripts/readline-custom-redisplay.py),
[dC](.github/scripts/readline-ding-undo.c)/[D](.github/scripts/readline-ding-undo.py),
[fC](.github/scripts/readline-full-quoting.c)/[D](.github/scripts/readline-full-quoting.py),
[hc](.github/scripts/readline-history-comment-char.py),
[hv](.github/scripts/readline-history-file-version.py), [iC](.github/scripts/readline-insert-text.c) /
[D](.github/scripts/readline-insert-text.py), [mC](.github/scripts/readline-menu-completion-entry.c) /
[D](.github/scripts/readline-menu-completion-entry.py), [sC](.github/scripts/readline-pre-input-set-keymap.c)
/ [D](.github/scripts/readline-pre-input-set-keymap.py), [sC](.github/scripts/readline-set-prompt.c) /
[D](.github/scripts/readline-set-prompt.py), [sC](.github/scripts/readline-set-screen-size.c) /
[D](.github/scripts/readline-set-screen-size.py), [e](readline/src/editor.rs).

See [Design](DESIGN.md) for the embedding interfaces and [Testing](README.md#testing) for how the evidence is
produced.
