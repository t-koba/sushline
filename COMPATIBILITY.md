# Readline and History Compatibility

[Target and API](#target-and-api) · [Implemented surfaces](#implemented-surfaces) ·
[Embedding API map](#embedding-api-map) ·
[Deliberate choices and known differences](#deliberate-choices-and-known-differences) ·
[Non-goals and evidence](#non-goals-and-evidence)

## Target and API

Sushline targets the observable behavior of GNU Readline **8.3 patch level 0**
and the GNU History Library in that release. It is an independent, pure Rust
implementation. `sushline::readline` provides the editor and application hooks;
`sushline::history` provides Rust-owned history state, file I/O, and expansion.
Compatibility is about behavior through these APIs, not source or binary
compatibility with the C libraries.

GNU Bash **5.3** is the runtime host for the pseudo-terminal (PTY) comparisons.
Those comparisons observe the tested host and the Readline release it carries.
For commands that Bash registers itself, such as `magic-space` and
`history-expand-line`, the reference is Bash's editor command, not a standalone
GNU Readline command. Sushline is not a Bash implementation.

## Implemented surfaces

The areas below describe what Sushline implements, not an exhaustive parity
list. Comparisons establish only what the fixtures assert: matching accepted
input, for example, does not imply matching screen contents or terminal output.

### Editing, keymaps, and inputrc

Emacs and vi keymaps support character, word, and byte motion, text editing,
kill and yank, undo, numeric arguments, and keyboard macros. Vi mode includes
operators, counts, and change replay. Inputrc and the Rust `bind` API configure
the editor's keymaps and variables; inputrc supports function and macro bindings,
conditionals, includes, and reloads. Unknown variables and rejected values are
reported without stopping later valid settings from applying. Inputrc is read
as bytes; tested line-ending behavior does not imply general CRLF support.

### Completion

The editor handles candidate insertion, listing and pagination, menu cycling,
filename completion, and built-in quoting. Rust hooks can supply programmable
and application-default candidates, name sources, word boundaries, and quoting
or glob policy. `Hooks::rewrite_filename_prefix` can change the prefix used by
built-in filesystem completion without changing the directory or match
spellings. `export-completions` reports candidates and a byte range; paired cases check
its records and the accepted line.

#### Exported filename suffixes

Pinned Linux Readline 8.3 filename fixtures report `/` on ordinary directory
records in both measured flag families: `visible-stats on` with
`mark-directories off`, and `visible-stats off` with `mark-directories on`. In
the latter setting, the measured symlinked directory also receives `/` under
both `mark-symlinked-directories` settings. With `visible-stats` on, symlinks
(including a symlink to a directory) receive `@` under both measured
`mark-symlinked-directories` settings, executable files receive `*`, and a
regular file receives no suffix. A paired case with `visible-stats on` and `mark-directories on` also marks
the exported common-prefix row with `/` when that row names an existing
directory.

The special-files fixture reports `|` on a FIFO and `=` on a Unix-domain
socket. It has five export records (the common prefix plus four candidates),
byte range `6:11`, and accepted line `probe ./mat`; its complete ordered block
is pinned under both measured `mark-symlinked-directories` settings. The
expanded flag matrix also pins the `visible-stats off` /
`mark-directories off` case: eight unsuffixed rows, byte range, and accepted
line. Sushline applies these suffixes only to exported records, leaving
candidate insertion and accepted input unchanged. Evidence covers only the
measured Linux fixture types and settings.

#### Raw filename and control bytes

For one additional Linux fixture with basename byte `0xff`, a direct C-driver
probe verifies the loaded GNU Readline 8.3 library and compares its records
with Sushline without a Bash host. Both produce identical byte-escaped export
blocks: `b'3\n./mat\n6:11\n./match-\n./match-file\n./match-\xff\n'`; both accept
`probe ./mat`. This does not establish general display of non-UTF-8 names.

A separate paired direct C-driver fixture sets `LC_ALL` to `C` and `C.UTF-8`
and checks caret-escaped records for LF (`^J`), TAB (`^I`), CR (`^M`), ESC
(`^[`), and DEL (`^?`), including a common-prefix row containing TAB; accepted
input remains `probe ./mat`.

#### Common-prefix behavior

For valid UTF-8 names `match-é` and `match-ê`, the paired fixture preserves
only complete characters in the common-prefix row under `C.UTF-8`, while `C`
retains the measured partial prefix byte. This is not a Unicode-width probe.

In paired GNU Readline 8.3/Sushline filename fixtures with a raw `0xff` before
a split `0xc3` lead, `C.UTF-8` drops the lead exactly when two adjacent
candidates in filesystem enumeration order complete distinct valid scalars at
that boundary. For the four suffixes beginning with `\xff\xc3`, final-byte
order `[x, ff, aa, a9]` yields `b'./match-\xff'`; `[x, aa, ff, a9]` yields
`b'./match-\xff\xc3'`. Of 24 generation-order permutations, 12 have the two
valid scalars adjacent and drop the lead; the other 12 retain it. `C` retains
it regardless of order, and both locales retain it when only one candidate
completes a valid scalar.

A direct Readline 8.3 generator and Sushline completion hook also supply
`[b'./match-\xc3\xa9', b'./match-\xc3x', b'./match-\xc3\xaa', b'./match-\xc3\xa9']`
to `export-completions`. In `C.UTF-8`, the adjacent `\xc3\xaa` and repeated
`\xc3\xa9` make the prefix row `b'./match-'`; in `C`, it is
`b'./match-\xc3'`. Both locales report four records (the prefix plus three
sorted unique candidates), word `./mat`, byte range `6:11`, and accepted line
`probe ./mat`.

For the sequence
`[b'./match-\xc3\xa9x', b'./match-\xc3\xa9y', b'./match-\xc3x', b'./match-\xc3\xff']`,
the adjacent valid completions at the split are both `é`. Both editors retain
`b'./match-\xc3'` as the prefix row in `C` and `C.UTF-8` and report five records
(the prefix plus four sorted candidates), with the same word, byte range, and
accepted line.

When these generators instead supply `./match-file` twice, both editors in `C`
and `C.UTF-8` export the same block as with a single `./match-file` candidate:
`b'1\n./mat\n6:11\n./match-file\n'`, with no separate prefix row. Both accept
`probe ./mat`. These fixtures do not establish general Unicode or display
parity. Filename quoting, tilde expansion, and display beyond measured cases
depend on the application, platform, or locale; comparisons cover selected
cases only.

### History expansion and storage

The editor supports history navigation, prefix and substring search, and
incremental and non-incremental search. The `History` API provides entry and
cursor management, timestamps, stifling (an entry cap), and byte-oriented
search. Its explicit case-insensitive byte-search helper folds ASCII only; it is
separate from the editor's `search-ignore-case` setting.

The history expander supports event and word designators, modifiers, quick
substitution, and print-only results. `HistoryExpansionState` retains search and
substitution memory. Direct Rust callers can configure markers, delimiters,
quote state, and expansion inhibition; these settings are not inputrc
variables. Editor expansion commands use session state and can defer to the
embedder for application policy, including alias expansion.

History files support full and ranged imports, writes, appends, truncation, and
optional timestamp output. Multiline grouping and import details are explicit
policies; selected GNU comparisons live in the History tests rather than a
claim of complete file-format parity.

### Terminal integration

`TerminalIo` separates editor behavior from terminal I/O. The built-in Unix
backend manages raw mode, size and resize events, and signals; redisplay uses
terminfo where available and ANSI sequences for cursor movement and bracketed
paste. Terminal capabilities affect the display, and exact cursor or wrap
bytes are not promised across backends. The built-in terminal sends diagnostics
to stderr.

`Prompt::new` recognizes Readline's invisible markers, not shell prompt escapes;
`PromptEscapes::Shell` opts into escape decoding, not shell expansion. The
native Windows backend requires a console with VT output support. Windows
checks establish selected native behavior, not GNU terminal parity. Other
targets can supply a custom backend; the built-in backend does not perform
live terminal I/O there.

## Embedding API map

This map covers the public Rust embedding surface by capability, not as a
symbol-for-symbol C interface. “Supported” means an API exists and is exercised
through the public Rust interface; it does not promise GNU callback timing or a
C ABI. The public exports are listed in [`readline/src/lib.rs`](readline/src/lib.rs).

| Capability | Rust path and evidence | Status and boundary |
|---|---|---|
| Application state and keymaps | `Editor`, `Config`, `Variables`, `Editor::bind_api`, and inputrc loading; [editor API](readline/src/editor.rs), [binding API](readline/src/bind.rs), [binding tests](readline/tests/bind.rs) | **Intentional Rust alternative.** State and keymaps belong to each `Editor`; there is no process-global `rl_readline_state` or shared global keymap. |
| Line initialization | `Editor::read_line` and `Hooks::pre_input`; [hook API](readline/src/hooks.rs), [hook tests](readline/tests/hooks.rs) | **Supported.** The hook can initialize line bytes, point, and mark once after the prompt is shown and before macro replay or terminal input. Prompt and configuration are passed directly rather than through a global startup hook. |
| Completion policy and display | `Hooks::complete`, `default_complete`, `filter_completion_candidates`, `display_completion_matches`, `rewrite_filename_prefix`, `quote_completion`, `glob_expand`, word-break hooks, and name sources; [completion API](readline/src/hooks.rs), [completion tests](readline/tests/completion.rs) | **Supported Rust surface.** Applications can supply, filter, and display candidates and customize filename policy. `Some` display text bypasses the built-in large-list question/layout; `None` keeps the built-in path. Candidate ordering, insertion, quoting, and terminal writes remain editor-owned. |
| Shell and history policy | `Hooks::expand_history`, `expand_aliases`, `expand_line`, `edit_and_execute`, `spell_correct`, `shell_word_spans`, and `shell_words`; [hook API](readline/src/hooks.rs), [hook tests](readline/tests/hooks.rs), [history tests](readline/tests/history.rs) | **Supported Rust alternative.** The embedder supplies shell-specific behavior; Sushline provides the editing mechanics and built-in history-expansion default, not a shell runtime. |
| Status and library displays | `Hooks::version`, `tty_status`, and `display_keyboard_macro`; [hook API](readline/src/hooks.rs), [status tests](readline/tests/editing.rs), [macro-display test](readline/tests/hooks.rs) | **Supported.** Hooks provide values or display text; the editor retains terminal writes and redraw. |
| Application commands | `Hooks::on_command`, `CommandContext`, and `Edit`; [hook API](readline/src/hooks.rs), [application-command tests](readline/tests/editing.rs) | **Open gap.** A command can inspect context and return a replacement line/point/mark, but there is not yet a bounded editor handle for insertion, editor messages, or line acceptance. |
| Terminal and signals | `TerminalIo`, `Editor::read_line`, `Hooks::check_signals`, and signal policy; [terminal API](readline/src/terminal.rs), [signal tests](readline/tests/signals.rs) | **Intentional Rust alternative.** The editor owns its read loop and redisplay through a replaceable terminal backend. Signal handling is explicit; hooks do not receive a raw terminal handle. |
| Host event-loop input | `Editor::read_line` and `TerminalIo::read_event`; [editor API](readline/src/editor.rs), [terminal API](readline/src/terminal.rs) | **Open gap.** The public read is blocking and retains line state internally; there is no feed-and-poll session for a host to supply input events and observe completion. There are no general GNU `rl_event_hook` or `rl_input_available_hook` counterparts; `Hooks::check_signals` is signal-specific, not an event callback. |

The highest-leverage remaining embedding gaps are the feed-and-poll session for
host event loops, followed by bounded editor operations for application commands.
This prioritization follows the breadth of integrations each capability unlocks;
it does not claim that every GNU callback has a Rust counterpart.

## Deliberate choices and known differences

- **Input and display.** Lines remain byte-oriented, including invalid UTF-8
  and byte edits inside a character. Sushline's redraw strategy can differ in
  cursor placement, emitted bytes, and timing; exact redisplay parity is not
  promised. It avoids some observed GNU 8.3-p0 failure modes, including stale
  prompt tails and a very long wrapped prompt abort.
- **Embedding and terminal policy.** Rust embedding paths and remaining gaps
  are mapped in [Embedding API map](#embedding-api-map). On Unix, a caught
  SIGINT is redelivered to the saved disposition by default; the application can
  opt out for `SIG_DFL` as described in [README](README.md). Terminal and locale
  capabilities can affect output.
- **Configuration and paths.** Recursive inputrc includes are bounded (default
  depth 32) with a diagnostic. Home and tilde lookup use platform-specific
  sources; named vi registers and `prefix-meta` are opt-in extensions.
- **History persistence.** Full writes and truncation use atomic replacement,
  with Unix mode `0600` by default; appends remain non-atomic. This prioritizes
  safe replacement rather than reproducing GNU's update mechanism. Multiline,
  range, and NUL-handling policies are configurable, and exact details belong
  to the History API and tests. With `HOME` missing, the default history path
  can be relative; GNU equivalence is not claimed for that case.

## Non-goals and evidence

Sushline does not provide the C API or ABI, process-global GNU library state,
Bash syntax or builtins, or a shell runtime. Aliases, variables, jobs, exact
shell parsing and expansion, external editing, and `bind -x` execution belong
to the embedder, through `Hooks` where applicable. The library does not promise
byte-for-byte redisplay, identical redraw timing, or equivalence across all
terminal capabilities, locales, and Unicode cases.

- [Readline PTY oracle modules](readline/tests/oracle/) contain paired runtime
  comparisons for editing, inputrc, completion, history, and display. They are
  not standalone-library measurements; if the host's linked Readline release
  cannot be identified, its results are not evidence for a specific release.
- [Readline tests](readline/tests/) and [History tests](history/tests/) include
  Rust-side regressions. The History tests also check selected behavior against
  expected results measured directly from GNU. [Direct probe scripts and
  expectations](.github/scripts/) hold additional bounded upstream comparisons.
  Rust-only assertions establish Sushline behavior, not a GNU match.

See [Design](DESIGN.md) for the embedding interfaces and
[Testing](README.md#testing) for how the evidence is produced.
