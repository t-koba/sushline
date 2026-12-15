# Readline and History Compatibility

[Target and API](#target-and-api) · [Implemented surfaces](#implemented-surfaces) ·
[Embedding API map](#embedding-api-map) ·
[Deliberate choices and known differences](#deliberate-choices-and-known-differences) ·
[Non-goals and evidence](#non-goals-and-evidence)

## Target and API

Sushline targets the observable behavior of GNU Readline **8.3 patch level 6**
and the GNU History Library in that release. It is an independent, pure Rust
implementation. `sushline::readline` provides the editor and application hooks;
`sushline::history` provides Rust-owned history state, file I/O, and expansion.
Compatibility is about behavior through these APIs, not source or binary
compatibility with the C libraries.

CI runs the pseudo-terminal (PTY) comparisons on GNU Bash **5.3 patch level 0**
linked to the installed Readline 8.3 patch level 6 library, not Bash's bundled
copy. The [oracle installer](.github/scripts/install-readline-oracle.sh) applies
GNU patches 001–006 in order, verifies each source digest, and checks the final
source patch level. The runtime Readline version signals identify the release
(8.3), not the patch level; for CI, the source pins establish the patch level.
For commands that Bash registers itself, such as `magic-space` and
`history-expand-line`, the reference is Bash's editor command, not a standalone
GNU Readline command. Sushline is not a Bash implementation.

## Implemented surfaces

The following sections map implemented areas to evidence. Comparisons establish
only what the fixtures assert: matching accepted input, for example, does not
imply matching screen contents or terminal output.

### Editing, keymaps, and inputrc

Emacs and vi keymaps support character, word, and byte motion, text editing,
kill and yank, undo, numeric arguments, and keyboard macros. Vi mode includes
operators, counts, and change replay. Inputrc and the Rust `bind` API configure
the editor's keymaps and variables; inputrc supports function and macro bindings,
conditionals, includes, and reloads. Unknown variables and rejected values are
reported without stopping later valid settings from applying. Inputrc is read
as bytes. The pinned GNU Readline 8.3-p6 oracle (source SHA-256
`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`) shows
that in a bounded four-case matrix, CRLF `set show-all-if-ambiguous on` and
`set bell-style visible` do not satisfy their following LF `$if` conditions,
unlike their LF controls; Sushline matches these boolean and enum cases. The
tested `history-size` numeric and `comment-begin` quoted cases also agree with
GNU. This narrow matrix does not imply general CRLF support.

Inputrc `force-meta-prefix` makes `\M-` bindings use ESC as their Meta prefix
rather than depending on `convert-meta`. The p6 oracle tests compare the named
`Meta-p` binding and `\M-a` behavior, including forced ESC-prefix input and
literal high-bit input under `C.UTF-8`. See the
[inputrc oracle tests](readline/tests/oracle/inputrc.rs); these fixtures are not
a general locale matrix.

### Completion

With default bindings and no picker, a provider returning no matches without
fallback and then `xyz` sees `Complete` (GNU type 9) followed by
`PossibleCompletions` (`?`) for both `x Tab Tab` and `x Tab Esc-?`. As in
GNU Readline 8.3, Enter accepts `xyz ` after the Tab retry. If the provider instead
returns `xyz` and `xyw`, each consecutive Tab requests `PossibleCompletions`
and lists both without inserting `xy`. Enter still accepts `x`. An intervening
command ends the retry sequence even if the line and cursor return to their
original state: `x Tab Ctrl-B Ctrl-F Tab` requests `Complete` twice and inserts
`xy` for those two candidates instead of listing them. A numeric prefix such as
Meta-1 preserves the retry. With Ctrl-T bound to `vi-complete` in Emacs mode
and matches `xa` and `xb`, `x Tab Ctrl-T` lists both, but `x Ctrl-T Tab` rings
twice. Only `complete` primes a retry; `vi-complete` can use one when it
delegates to `complete`. Explicit
Esc-? lists `xyz` and leaves `x` unchanged, even if the match was available on the
first request. `CompletionContext::key` retains the triggering sequence.

The editor handles candidate insertion, listing and pagination, menu cycling,
filename completion, and built-in quoting. Rust hooks can supply programmable
and application-default candidates, name sources, word boundaries, and quoting
or glob policy. `Hooks::dequote_completion_word` can supply semantic bytes for
the full application word and, when built-in filename lookup uses a different
pre-hook context, the filename word. These substitutions do not change how the
editor selects or replaces text. `Hooks::rewrite_filename_lookup_word` can further
transform only built-in filesystem lookup, without changing directory spelling
shown in results.
`Hooks::rewrite_filename_directory` redirects directory enumeration without
changing candidate spelling. `Hooks::rewrite_filename_display_directory`
changes the directory prefix of built-in candidates without changing lookup,
basename matching, or the kinds discovered on disk.
`Hooks::rewrite_filename_prefix` can rewrite the typed basename prefix, and
`Hooks::rewrite_filename_entry` can rewrite the filesystem basenames used for
matching and insertion. A rewritten basename (alias) classifies from the
visible spelling by default for directory insertion, listing slashes, and
`visible-stats`, so a missing alias is a non-directory; an unrewritten basename
keeps its cached filesystem kind. With
`CompletionOptions::filenames` enabled, application providers can supply a
portable `CompletionFileKind` with `CompletionCandidate::with_file_kind`;
`CompletionCandidate::directory` is shorthand for `Directory`. The editor
applies the same insertion and display policies to directories and symlinks to
directories, including `mark-symlinked-directories` for insertion. The
annotation does not require a matching host path. Unannotated candidates keep
the spelling-based filesystem fallback. `Hooks::rewrite_filename_stat_path`
receives the resolved candidate spelling (including aliases) and can redirect
filesystem classification for directory insertion, listing slashes, and
`visible-stats` without changing candidate spellings or labels. A slash already
in the label remains. A `None` result keeps the default classification (the
visible spelling for a rewritten alias, the cached kind otherwise); explicit
file kinds bypass the hook. In a [paired Linux fixture](.github/scripts/readline-completion-stat-path.py),
GNU Readline 8.3 and Sushline both classify the supplied, nonexistent
`./alias-dir` as a directory when the stat-path hook redirects it to `./real-dir`.
With `mark-directories on` and `visible-stats off`, both accept `probe ./alias-dir/`
after completion with the mapping, or `b'probe ./alias-dir '` without it. With
`visible-stats on` and `mark-directories off`, both export `./alias-dir/` with
the mapping or `./alias-dir` without it, and accept `probe ./ali` in either case.
Rust API fixtures separately cover non-UTF-8 bytes in both paths of a Unix alias.
The paired p6 fixture above covers the redirected path for insertion and
visible-stat output. A second [paired p6 fixture](.github/scripts/readline-completion-rewrite-entry.py)
pins the default alias classification without any stat-path override: the real
`./real-dir` rewritten to the missing `./alias-dir` inserts `probe ./alias-dir `
(no slash), exports `./alias-dir` (no slash), and lists `alias-dir` (no slash)
on both implementations. Sushline also leaves `LS_COLORS` independent.

`export-completions` reports candidates and a byte range; paired cases check its
records and the accepted line.

#### Exported filename suffixes

Portable kinds use the same export rules: `visible-stats` uses `/` for a
directory, `@` for a symlink, `*` for an executable, `|` for a FIFO, `=` for a
socket, `%` for a character device, and `#` for a block device. Regular files
and `Other` have no type suffix. Without `visible-stats`, `mark-directories`
adds `/` to directories and symlinks to directories. With `colored-stats`, the
built-in list uses `LS_COLORS` classes `di`, `ln`, `ex`, `pi`, `so`, `cd`, `bd`
and `fi` for those kinds and regular files, respectively. Filesystem detection
of FIFOs, sockets and devices is Unix-only; annotations are portable. The list
colors the custom label when provided, or the basename
otherwise. Labels with explicit SGR styling are not recolored; appended
directory slashes and `visible-stats` markers are outside the `colored-stats`
span. With `ln=target`, the guarded GNU Readline 8.3 p6 fixtures check `di`
for a directory target, `ex` for an executable regular file, `fi` for a
non-executable regular file, `or` for a missing target of an existing link, and
`pi`, `so`, and `cd` for FIFO, socket, and character-device targets. Sushline's
filesystem and portable classifications cover those measured classes; it
leaves unclassified or unreadable targets uncolored. For the regular-file
targets in the fixture,
`ln=target:*.txt=32:fi=31` applies suffix style from the visible link name:
`match-both-suffixes.txt` (target
`target.txt`) and `match-link-suffix.txt` (target `target.bin`) use `32`,
while `match-target-suffix` (visible link without `.txt`, target `target.txt`)
and `match-class` use `fi=31`; the unmarked regular-file control also uses
`31`. A suffix only on the target does not recolor the link. This precedence
is measured only for this fixture and `*.txt`/`fi` combination. A paired Linux
[block-device symlink fixture](.github/scripts/readline-completion-export-stats.py)
uses `LS_COLORS='ln=target:bd=32'`; GNU Readline 8.3 p6 and Sushline both color
the link with the target's `bd` class, keep `@` outside the color span, and accept
`probe ./mat`. This measures one symlink to the synthetic 0:0 device with this
explicit class only. With `LS_COLORS=ln=target`, the fixture measures defaults
for directory (`01;34`), executable (`01;32`), FIFO (`33`), socket (`01;35`),
and character- and block-device (`01;33`) targets. The block-device link keeps its `@` marker outside
the color span and accepts `probe ./mat` with both explicit and default `bd` styles.
For explicit-empty rules in that filesystem fixture (which has no suffix/`fi` entries), `di=`, `pi=`, and `cd=`
produce the empty SGR prefix (`\x1b[m`), while `ex=` on an executable target
produces no SGR prefix; each filename still has the trailing reset (`\x1b[0m`).
With a matching suffix, an inactive `ex` falls through to that suffix instead.
Regular-file targets with no `fi` and the unmarked
regular-file control stay unstyled. These target defaults are limited to the
measured classes. A paired GNU Readline 8.3 p6 and Sushline oracle
(`bash_readline_and_sushline_display_colored_orphan_symlink_stats`) checks a
filesystem symlink with an unresolvable target against a link to a regular file
and an unmarked regular-file control: any `stat` failure counts as an orphan
(missing target, symlink loop, not-a-directory path component, or denied
access). A present `or` value wins verbatim over `ln`
(`ln=36:or=31:fi=34` uses `31`, `ln=36:or=:fi=34` uses the empty SGR,
`ln=36:or=0:fi=34` uses `0`, and `ln=target:or=31:fi=34` uses `31`); with no
`or` entry a present `ln` value wins verbatim (`ln=36:fi=34` uses `36` and
`ln=target:fi=34` emits the literal `\x1b[targetm` prefix); `or=31:fi=34` with
no `ln` entry uses `31`, and an unset `LS_COLORS` uses built-in `01;36`. A
follow-up oracle
(`bash_readline_and_sushline_display_colored_unresolvable_symlink_stats`)
pins the same `or` treatment for a self-loop and a link through a regular file
(`ln=36:or=31:fi=34`, `ln=target:or=31:fi=34`, and `ln=target:fi=34`, the last
with raw-output parity for the literal `target` span). Both
links keep `@` outside the color span and both accept the typed prefix. Portable
annotations opt in with
`CompletionFileKind::SymlinkWithTarget { target }` and a `SymlinkTargetKind`;
`Symlink { to_directory }` supplies no color target, and annotated links never
consult the filesystem. Both annotations keep the `@` marker, and a `Directory`
target follows the same slash rules as `Symlink { to_directory: true }` and the
same absent/empty `di` distinction.
A paired oracle
(`bash_readline_and_sushline_color_ln_target_directory_symlink_stats`) covers
directory-target links in listings with `visible-stats on`: under `ln=36` and
`ln=target`, GNU Readline 8.3 p6 and Sushline list the directory-target link
as `match-dirlink@` (never `/@`), the plain-directory control as `match-dir/`,
and the executable-target and dangling links as `match-execlink@` and
`match-dangling@`; every marker stays outside the color span and both accept
the typed prefix. With `visible-stats off`, the directory-target link keeps
its `/` display slash instead. These results cover only the listed names and
the two maps.
For non-suffix class values, the guarded GNU Readline 8.3 p6 listing fixture
asserts that `di=31\:1` uses SGR `31:1` and still accepts `probe ./mat`. Class and suffix values decode the same GNU escape set measured on the host PTY: `\a \b \e \f \n \r \t \v \\ \' \" \?` map to single bytes, `\_` maps to a space, `\x` consumes all following hex digits (mod 256, zero digits yield NUL), octal `\0`-`\7` consumes all following octal digits (mod 256), any other `\c` is `c` itself, and a trailing lone `\` is dropped; GNU caret notation also applies (`^@`-`^_` either case emit `toupper(c) & 0x1f`, `^?` emits DEL while the `?` stays literal, and `^` before anything else or at end of value truncates there); suffix values decode identically (e.g. `*file=\x33\x31` uses SGR `31`). Decoded bytes are emitted verbatim, including isolated `\x80`-`\xFF` escapes. For filesystem candidates
classified as `fi`, a literal, case-sensitive
`*suffix` entry takes precedence over `fi`; the last matching suffix wins.
Suffix keys match filesystem bytes: unit tests cover `^G`, `\a`, and `\007`
for BEL, hexadecimal byte escapes, and literal `:` and `=` written as `\:`
and `\=`. A paired Readline 8.3 p6 character-device fixture also confirms that
`LS_COLORS='cd=36:*foo\:cd=35'` keeps `/dev/null` at `cd=36` and accepts
`/dev/nul`; the escaped colon in a suffix key is not an entry boundary. The
paired fixture checks that `*^G=33` colors a BEL-ending filename displayed as
`^G` without changing the accepted line.
When `LS_COLORS` is absent or empty, the pinned GNU Readline 8.3 p6 oracle
checks `01;34` for `di`, `01;32` for `ex`, `01;36` for `ln`, `33` for `pi`,
and `01;35` for `so`; regular files stay uncolored. A paired Unix fixture
with a FIFO and a Unix-domain socket checks explicit `pi`/`so` styles and the
empty/absent fallbacks with `colored-stats on`, with and without `visible-stats`
markers, and pins the accepted line. Character and block devices use `01;33`
when their class is absent; an explicitly empty class keeps an empty SGR value.
The paired Unix `/dev/null` fixture checks `%` outside the color span, explicit
and explicitly empty `cd` values, and the default color with empty or absent
`LS_COLORS`, without changing the accepted line. A paired [Linux block-device
fixture](.github/scripts/readline-completion-export-stats.py) creates one inert
0:0 node that completion only stats. With `visible-stats on`, GNU Readline 8.3
p6 and Sushline both emit `#` outside the color span and accept `probe ./mat`
for explicit `bd=32`, an absent class (default `01;33`), and explicit `bd=`
(empty SGR). This measures one synthetic device and these three direct-target
class cases; it does not measure other device numbers. The separate
`ln=target:bd=32` symlink fixture above covers one block-device target.

With `LS_COLORS='di=34:tw=32:ow=33:st=35'`, a paired [Linux fixture](.github/scripts/readline-completion-export-stats.py) with four Unix filesystem directories checks `34` (`di`) for mode `0755`, `32` (`tw`) for `1777`, `33` (`ow`) for `0777`, and `35` (`st`) for `1700`; both listings keep `/` outside the SGR span and accept `probe ./mat`. Only Unix filesystem directories use these mode-bit classes (`tw` when sticky and other-writable, else `ow` when other-writable, else `st` when sticky, else `di`); non-Unix filesystem directories and portable `CompletionFileKind::Directory` annotations stay `di`.

A paired fallback probe finds that absent `tw`/`ow`/`st` entries keep GNU's built-in styles `30;42`, `34;42`, and `37;44` even with `LS_COLORS='di=36'`. With measured mixed maps, empty `tw` uses `ow=33`, then `st=35` when `ow` is also empty. `LS_COLORS='di=36:tw='` uses built-in `34;42` for mode `1777`, with `36` for `0755`, `34;42` for `0777`, and `37;44` for `1700`; `LS_COLORS='di=36:tw=:ow='` uses built-in `37;44` for `1777`, with `36` for `0755` and `0777` and `37;44` for `1700`. An all-empty `tw`/`ow`/`st` map falls back to `di=36`; empty `LS_COLORS` uses `01;34` for plain directories and the built-in special styles.

For the measured reset-valued `ow=0` and `st=00` maps, GNU treats the class as inactive and selects configured `di`, or built-in `01;34` when `di` is absent, before matching `*.txt` suffix colors. Regular files retain suffix style `32`, and directory slashes remain outside the SGR span.

The measured reset-valued `tw` maps likewise fall through: `tw=0` uses `ow=33`, `tw=00` with empty `ow` uses `st=35`, reset `ow`/`st` then use `di=36`, and with no `di` the directories use built-in `01;34` ahead of `*.txt=32`. The file remains `32`, the slash stays outside the SGR span, and both implementations accept `probe ./mat`.

For direct filesystem directory suffix precedence, a paired [Linux fixture](.github/scripts/readline-completion-export-stats.py) compares a mode-`0755` `match-dir.txt`, mode-`01777` `match-sticky.txt`, and regular-file `match-file.txt` under four `LS_COLORS` maps containing `*.txt=32`. GNU Readline 8.3 p6 and Sushline agree:

- `di=36:*.txt=32`: the plain directory uses `36`, the sticky directory uses built-in `30;42` (`tw`), and the file uses suffix style `32`.
- `*.txt=32`: the directories use built-in `01;34` (`di`) and `30;42` (`tw`); the file uses `32`.
- `di=:*.txt=32`: the plain directory has an explicitly empty SGR style, the sticky directory uses built-in `30;42`, and the file uses `32`.
- `di=36:tw=:ow=:st=:*.txt=32`: both directories use `36` from `di`, and the file uses `32`.

A second paired [Linux fixture](.github/scripts/readline-completion-export-stats.py) compares a mode-`0777` `match-ow.txt`, mode-`1700` `match-st.txt`, and regular-file `match-file.txt` (mode `0644`) under four `LS_COLORS` maps containing `*.txt=32`. GNU Readline 8.3 p6 and Sushline agree:

- `di=36:ow=33:st=35:*.txt=32`: the `ow` directory uses `33`, the `st` directory uses `35`, and the file uses suffix style `32`.
- `*.txt=32`: the `ow` directory uses built-in `34;42`, the `st` directory uses built-in `37;44`, and the file uses `32`.
- `di=36:ow=:st=:*.txt=32`: both `ow` and `st` directories use `36` from `di`, and the file uses `32`.
- `di=36:tw=:ow=:st=:*.txt=32`: both `ow` and `st` directories use `36` from `di`, and the file uses `32`.

A separate paired [Linux fixture](.github/scripts/readline-completion-export-stats.py) compares a mode-`0755` plain directory with mode-`0777`/`01700` directories and a regular-file control under `LS_COLORS='ow=:st=:*.txt=32'`. GNU Readline 8.3 p6 and Sushline use built-in `01;34` for all three directories instead of the matching suffix, keep `32` for the regular file, place `/` outside the SGR span, and accept `probe ./mat`.

For every listed case, directory `/` markers follow the reset and both implementations accept `probe ./mat`. Explicit nonempty `ow`/`st` styles keep precedence over the suffix; an absent `ow`/`st` entry uses its built-in `34;42`/`37;44` style rather than the suffix, and an explicitly empty `ow`/`st` entry falls back to configured `di`, or built-in `01;34` when `di` is absent, before suffix styles. The `.txt` results establish only the listed maps and directory modes. A separate paired Linux fixture adds one compound-suffix case with direct filesystem entries `match-plain.tar.gz` (mode `0755` directory), `match-tw.tar.gz` (`1777`), `match-ow.tar.gz` (`0777`), `match-st.tar.gz` (`1700`), and `match-file.tar.gz` (`0644`), under `LS_COLORS='di=36:tw=30:ow=33:st=35:*.tar.gz=31:*.gz=32:fi=34'`. GNU Readline 8.3 p6 and Sushline agree on SGRs `36`, `30`, `33`, `35`, and `32`, respectively: directory-mode classes precede suffix rules, while the later `*.gz=32` wins over `*.tar.gz=31` for the regular file. Directory slashes follow the color reset, and both accept `probe ./mat`. This measures only the listed names, modes, and map. A paired host-PTY matrix further pins `*.txt`/`fi`/`ex`/`su`/`sg` precedence on fixtures `match.txt`, `match.TXT`, `match-zzz`, `match-exec.txt`, `match-su.txt`, `match-sg.txt`, `match.tar.gz`, `match-dir.txt`, `match-lex.txt`, `match-lsu.txt`, `match-lsg.txt`, `match-fifo.txt`, `match-sock.txt`, and `match-hard.txt`: an active `ex` wins verbatim over `*.txt` (and the later `*.gz` wins over `*.tar.gz` for the regular file); an inactive (`""`/`0`/`00`, but not `000`) `ex`/`su`/`sg` falls through to the last matching suffix (even empty), else `fi`, else uncolored, while an absent `ex` keeps built-in `01;32` without the suffix and absent `su`/`sg` keep `37;41`/`30;43`; the same chain applies under `ln=target` with the suffix matched on the visible link name. Any malformed entry (no `=`, or a key that neither starts with `*` nor is exactly two bytes long, with entries split on unescaped `:` and empty entries tolerated) disables all coloring. These results cover only the listed fixtures, names, and maps. Portable annotations retain their separate color policy.

A separate `ln=target` case with a mode-01777 directory target and `LS_COLORS='ln=target:di=36:tw=32'` uses `32` (`tw`) for the symlink and `36` (`di`) for the plain-directory target on GNU Readline 8.3 p6 and Sushline; the link keeps `@` outside the SGR span and both accept `probe ./mat`. That case establishes the plain-directory comparison for this mode and map; the reset matrix below measures mode-class targets separately.

For a mode-01777 directory symlink target, paired GNU Readline 8.3-p6 and
Sushline fixtures check the `ln=target` fallback maps: absent `tw` uses the
built-in `30;42`, empty `tw` with absent `ow` uses built-in `34;42`, configured
`ow=33` is used when `tw` is empty, configured `st=35` is used when both `tw`
and `ow` are empty, and an all-empty `tw`/`ow`/`st` map falls back to `di=36`.
The plain-directory target remains `36`; all cases keep `@` outside the SGR
span and accept `probe ./mat`.

A paired [Linux fixture](.github/scripts/readline-completion-export-stats.py)
extends `ln=target` directory-target coverage to mode-01777 (`tw`), mode-0777
(`ow`), and mode-01700 (`st`) symlinks, with a regular `.txt` file. GNU Readline
8.3-p6 and Sushline agree on these target SGRs:

- `ln=target:di=36:tw=0:ow=33:st=35:*.txt=32`: `tw=33`, `ow=33`, `st=35`.
- `ln=target:di=36:tw=00:ow=:st=35:*.txt=32`: `tw=35`, `ow=36`, `st=35`.
- `ln=target:di=36:tw=0:ow=00:st=00:*.txt=32`: all three use `36` (`di`).
- `ln=target:*.txt=32:tw=0:ow=00:st=00`: all three use built-in `01;34` (`di`).
- `ln=target:di=36:*.txt=32` and `ln=target:*.txt=32`: absent `tw`/`ow`/`st`
  use built-ins `30;42`/`34;42`/`37;44`, rather than `di` or the suffix style.

The regular file remains `32`; every link keeps `@` outside its SGR span, and
both implementations accept `probe ./mat`. These results cover only the listed
modes, names, and maps.

With `LS_COLORS='ln=target:ex=35:su=31:*.txt=32'`, paired GNU Readline
8.3-p6 and Sushline fixtures for mode-04755 executable regular-file targets
use `31` (`su`) for both a `.txt` visible link to a non-`.txt` target and a
non-`.txt` link to a `.txt` target; the `*.txt=32` suffix does not override the
target style. Both keep `@` outside the SGR span and accept `probe ./mat`.
These target results are limited to mode 04755, these names, and this map.

With `LS_COLORS='ln=target:ex=35:sg=31:su=33'`, links to exact mode-0755,
mode-02755, and mode-06755 targets use `35` (`ex`), `31` (`sg`), and `33`
(`su`) respectively; `su` wins when both bits are set. The setgid and
combined-mode target listings also keep `@` outside the SGR span and accept
`probe ./mat`. A paired Linux fallback matrix with GNU Readline 8.3 p6 and
Sushline checks mode-0755, mode-02755, mode-04755, and mode-06755 executable
targets: with `LS_COLORS='ln=target:ex=35'`, they use `35`, `30;43`, `37;41`,
and `37;41`, respectively. Both
`LS_COLORS='ln=target:ex=35:sg=:su='` and
`LS_COLORS='ln=target:ex=35:sg=0:su=00'` fall through to `ex=35` when both
special classes are inactive. `LS_COLORS='ln=target:ex=35:su='` keeps the
built-in `30;43` `sg` style on mode-02755 and mode-06755 targets. With
`LS_COLORS='ln=target:ex=35:sg=31:su='`, both targets use `31`; if `su` is
absent instead, a mode-06755 target keeps built-in `37;41` `su`, while the
mode-02755 target uses `sg=31`. With
`LS_COLORS='ln=target:ex=:sg=:su='`, the filesystem targets (with no suffix/`fi` entries) have no SGR
prefix; with `LS_COLORS='ln=target:ex=target:sg=:su='`, GNU and Sushline emit
the literal `\x1b[targetm` prefix. The `@` marker follows the filename's
style/reset bytes, and both implementations accept `probe ./mat` for the
measured maps. Those fallback results remain limited to the measured mode/map
pairs.

A separate pinned GNU Readline 8.3 p6 matrix with
`LS_COLORS='ln=target:su=31:sg=33:ex=35:fi=34'` measures target classes from
set-ID bits: plain mode-0755/0750 targets use `35` (`ex`) and plain mode-0644
uses `34` (`fi`); mode-02755/02750 targets with only the setgid bit use `33`
(`sg`); and mode-04755/04750/04644/06755/06750 targets with the setuid bit
use `31` (`su`), including non-executable mode-04644 and combined setuid/setgid
modes. Thus `su` wins when both bits are set, regardless of the remaining
permission bits. GNU and Sushline keep `@` outside the SGR span and accept
`probe ./mat`; these results cover only the listed modes and this map.

A pinned GNU Readline 8.3-p6 oracle matrix (source SHA-256
`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`) compares
symlink targets at modes `0644`, `04644`, `02644`, `06644`, `0755`, `04755`,
`02755`, and `06755`, with `.txt` visible link names. Under
`LS_COLORS='ln=target:fi=34:ex=35:*.txt=32:su=31:sg=33'`, the non-executable
set-ID links use `su=31`, `sg=33`, and `su=31`, while the executable set-ID
links use the same active-class precedence (`su` wins when both bits are set).
With both classes empty (`su=:sg=`) or reset (`su=0:sg=00`), the three
non-executable set-ID links use visible-name suffix `32`, like the plain
regular-file control; executable targets use `ex=35`. GNU and Sushline keep
`@` outside the SGR span and accept `probe ./mat`; these results cover only the
listed modes, names, and maps.

With `LS_COLORS='fi=34:ex=32:su=33:sg=35'`, a paired Linux fixture checks executable files at modes `0755`, `04755`, `02755`, and `06755`: GNU Readline 8.3-p6 and Sushline use `32` for `0755`, `33` (`su`) for `04755` and `06755`, and `35` (`sg`) for `02755`. The `*` marker remains outside the color span, and both accept `probe ./mat`; when both bits are set, `su` takes precedence. A paired fallback probe with the same four modes finds that `LS_COLORS='ex=32'` uses `32` for `0755`, `37;41` for `04755` and `06755`, and `30;43` for `02755`; `LS_COLORS='ex=32:su=:sg='` uses `32` for all four; and empty `LS_COLORS` uses `01;32` for `0755`, `37;41` for `04755` and `06755`, and `30;43` for `02755`. With the mixed map `LS_COLORS='ex=32:su=:sg=31'`, `04755` uses `ex=32`, `02755` and `06755` use `sg=31`, and plain `0755` uses `ex=32`: an empty `su` reaches `sg` for the measured file carrying both mode bits; `LS_COLORS='ex=32:su='` uses `30;43` (built-in `sg`) for the measured `06755` file, so an empty `su` with absent `sg` falls through to the built-in `sg` only when both bits are set, while `ex=32:su=:sg=` keeps `32` for that file. Both listings keep `*` outside the SGR span and accept `probe ./mat`; absent `su`/`sg` keeps the built-in styles even when `ex` is overridden, while an all-empty `su`/`sg` map uses `ex`. With `LS_COLORS='ex=35:su=0'` and `LS_COLORS='ex=35:su=00'`, both pinned GNU Readline 8.3-p6 and Sushline use `35` (`ex`) for mode-`04755` `match-setuid-hard` and `match-setuid-single`; exact `su` values `0`/`00` are inactive like an empty entry, while explicit empty, positive `su` values and all other classes (including `sg`) are unchanged. With `LS_COLORS='ex=35:sg=0:su=00:*.txt=32'` and `LS_COLORS='ex=35:sg=00:su=00:*.txt=32'`, the pinned GNU Readline 8.3-p6 direct-mode fixture uses `35` (`ex`) for the mode-02755 and mode-06755 executable `.txt` files rather than reset-valued `sg`, while ordinary `match-file.txt` retains suffix `32`; the paired Sushline listing keeps `*` outside each color span and accepts `probe ./mat`. These direct-file results are limited to the measured executable modes, maps, and fallback settings; the symlink-target matrix above covers only its listed non-executable mode/map pairs.

For a Linux fixture with a valid v2 `security.capability` xattr, GNU Readline 8.3 p6 and Sushline style both mode-755 `match-ca` and ordinary `match-plain` as `32` (`ex`) with `LS_COLORS='fi=34:ex=32:ca=33'`; `ca=33` does not override `ex`. Both keep `*` outside the SGR span and accept `probe ./mat`. This measures only these executable files and this xattr/map.

With `LS_COLORS='fi=34:mh=31'`, a paired Linux fixture with `match-hard` (two links) and `match-single` (one link) checks `31` (`mh`) for the hard-linked regular file and `34` (`fi`) for the single-link file; both listings keep the names unmarked and accept `probe ./mat`. With `LS_COLORS='ex=32:mh=31'`, the same two names at mode `0755` both use `32` (`ex`) with `*` outside the color span and accept `probe ./mat`. For regular files named `match-hard.txt` (two links) and `match-single.txt` (one link), both pinned GNU Readline 8.3-p6 and Sushline use `34` (`fi`) with either `LS_COLORS='fi=34'` (`mh` absent) or `LS_COLORS='fi=34:mh='` (`mh` explicitly empty); the empty entry emits no empty SGR. With `LS_COLORS='fi=34:mh=31:*.txt=32'`, the two-link file uses `31` (`mh`) and the single-link file uses `32` (`*.txt`), so a present `mh` style takes precedence over suffix coloring for the hard-linked regular file. With `LS_COLORS='fi=34:mh=0:*.txt=32'` and `LS_COLORS='fi=34:mh=00:*.txt=32'`, both pinned GNU Readline 8.3-p6 and Sushline use `32` (`*.txt`) for `match-hard.txt` and `match-single.txt`; exact `mh` values `0`/`00` are inactive like an empty entry, while positive `mh` values still win. These listings keep regular-file names unmarked and accept `probe ./mat`. Only Unix filesystem regular files with more than one link use `mh`, after existing `su`/`sg`/`ex` precedence for executables; these fallback settings and the tested `*.txt` precedence are limited to the stated names and link counts. Other file types and symlink targets are established as follows: `mh` never overrides the directory (`di`, including `tw`/`ow`/`st`), symlink (`ln`), orphan (`or`), FIFO (`pi`), socket (`so`), or device (`cd`/`bd`) classes in direct listings. Under `ln=target`, a visible link with more than one hard link uses an active `mh` style when its target reaches the regular-file stage — a plain regular-file target, an inactive `ex` target, or an inactive `su`/`sg` chain that falls through to it — while other target classes (including active or built-in `su`/`sg`/`ex`, directories, FIFOs, sockets, devices, and orphans) keep their own styles, and a multi-link target never transfers `mh` to a single-link visible link. An inactive `ex` on a multi-link executable likewise falls through to `mh` before the suffix/`fi` chain, and an inactive `su`/`sg` on a non-executable file resolves as a regular file, skipping `ex`.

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
line. These export results do not change candidate matching. Insertion has a
separate policy: the effective `mark-directories` value adds `/` to directories,
and symlink-to-directory insertion also requires `mark-symlinked-directories`;
other `visible-stats` markers do not change accepted input. Evidence covers
only the measured Linux fixture types and settings.

#### Raw filename and control bytes

For one additional Linux fixture with basename byte `0xff`, a direct C-driver
probe verifies the loaded GNU Readline 8.3 library and compares its records
with Sushline without a Bash host. Both produce identical byte-escaped export
blocks: `b'3\n./mat\n6:11\n./match-\n./match-file\n./match-\xff\n'`; both accept
`probe ./mat`. A paired PTY fixture with `LC_ALL=C`, `colored-stats` on,
and `LS_COLORS=fi=34` measures terminal-cell rendering for non-UTF-8
basenames: GNU and Sushline both emit the raw bytes (`0xff`, lone `0xc3`,
`0xc3 0xa9`) inside the `fi` color span, while control bytes keep caret
notation (`^I`, `^J`, `^[`, `^?`).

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
`probe ./mat`. The cases above compare common-prefix bytes, candidate
records, and accepted bytes for the listed names under `C` and `C.UTF-8`;
they do not measure filename quoting, tilde expansion, or display-cell width.

### History expansion and storage

The editor supports history navigation, prefix and substring search, and
incremental and non-incremental search. In reverse incremental search, deleting
the last query character with Ctrl-H or DEL keeps the displayed match and its
start point for Ctrl-J or a following editing command. If nothing matched,
editing resumes at the beginning of the original line. A fresh empty search
leaves point unchanged.

Selecting a history entry by incremental search saves the draft and its
undo history for Ctrl-N or a later forward search. Starting an incremental
search on a recalled entry discards that entry's undo history, as GNU does:
editing `abc` to `abcQ`, searching within it or forward to the draft,
returning with Ctrl-P and undoing leaves `abcQ` and rings. Plain history
navigation keeps the edit undoable, non-incremental searches keep the
origin undo, and the saved draft keeps its own undo across the search.
Accepting a non-incremental search leaves the history cursor on the
match, so the next Ctrl-N reaches the draft and Ctrl-P returns to the
match; aborting a non-incremental search with Ctrl-G or ESC rings once.

From a recalled entry, Ctrl-S searches newer entries and then the saved
draft from byte zero. Selecting the draft restores its undo history and
puts navigation at the end of history. Ctrl-G instead returns to the
recalled entry and its original point. With `abc` in history, typing
`czz Ctrl-P Ctrl-A Ctrl-S cz Ctrl-J X` leaves `Xczz`. Inserting Ctrl-R `z`
before Ctrl-J extends the match on the draft silently. A second Ctrl-R
instead of `z` searches earlier occurrences, then stored history. If it fails,
the draft stays selected but the scan resumes at byte zero of the oldest
entry. A hit there keeps the draft; otherwise a backward scan starts again
from the newest entry. Here DEL then Ctrl-J `X` leaves `abXc` (one bell),
while `z` then Ctrl-J `X` leaves `Xczz` (two bells). Inserting
NUL alone before Ctrl-J in UTF-8 character mode rings once and leaves `cXzz`.
Editing commands on the selected draft start at the same scan position as
Ctrl-J, even after a failed forward repeat or extension. For example,
`qqczz Ctrl-P Ctrl-A Ctrl-S cz Ctrl-R Ctrl-R Ctrl-F X` leaves `qXqczz`:
Ctrl-F moves from byte zero, not from the earlier match at byte two.

In UTF-8 character mode, an unquoted NUL freezes the incremental search
unless configured as a terminator. Ctrl-J and editing commands resume on the
selected line at the scan position. Backward search is silent at a suffix
match (including an empty query at line end) and keeps its start; otherwise
it rings and returns to byte zero. Forward search always rings, even for a
suffix. NUL counts as one more byte in the forward scan. On the draft, the
scan stops one byte past the last possible match start and never backs up
on a failed extension. From history, each extension can rescan newer lines,
including the saved draft, from byte zero if the full query fits. A shorter
draft keeps the reached offset if it fits, otherwise zero. The selected line
bounds the final point. For example, with `abc` in history, typing
`xy Ctrl-P Ctrl-A Ctrl-S cz NUL Ctrl-J X` leaves `aXbc`: `cz` exhausted
`xy` at byte one, and the extra byte no longer fits.

`HistoryBackend` is a synchronous,
byte-oriented Rust embedding contract; `Editor<T, H = History>` accepts custom
live backends, while the built-in `History` remains the default and canonical
implementation. The trait exposes borrowed resident entries, cursor/draft
restoration, event lookup, byte search, and undo metadata; file persistence
remains host-owned and outside the contract. This is a Sushline embedding
extension, not a GNU C storage API. The pinned Readline 8.3-p6 [invalid-byte
incremental](.github/scripts/readline-invalid-history-search.expected) and
[prefix-search](.github/scripts/readline-invalid-history-prefix-search.expected)
fixtures assert that the invalid history byte survives in the accepted line;
these ASCII-query cases do not establish Unicode folding. The `History` API
also provides timestamp metadata and stifling (an entry cap). Its explicit
case-insensitive byte-search
helper folds ASCII only; it is separate from the editor's `search-ignore-case`
setting. The editor's UTF-8 locale mapper serves both case-insensitive search
and filename completion. On targets with POSIX locale APIs, it uses the active
UTF-8 `LC_CTYPE` for one-to-one lowercase matching of valid UTF-8; this is not
full Unicode case folding. Pinned GNU Readline 8.3-p6 `C.UTF-8` fixtures cover
`Ä`/`ä` search and show that `ß` does not match `ss` (or vice versa). Invalid
UTF-8 inputs retain byte-oriented ASCII fallback. On Windows, the editor uses
NLS `LCMapStringEx` with a validated locale name (`IsValidLocaleName`):
`C.UTF-8`/`C.utf8` use the invariant locale, and POSIX UTF-8 tags such as
`en_US.UTF-8` normalize to BCP-47 names without codeset or modifier;
unsupported, non-UTF-8, or invalid names fall back to ASCII-only byte folding
without changing process locale. Lowercasing is one-to-one only (one Rust
scalar encoded as one or two UTF-16 units mapped through a fixed two-unit
buffer, accepted only when the output decodes to exactly one scalar);
expansions and errors keep the original character, with linguistically
appropriate casing where supported. This is not full Unicode case folding or
normalization, and Windows NLS mappings are not assumed to equal POSIX for
all scalars; `C` remains ASCII-only. On other targets without POSIX or Windows
NLS APIs, an explicit locale name (including `C` or any non-UTF-8 value)
keeps ASCII-only byte folding; only when a custom `TerminalIo` explicitly
reports UTF-8 and there is no effective locale value (`LC_ALL`/`LC_CTYPE`/`LANG`)
does `search-ignore-case` use a dependency-free Unicode-default lowercase that
maps a scalar only when `char::to_lowercase` yields exactly one scalar of the
same UTF-8 width (so `Ä`/`ä` match while Kelvin-sign/`k`, `ẞ`/`ß`, and `İ`
expansion do not gain matches), with invalid UTF-8 retaining ASCII fallback.
This is one-to-one matching, not full case folding. Public tests:
[backend contract](history/tests/backend.rs) and
[editor integration](readline/tests/history.rs); pinned editor comparisons are
in [oracle history tests](readline/tests/oracle/history.rs).

The history expander supports event and word designators, modifiers, quick
substitution, and print-only results. `HistoryExpansionState` retains search and
substitution memory. Direct Rust callers can configure markers, delimiters,
quote state, and expansion inhibition; these settings are not inputrc
variables. Editor expansion commands use session state and can defer to the
embedder for application policy, including alias expansion.

History files support full and ranged imports, writes, appends, truncation, and
optional timestamp output. Each `History` tracks GNU's `history_multiline_entries`
through `History::multiline_entries` and `History::set_multiline_entries`,
and GNU's `history_write_timestamps` through `History::write_timestamps` and
`History::set_write_timestamps` (default `false`) for default reads and loads
plus `HistoryReadOptions::write_timestamps` (default `false`) for
explicit-options reads. It starts at 0. A successful read or load (full,
range, capped/suffix, or timestamp-only) increments it once exactly when the
read-side knob is set and the first physical line of the file is a
marker-plus-digits record for the active recognizer; the peek is always at
file line 1 regardless of range or cap, so a range starting past the marker
still flips when the file itself leads with one, and a timestamp-only file
flips with no entries imported. A `false` knob never flips and a late marker
never flips. The increment happens before grouping. Plain reads, clears and
writes leave the value unchanged.

Each `History` also tracks GNU's `history_comment_char` through
`History::comment_char` and `History::set_comment_char`. It starts at `b'#'`;
only the setter changes it, so clears, file writes, and the timestamped-read
flip of `multiline_entries` leave it unchanged. Like GNU `add_history`, each
`History::push`/`push_bytes` stamps its new entry at creation with
`<comment_char><current Unix seconds>` when the stored character is nonzero
(`b'#'` included) and leaves it unstamped when the character is `0`,
independent of `History::write_timestamps`. Timestamped writes and appends
(default and explicit-options alike) only re-emit those stored records
verbatim when timestamps are requested, regardless of the current character,
so a later switch (or a zero value) preserves stored `'!'`/`'#'` records;
unstamped entries stay bare and never gain a write-time record, while a
`false` flag strips all stamps. For default (no-options) reads and loads the
stored character selects the timestamp marker: `0`/`b'#'` keep the implicit
`#` behavior (no generated stamps on reads, while `#` records are still
detected like `#`); any other byte behaves like an explicit
`HistoryReadOptions::timestamp_marker` selection for those default reads.
Explicit-options reads use `options.timestamp_marker` unchanged and ignore
the stored value. Plain loaded entries under an explicit or stored marker keep
the existing read-time generation. The compact pinned probe
[`readline-history-comment-char`](.github/scripts/readline-history-comment-char.py)
pins three contract cases against GNU 8.3-p6: a `!` read of a `!`-stamped
file regenerates the `!` records verbatim (C1), a `0` read of a `#`-stamped
file detects `#` and round-trips the stored stamps (C2), and an entry added
under `!` keeps its creation stamp across two `#` writes that stay
byte-identical with an unchanged entry timestamp (C3).

Default reads and loads use the stored knob and the stored `comment_char`
recognizer (`0`/`b'#'` keep the implicit `#`, any other byte selects that
explicit marker): a leading `#` line counts even when the stored character is
`0`, while a mismatched marker never counts (covered in
[history tests](history/tests/history.rs)).
Generated stamps keep the existing stored-only policy for the implicit marker
(`0`/`b'#'` assign no generated stamps on reads), so the trailing lines of a
leading-stamped file under comment `0` stay untimestamped in Sushline while
GNU assigns current-time records. The same read then groups as
`HistoryMultiline::Joined` when the post-transition counter is nonzero,
otherwise `HistoryMultiline::PerLine`. The compact pinned probe
[`readline-history-multiline-transition`](.github/scripts/readline-history-multiline-transition.py)
pins four contract cases against GNU 8.3-p6: a leading stamp with timestamps
enabled flips `0` to `1` and joins (T1), the same file from `-1` lands on `0`
with separate lines (T2), a set counter stays `1` and joined when timestamps
are disabled (T3), and a late stamp never flips a set counter while staying
joined (T4). A later default plain load with the flag set joins as well. When a
Joined load's leading segment has no preceding timestamp record and the
history already has entries, it continues the resident last entry with newline
joins and keeps that entry's timestamp; timestamp-delimited segments still
start new entries. This holds for full, capped/suffix, and range Joined loads.
Explicit-options reads use `options.write_timestamps` for the trigger and keep
the caller `multiline` grouping unchanged (covered in
[history tests](history/tests/history.rs)); the default-read analogs are T2,
which flips yet splits, and T4, where a late-stamped file stays joined
without flipping. Use `set_multiline_entries(0)`
to reset the default.

A separate pinned probe ([C](.github/scripts/readline-history-file-version.c),
[driver](.github/scripts/readline-history-file-version.py)) leaves GNU's other
file global, `history_file_version`, untouched and observes the default 1
across plain, timestamped, and range reads, timestamped writes with either
`history_write_timestamps` setting, and clears. GNU 8.3 `history.h` marks this
global reserved for future use: its untouched initial value is 1, applications
may assign it (an ad-hoc check assigning 7 keeps 7 through reads, writes, and
clears with normal stamped output), and it neither detects the on-disk format
nor governs the tested read/write I/O; the write format follows only
`history_write_timestamps`. `History::file_version()` reports the untouched
default; there is no mutable reserved global and no setter, as the probe does
not establish the need. The
[History tests](history/tests/) compare selected behaviors with
GNU. Ranged reads and loads default to the pinned GNU Readline
8.3 patch-level-6 edge selection for the tested timestamped, plain-file, and
blank-line matrix; the previous Sushline equal-position and
reversed-through-EOF selection remains available as explicit
`HistoryRangePolicy::Sushline`. Forward ranges, explicit suffixes, grouping,
and full-file imports are unchanged.

#### Large history-file loading

A five-sample CI benchmark compares `History::read_file` with GNU Readline
8.3-p6 `read_history` (source SHA-256
`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`). The
results below are from published Sushline commit
`b8676af4bd0251e9835d13aabe89ca79acfc9782`. The deterministic plain and
`#`-timestamped single-line fixtures compare every command and timestamp byte
before timing; times are load-only medians and memory is Linux peak RSS
(`VmHWM`) in KiB.

| Entries | Fixture | GNU median ms / KiB | Sushline median ms / KiB |
| ---: | --- | ---: | ---: |
| 10,000 | Plain | 1.68 / 3,448 | 1.19 / 3,424 |
| 100,000 | Plain | 16.21 / 16,184 | 11.09 / 15,384 |
| 500,000 | Plain | 79.78 / 72,824 | 55.08 / 68,512 |
| 10,000 | Timestamped | 1.87 / 3,636 | 1.61 / 3,752 |
| 100,000 | Timestamped | 18.61 / 17,460 | 15.70 / 18,520 |
| 500,000 | Timestamped | 92.62 / 78,772 | 78.32 / 84,148 |

All six fixtures reported semantic agreement. These measurements apply only to
the listed deterministic fixtures and benchmark host; they do not establish
general performance or memory parity, or cover joined and ranged reads. The
[benchmark workflow](.github/workflows/history-benchmark.yml) runs the
[measurement script](.github/scripts/history-benchmark.sh) and publishes the
machine-readable report.

### Terminal integration

`TerminalIo` separates editor behavior from terminal I/O. The built-in Unix
backend manages raw mode, size and resize events, and signals; redisplay uses
terminfo where available and ANSI sequences for cursor movement and bracketed
paste. A [paired Linux PTY fixture](readline/tests/oracle/display.rs)
uses a 24-column terminal and an ordinary prompt whose literal TAB advances
to an in-range eight-column stop before later prompt text wraps at the margin;
after moving the cursor to the start of input, it compares rendered rows and
cursor position and verifies the accepted byte against the pinned Bash/Readline
8.3 patch-level-6 host. It covers only that fixed in-range tab stop and wrapped
prompt. The built-in terminal sends diagnostics to stderr.

A separate [paired Linux PTY fixture](readline/tests/oracle/display.rs) uses an
empty prompt, an empty accepted line, a readiness string printed before the
read, and a 24-by-80 terminal. On the Bash 5.3 host linked to the pinned
Readline 8.3-p6 build, both editors emit a newline after entering the read and
before the accepted-line marker. This covers only that newline assertion, not
general prompt or terminal-output parity.

Hosts that have already written unterminated output (for example `printf 'test'`
without a newline) can call `Editor::set_initial_column` before the next read
with the observed starting column. The value is one-shot and defaults to zero;
the editor never queries the cursor position and `TerminalIo` implementors are
unchanged. Built-in rendering, reprints, and cursor geometry use the origin
for the edit-line frame; replacement redisplay callbacks receive it as
`RedisplayContext::start_column`, and output below the frame starts at column
zero. Two paired
Linux PTY fixtures in [oracle editing](readline/tests/oracle/editing.rs) pin
this against GNU Readline 8.3 patch 004 (patch source SHA-256
`1f189c4566aa35950964647b9ec3be1a821e42b86048129c63eb7f9d4d2f5a74`). At 80
columns under `C.UTF-8`, the initial-display fixture uses a `test` prelude and
a multibyte `€` glyph before the invisible prompt run, compares the first row
and cursor before input, and checks that later rows are empty. The reprint
fixture uses `abc`, types and accepts `X`, and checks that the prelude and
prompt remain on the row with matching cursor placement. These fixed ASCII-
prelude Linux PTY cases are not a claim about Windows runtime behavior or
shell-wide redisplay.

A paired [Linux PTY fixture](readline/tests/oracle/horizontal_scroll.rs) types
100 ASCII digits followed one byte at a time by `🙂` at 80 columns under
`C.UTF-8`. On the pinned Bash 5.3 / Readline 8.3-p6 host (source SHA-256
`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`), GNU's
final screen-model row contains `🙂4�6`, 42 digits, and cursor column 43;
Sushline's row ends in `🙂`, contains 49 digits, and cursor column 52. This
records only that bytewise four-byte-tail fixture, not general Unicode-width
or horizontal-scroll parity.

A paired Linux PTY fixture in [oracle history](readline/tests/oracle/history.rs)
uses `LC_ALL=C`, the 14-cell prompt `White green $ ` with invisible green/reset
SGR sequences, and an ASCII history entry long enough to wrap at 80 columns.
After the short `true 1` entry and the wrapped entry, two Up presses select
`true 1`: the pinned GNU Readline 8.3-p6 host (source SHA-256
`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`) renders
`mgreen $ true 1rue 1`, while Sushline renders `White green $ true 1`. This
records only this single-byte history-recall fixture, not general prompt or
redisplay parity.

A [Linux PTY fixture](readline/tests/oracle/display.rs) ignores `SIGWINCH`,
resizes while the editor is active, and measures cursor geometry with an
editor-calculated move after an external `SIGSTOP`/`SIGCONT`. On the pinned Bash
5.3 / Readline 8.3-p6 host (library source SHA-256
`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`), Bash's
no-signal and resumed controls both ended at `(1, 2)`, while Sushline's resumed
redraw ended at `(0, 2)`. The fixture compares no-signal controls for both
editors to distinguish ordinary redraw geometry from a stop/continue effect.
This records only that bounded Linux PTY behavior, not shell-managed job
control or other platforms; Sushline keeps its current-size redraw rather than
being changed to reproduce GNU's stale cursor.

Guarded Readline 8.3-p6 fixtures ([keypad-off driver](.github/scripts/readline-meta-key-mode.py),
[gate driver](.github/scripts/readline-meta-key-gates.py)) measure meta-mode output on
the validated `km`/`smm=\E[?1034h`/`rmm=\E[?1034l` entry. With keypad/bracketed paste
off, GNU Readline emits exactly `b'META> probe\r\n'`
(`4d4554413e2070726f62650d0a`) and accepts `probe` (`70726f6265`/5) for default,
explicit-on, and explicit-off `enable-meta-key`. The gate fixture varies keypad
on/off, `enable-meta-key` on/off, and locale (the probe activates the locale
itself and reports the verified codeset): with the keypad on, GNU emits only
the keypad strings (`smkx`/`rmkx`, including their `ESC=`/`ESC>` tails) around
`META> probe\r\n` in the `C` (`ANSI_X3.4-1968`) and `C.UTF-8` (`UTF-8`) cases
alike; with the keypad off under `C.UTF-8` it emits the plain transcript. No
case contains the advertised `smm` or `rmm` sequence. Readline 8.3's
`readline_internal_setup` explains why: the enable call is gated on
`_rl_enable_meta & RL_STATE_TERMPREPPED`, the state flag is `0x4`, and the
variable holds only 0 or 1, so the test is never true during a read. Pinned
GNU therefore -- through the public settings -- never turns the terminal's
meta mode on or off, and Sushline emitting neither sequence in any
`enable-meta-key` setting matches it; no backend emission is missing. Other
redraw bytes are not compared.

Bracketed paste is a byte-stream convention, not an authenticated clipboard
boundary. If a terminal or backend forwards an `ESC[201~` sequence from
clipboard data, Sushline cannot distinguish it from the real terminator: the
first matching sequence ends the paste, and following bytes are handled as
ordinary input. Applications handling untrusted clipboard data must therefore
rely on terminal/backend filtering or confirmation, not bracketed paste alone.

`Prompt::new` recognizes Readline's invisible markers, not shell prompt escapes;
`PromptEscapes::Shell` opts into escape decoding, not shell expansion.
Prompts are byte-preserving: `Prompt::from_bytes`,
`Prompt::from_bytes_with_escapes`, and `Prompt::with_right_prompt_bytes`
keep invalid bytes verbatim, count one cell each in `Prompt::width`, and draw
them as raw bytes through built-in wrapped and horizontal rendering on
byte-capable terminals; the Windows console backend, which writes UTF-16,
substitutes one U+FFFD cell per invalid byte and continues the read.
`Prompt::raw`/`visible` are lossy UTF-8 views; `raw_bytes`/`visible_bytes`
are exact. The guarded p6 invalid-prompt probe
([C](.github/scripts/readline-echo-area-message.c),
[driver](.github/scripts/readline-echo-area-message.py)) emits prompt
`P\xff> ` verbatim (hex `50ff3e20`) under `LC_ALL=C` and `C.UTF-8` and
accepts `ok` (hex `6f6b`); this pins only those terminal/accepted bytes and
the width accounting, not general cursor or locale parity. The
native Windows backend requires a console with VT output support; its
tests cover selected native behavior. Other targets can supply a custom
backend; the built-in backend does not perform live terminal I/O there.

## Embedding API map

Reference: [GNU Readline 8.3 manual](https://tiswww.case.edu/php/chet/readline/readline.html),
Chapter 2, “Programming with GNU Readline.” This map groups its functions,
variables, callbacks, and terminal services by application task; it is not a
symbol-for-symbol C interface. “Supported” means the Rust surface exists and is
exercised by public Rust tests. Public exports are listed in
[`readline/src/lib.rs`](readline/src/lib.rs).

### Application-interface crosswalk

Hook access follows the capability type, not the moment. `on_command` and `on_command_key` receive `&mut CommandEditor`; `pre_prompt` and `pre_input` receive `&mut StartupEditor`; `event_hook` receives `&mut EventEditor`; every other `Hooks` callback receives `&mut HookEditor` at its pipeline stage: input, timeout and signal notifications, editing-moment hooks (version, status, macro text, expansion, alias, edit-and-execute, spelling, history, word-break, quote, and shell-word callbacks), and all interactive completion and filename hooks (dequoting and word rewrites, providers and filters, filename lookup and directory/display-directory/prefix/entry/stat-path rewrites, glob expansion, quoting and quote-configuration callbacks, the finalized-candidate picker and display hook, and name providers). `StartupEditor` and `EventEditor` deref to `HookEditor`. The operations that coincide across moments live once on the `HookAccess` trait — queued draft edits and undo registration, the bell, named-command invocation, the synchronous configuration accessors (`bind_api`, `variables`/`variables_mut`, `apply_edit`, `insert_text`, and friends), and the prompt, message/feedback, display, geometry, input, cutoff, and idle-interval operations (`set_prompt`/`save_prompt`/`restore_prompt`, `set_message`/`clear_message`/`message`, `clear_visible_line`/`on_new_line`/`force_display_update`/`crlf`, `screen_size`/`set_screen_size`, `queue_input`, `set_exact_byte_count_limit`/`set_exact_char_count_limit`, `event_hook_interval`/`set_event_hook_interval`) — implemented by both `CommandEditor` and `HookEditor` (hence `StartupEditor`/`EventEditor` via the trait), so one helper bounded by it compiles and runs unchanged in startup, pre-input, idle/event, completion-adjacent, and command hooks; no callback receives `&mut BindApi` directly, and `event_hook_interval` takes no editor. Moment-only operations stay on their editors: `snapshot` on `HookEditor` (visible on `StartupEditor`/`EventEditor` via dereference), accept/request-key/application-command invocation and keyed listing on `CommandEditor`, keyless listing on `StartupEditor` (likewise visible on `EventEditor`), and acceptance on `EventEditor`.

Callability is distinct from behavioral coverage. The fourth column records the callback or operation moment during an active read; it does not broaden GNU claims beyond the pinned fixtures and observations above. Startup hooks run before the first render (`pre_prompt`) and after it but before macro replay/input (`pre_input`); command hooks run during command dispatch, completion hooks only at their candidate-pipeline stages, and event hooks at the moments listed below. Where the fourth column says "in-read hooks per the map above", it means every hook receiving `&mut HookEditor`, `&mut StartupEditor`, or `&mut EventEditor`, as distinct from command-dispatch hooks receiving `&mut CommandEditor`. The coincident operations live once on `HookAccess`, implemented by `CommandEditor` and `HookEditor` (hence `StartupEditor`/`EventEditor` via the trait); the synchronous `ActiveReadConfiguration` implementation behind `HookAccess::configuration_mut` is the same value host sessions reach through `ReadLineSession::with_configuration`. Configuration access is synchronous (`variables`/`variables_mut`, `application_name`/`set_application_name`, `load_inputrc_str`/`load_inputrc_file`, keymap binding through `bind_api`, and redisplay replacement are available on each shape), while queued edit/output operations retain their existing order and each entry point keeps its own callability. Active host-driven sessions share the same narrow configuration facade through `ReadLineSession::with_configuration`; history indices are reconciled and the read is redrawn before it returns. See [README startup and command hook contexts](README.md#startup-and-command-hook-contexts) for the Rust capability shapes.

| GNU application need | Rust outcome | Public evidence | Sushline callability during a read |
| --- | --- | --- | --- |
| `readline`, `rl_instream`, `rl_outstream`, `rl_getc_function` | `Editor::read_line` uses a per-editor `TerminalIo` for byte transport; host-driven sessions receive events. There are no process-global `FILE *` streams. | [sessions](readline/tests/session.rs), [host-driven session](README.md#host-driven-line-sessions) | Blocking reads own stream I/O; hooks cannot access streams or re-enter the read. In a `ReadLineSession`, the host drives `feed`/`poll`. |
| `rl_redisplay_function` | Per-editor `Editor::set_redisplay_callback`/`clear_redisplay_callback` with a borrowed `RedisplayContext` (raw line bytes, byte point, mark, effective prompt text/bytes/width, redraw start column, hidden-line flag, usable size), an output-only `RedisplayIo`, and a `RedisplayFrame` cursor/last-row report. This replacement renderer is distinct from `TerminalIo` transport and does not take over `ReadLineSession` event feeding; it runs during editor-owned redraws in either read style, with no process-global state. The guarded GNU Readline 8.3 p6 probe ([C](.github/scripts/readline-custom-redisplay.c), [driver](.github/scripts/readline-custom-redisplay.py), [pinned build](.github/scripts/install-readline-oracle.sh)) sees line bytes and point including cursor-only moves, suppresses the default prompt, and still accepts `abc`. | [display](readline/tests/display.rs) | All hook editors share `HookAccess::set_redisplay_callback`/`clear_redisplay_callback`; the next editor redraw uses the change. Host-driven sessions can replace or clear it through `ReadLineSession::with_configuration`. |
| `rl_readline_name` | `Config.application_name` selects application-conditioned inputrc stanzas; the identity is editor-owned, not process-global. | [bind](readline/tests/bind.rs) | During command dispatch and in other in-read hooks, hooks use the shared `HookAccess::application_name`/`set_application_name`; a changed name affects later inputrc loads. Host-driven sessions can change it through `ReadLineSession::with_configuration`; changed names affect later inputrc loads. |
| `rl_startup_hook`, `rl_pre_input_hook` | Both hooks receive `&mut StartupEditor`. Each can queue raw input or undoable edits, replace the prompt, set or clear a message, set an exact byte cutoff, configure bindings and inputrc variables, and select the dispatch map. The guarded GNU Readline 8.3 patchlevel 6 probe ([C](.github/scripts/readline-pre-input-hook.c), [driver](.github/scripts/readline-pre-input-hook.py), [pinned build](.github/scripts/install-readline-oracle.sh)) checks source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` and the exact pinned library path. Its `startup` case requires `rl_startup_hook` to replace `old> ` with `new> ` before first display and bind `x` to `rl_beg_of_line`: only the new prompt appears and `abxc` plus LF must accept `cab`. The pre-input case reports one hook call, successful binding of byte `01` (`Ctrl-A`), command insertion `5151`, and acceptance `51516162` (`QQab`). The same guarded probe reports `initial_prompt_hex=686f6f6b3e20`, `prompt_visible_before_first_key=false`, `prompt_redrawn_after_first_key=true`, `accepted_hex=51516162`, and `terminal_hex=686f6f6b3e200d7072652d696e7075743e20515161620d0a`. | [hooks](readline/tests/hooks.rs) | `pre_prompt` runs once before the first render, which includes its prompt and edits. `pre_input` runs after display but before ordinary key dispatch. Its edits trigger redisplay; a prompt replacement alone waits for the next redraw. |
| `rl_possible_completions` | `StartupEditor::list_completions`, inherited by `EventEditor`, requests `PossibleCompletions` with an empty key, without picker insertion. | [hook listing](readline/tests/command_keys.rs) | GNU startup, pre-input and idle controls on `go a end` at point 4 reported `a` at 3..4, type 63, key 0. Threshold 1 prompted before returning; custom display received `amber`, `azure` (count 2, width 5) without a query. Inserting `!` afterward yielded `go a! end`. Startup listing preceded the prompt and pre-input. |
| `rl_prompt`, `rl_set_prompt` | `Prompt` supplies the read prompt; `ReadLineSession::set_prompt` and `HookAccess::set_prompt` (on `CommandEditor`, `HookEditor`, hence `StartupEditor`/`EventEditor`) replace and redraw it without changing the line, point, mark, undo, or acceptance state. The guarded GNU Readline 8.3 patchlevel 6 probe ([C](.github/scripts/readline-set-prompt.c), [driver](.github/scripts/readline-set-prompt.py), [pinned build](.github/scripts/install-readline-oracle.sh)) with source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` checks patchlevel 6 and the exact pinned library path, and reports callback line bytes `616263` (`abc`) before and after, a visible `new> ` replacement with replacement stage `6162636e65773e20616263`, and an accepted line `61626364` (`abcd`). A bounded zero-width case (`shared-prefix` mode) replaces SGR-only red `\x01\x1b[31m\x02` with SGR-only green `\x01\x1b[32m\x02` (zero visible width, so point 0 is the column-0 setup), sharing the raw prefix `\x01\x1b[3` inside the escape; it records the replacement redisplay and accepted line `64616263` (`dabc`) before asserting, checks callback line `616263` before and after at `rl_point` 0 before and after (`point_before_prompt=0`, `point_after_prompt=0`) and a replacement stage containing the full `\x1b[32m` sequence. No separate cursor-geometry measurement is claimed. This narrow SGR-prefix outcome does not imply general prompt or redraw-byte parity. A separate point-2 case with the same red-to-green SGR prompts records GNU replacement stage `6162630d1b5b431b5b431b5b33326d61626308`, unchanged callback line/point `616263`/2 before and after, and accepted line `61625863` (`abXc`) after inserting `X`; Sushline pins prompt visibility and accepted-line position, not redraw-byte parity. | [sessions](readline/tests/session.rs), [application commands](readline/tests/command_keys.rs) | An active `ReadLineSession` can call `set_prompt`; the shared `HookAccess::set_prompt` replaces the first prompt in `pre_prompt` or defers replacement until redisplay in `pre_input`. In-read hooks request redisplay on return per the map above, while interactive completion hooks defer automatic redraw to the surrounding operation. A command hook queues the same operation during command dispatch for an immediate editor-owned redraw. |
| `rl_already_prompted` | Rust-only pre-displayed-prompt mode via `Editor::read_line_already_prompted`, `Editor::start_read_line_already_prompted`, and `SuspendedReadLine::start_nested_read_line_already_prompted`: the host renders the supplied `Prompt` first, then Sushline skips the initial prompt-only render while owning later redisplay; there is no process-global flag. | [sessions](readline/tests/session.rs), [host-driven session](README.md#host-driven-line-sessions) | Read-start mode only; it cannot be changed after the initial prompt render. |
| Unterminated output before the prompt | Rust-only one-shot `Editor::set_initial_column` supplies the host-observed starting column for the next read (default zero, no cursor query). Built-in rendering, reprints, and cursor geometry use the origin for the edit-line frame; below-line output starts at column zero. | [display](readline/tests/display.rs), [oracle initial and reprint](readline/tests/oracle/editing.rs) | Set before the next direct read or host-driven session; consumed by that read. |
| `rl_line_buffer`, `rl_point`, `rl_end`, `rl_mark`, `rl_delete_text`, `rl_replace_line` | `ReadLineSnapshot` exposes raw line bytes and byte point/mark; the byte end is `line.len()`. `ReadLineSession::apply_edit` and editor-owned command operations make changes without a mutable global buffer. | [hooks](readline/tests/hooks.rs), [sessions](readline/tests/session.rs), [command keys](readline/tests/command_keys.rs) | During command dispatch, hooks receive a `CommandContext` snapshot and queue edits with `CommandEditor`; in-read hooks share the same `HookAccess::apply_edit` per the map above. `HookEditor::snapshot` borrows the hook-entry state; edits apply on return, not immediately as with a mutable GNU buffer. Host sessions expose `snapshot`/`apply_edit`. |
| `rl_add_defun`, `rl_bind_key`, `rl_bind_keyseq` | `BindApi::bind_application_command` binds a key to an application-command name; `Hooks::on_command` handles that name and queues editor-owned operations. A pinned Bash 5.3 / Readline 8.3-p6 `bind -x` case confirms a shell command function can rebind a key for the line being edited. | [bind](readline/tests/bind.rs), [application commands](readline/tests/command_keys.rs), [pinned active-bind oracle](readline/tests/oracle/inputrc.rs) | In-read and command-dispatch hooks share `HookAccess::bind_api`/`bind_api_for_keymap` per the map above to configure bindings and keymap targets without changing dispatch. Use `select_keymap` for the `rl_set_keymap` dispatch outcome. Active host sessions use `ReadLineSession::with_configuration` for the same bind API. |
| `rl_read_init_file`, `rl_parse_and_bind`, `rl_re_read_init_file` | `Editor::load_inputrc_file` reads and applies an inputrc file; `Editor::load_inputrc_str` parses inputrc syntax; `Editor::reload_inputrc` rereads the configured user file; `BindApi::apply_line` applies one binding or variable line. Inputrc parsing diagnoses unknown names and invalid values. | [bind](readline/tests/bind.rs), [inputrc oracle](readline/tests/oracle/inputrc.rs), [editor](readline/src/editor.rs) | Each editor owns its settings and bindings, with no process-global init file or parse function; during a read, hooks can use the shared `HookAccess::load_inputrc_file`/`load_inputrc_str` (or `BindApi::apply_line` for one line). Between reads, an explicit filename corresponds to `Editor::load_inputrc_file`, and `rl_re_read_init_file` corresponds to `Editor::reload_inputrc` (no hook `reload_inputrc` exists). |
| `rl_set_keymap` | `Editor::select_keymap` chooses the starting map for later reads; the shared `HookAccess::select_keymap` selects the active dispatch map on every hook editor. In configured Emacs mode the selection remains current for later reads, while vi mode starts each read in the insertion map, matching the pinned source. Keymap-targeted binding (`Editor::bind_api_for_keymap`, the shared `HookAccess::bind_api_for_keymap` on every hook editor, and `BindApi` keymap targets) only chooses where later bindings land and never changes dispatch. The guarded GNU Readline 8.3 patchlevel 6 probe ([C](.github/scripts/readline-pre-input-set-keymap.c), [driver](.github/scripts/readline-pre-input-set-keymap.py), [pinned build](.github/scripts/install-readline-oracle.sh)) checks source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`, the exact pinned library path, and configuration `configure-accepted-v1 --with-shared-termcap-library`; it builds two independent maps with distinct `a` (0x61) bindings, starts the read in the first map, calls `rl_set_keymap` for the second map from the first `rl_pre_input_hook` call only, reads two lines, and reports `hook_called=1`, `hook_called=2`, one `set_keymap_called=1`, `selected_is_second=1` on both reads, command insertion `4242` (`BB`) on both reads, and acceptance `4242` for both lines. | [custom keymaps](readline/tests/custom_keymaps.rs), [hooks](readline/tests/hooks.rs) | The shared `HookAccess::select_keymap` changes dispatch for the first key in either startup hook and for the next key when idle; during command dispatch it changes dispatch for later keys; host sessions use `ReadLineSession::with_configuration` for the same selection. Other in-read hooks use the shared `HookAccess::select_keymap` per the map above: input hooks select the map before the delivered batch; timeout hooks select the map before `KeySequence` fallback or configure later reads at `ReadDeadline`, subject to the mode rules above; signal, completion and editing-moment hooks select the map for subsequent keys. Binding without selection never changes dispatch. |
| `rl_variable_bind`, `rl_variable_value` | `Variables` and `Editor::variables_mut` expose per-editor values; `BindApi` and inputrc apply named settings, diagnosing unknown names and values that GNU validates and rejects. | [variables](readline/tests/variables.rs), [bind](readline/tests/bind.rs), [guarded bind oracle](readline/tests/bind_golden.rs) | In-read and command-dispatch hooks share `HookAccess::bind_api` per the map above to apply inputrc variable and keymap settings, and can also read or mutate values directly through the shared `variables`/`variables_mut`. Active host sessions use `ReadLineSession::with_configuration` for the same configuration facade. |
| `rl_erase_empty_line` | The per-editor `erase-empty-line` variable defaults to `off` and is not set through inputrc; it affects only normal empty-line `accept-line`, clearing the visible display without changing returned bytes or empty-line history policy. | [session](readline/tests/session.rs) | In-read hooks can set the variable via the shared `HookAccess::bind_api` per the map above, including during command dispatch; the value is read when a read handles `accept-line`. Active host sessions use `ReadLineSession::with_configuration` for the same configuration facade. |
| `rl_callback_handler_install`, `rl_callback_read_char`, `rl_callback_handler_remove`, `rl_callback_sigcleanup` | `ReadLineSession` provides host-fed `feed`/`poll` and editor-owned terminal cleanup; the host schedules events, with no separate C callback handler or cleanup call. | [sessions](readline/tests/session.rs), [signals](readline/tests/signals.rs), [host-driven session](README.md#host-driven-line-sessions) | The host-driven `ReadLineSession` is the event-loop alternative; callback-handler operations are not a reentrant interface for a blocking-read hook. |
| `rl_filename_completion_desired`, `rl_filename_quoting_desired`, `rl_full_quoting_desired` | `CompletionOptions::filenames`, `noquote`, and `fullquote` set the same per-response policy. `fullquote` forces filename-style quoting and applies `Hooks::filename_quote_characters` to non-filename candidates. GNU resets the globals before each completion attempt and lets only the entry finder change them; Sushline scopes the values to one `CompletionResponse`. The guarded GNU Readline 8.3 patchlevel 6 probe ([C](.github/scripts/readline-full-quoting.c), [driver](.github/scripts/readline-full-quoting.py), [pinned build](.github/scripts/install-readline-oracle.sh)) checks source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` and the exact pinned library path; it reports the application quoting function called only for the full-quoting read. | [completion](readline/tests/completion.rs), [hooks](readline/tests/hooks.rs) | `fullquote` overrides `noquote`; `filenames` with `noquote` disables default filename quoting. |
| `rl_filename_quoting_function`, `rl_filename_dequoting_function`, `rl_filename_quote_characters` | `Hooks::quote_completion` supplies the replacement spelling when filename-style quoting applies, receiving the candidate value, quote delimiter, completion type, `quote_filename` flag, and whether the completion has multiple matches; `Hooks::filename_quote_characters` adds application escape bytes to the built-in unquoted fallback. `Hooks::dequote_completion_word` supplies semantic word bytes: an `Application` call once per newly generated regular completion request, reused for built-in filename lookup when the filename and application contexts compare equal, and a `Filename` call when those contexts differ, with quote metadata in its context. | [completion](readline/tests/completion.rs), [hooks](readline/tests/hooks.rs) | `quote_completion` runs at insertion and can inspect `quote_filename`; application-provided candidates use the `Application` dequote result, and built-in filename lookup reuses it when the contexts are equal and otherwise uses the `Filename` result. Both scopes receive `&mut HookEditor` after the scope argument. `quote_completion` receives `&mut HookEditor` after its context; an explicit draft edit cancels the insertion. `completion_quote_state` receives `&mut HookEditor` after the point, and `filename_quote_characters` after no other arguments; explicit edits in either cancel the surrounding completion or insertion. A draft edit stops generation and export, even when `plusdirs` would supplement application matches. Saved menu cycles and dynamic-history completion call neither scope. |
| `rl_completer_word_break_characters`, `rl_basic_word_break_characters`, `rl_completion_word_break_hook` | `Hooks::completion_word_breaks` returns the byte set that splits completion words for ordinary and dynamic-history completion and `spell-correct-word`; `None` keeps Sushline's default space, tab, and newline (GNU's larger `rl_basic_word_break_characters` default is the initial source for `rl_completer_word_break_characters`). `Hooks::completion_word_break_is_quoted` and a valid `CompletionQuoteState` decide whether a configured break byte is quoted. | [completion](readline/tests/completion.rs), [hooks](readline/tests/hooks.rs) | The hook returns a per-call byte set instead of a mutable process-global string or pointer; editing word commands use Rust-only `Hooks::editing_word_breaks` (GNU editing words are alphanumeric and have no break-variable counterpart); `completion_word_break_is_quoted` remains active for dynamic-history and spell-correction prefixes, while `CompletionQuoteState` applies only to ordinary completion word selection. Both hooks receive `&mut HookEditor` after their other arguments (word breaks takes it as the only extra argument); an explicit draft edit cancels the surrounding completion or command. `Hooks::editing_word_breaks`, `Hooks::spell_correct`, `Hooks::shell_word_spans`, `Hooks::shell_words` and `Hooks::tty_status` also receive `&mut HookEditor`; an explicit draft edit cancels the surrounding editing command (word motion or kill, shell-word motion, kill or transpose, spelling replacement, tty-status display, history-word extraction or dynamic-history completion) and no later hook in the same operation runs. |
| `rl_completer_quote_characters`, `rl_completion_quote_character`, `rl_completion_found_quote`, `rl_completion_quote_characters`, `rl_completion_suppress_quote` | `CompletionContext::quote_character` and `CompletionContext::found_quote` carry per-request quote metadata, which an embedder can supply through `CompletionQuoteState`; `CompletionContext::quoted_ranges` adds application-owned byte ranges. `Hooks::completion_quote_characters` supplies delimiter bytes for completion word boundaries, and `CompletionOptions::suppress_quote` suppresses closing a quote around an inserted match. | [completion](readline/tests/completion.rs), [hooks](readline/tests/hooks.rs) | Values are scoped to one completion request or response, not process globals; the metadata describes the selected completion word and does not dequote it. `completion_quote_characters` affects boundary selection only, while `quote_completion` and the built-in filename fallback decide replacement spelling. `completion_quote_characters` and `completion_special_prefixes` receive `&mut HookEditor` as their final argument; an explicit draft edit cancels the completion. |
| `rl_filename_stat_hook` | `Hooks::rewrite_filename_stat_path` supplies an alternate resolved path used only to classify a filename candidate for directory insertion, listing slashes, and `visible-stats`; it does not change matching, labels, candidate spelling, or quoting. | [completion](readline/tests/completion.rs) | It covers built-in candidates and application candidates without an explicit file kind; explicit kinds, filename discovery, and `LS_COLORS` coloring bypass it. It receives `&mut HookEditor` after the path; an explicit draft edit cancels the completion. |
| `rl_completion_mark_directories`, `rl_variable_bind("mark-directories", ...)` | `mark-directories` is editor policy. `CompletionOptions::mark_directories` overrides it for one response (`None` keeps editor policy); the effective value gates ordinary-directory and symlink-to-directory insertion and listing slashes, with `mark-symlinked-directories` as an additional gate for symlink-to-directory insertion; `export-completions` keeps editor policy. In the guarded GNU Readline 8.3 patchlevel 6 probe ([C](.github/scripts/readline-completion-mark-directories.c), [driver](.github/scripts/readline-completion-mark-directories.py), [pinned build](.github/scripts/install-readline-oracle.sh)), the exact pinned shared library reports `mark_directories_symbol=unavailable`; public `rl_variable_bind("mark-directories", ...)` from the attempted-completion callback nevertheless changes behavior in both measured directions. With inputrc `off` and callback override `on`, insertion accepts `probe ./real-dir/` and possible-completions lists `real-dir/`; with inputrc `on` and callback override `off`, insertion accepts `probe ./real-dir` and listing shows `real-dir` without the slash. For a symlink-to-directory, the response override controls insertion but the slash still requires `mark-symlinked-directories`: with inputrc `off` and callback override `on`, insertion appends `/` only when inputrc `mark-symlinked-directories` is `on`; with inputrc `on` and callback override `off`, insertion appends no `/` whether `mark-symlinked-directories` is `off` or `on`. For listing, the same callback overrides list `link-dir/` when `mark-directories` is `on`, and `link-dir` when it is `off`, regardless of inputrc `mark-symlinked-directories` (`on` or `off`); accepted bytes stay `probe ./link-`. The callback runs once for each insertion and listing attempt (callback count 1). These results cover one real directory, one symlink, and these measured polarities. | [completion](readline/tests/completion.rs) | Unset preserves editor policy; explicit values change ordinary-directory and symlink-to-directory insertion and listing slashes (symlink insertion still requires `mark-symlinked-directories`), but not export or other completion policy. |
| `rl_completion_mark_symlink_dirs` | `mark-symlinked-directories`, subject to the effective `mark-directories` value (response override when set, otherwise editor policy), decides whether a filename candidate whose symlink target is a directory receives a trailing slash when inserted. `CompletionOptions::mark_symlinked_directories` overrides the editor policy for one response (`None` keeps it); explicit values affect only symlink-target directory insertion, with the effective `mark-directories` value as the gate. Listing and `export-completions` keep editor policy regardless of the response override; in listings, `visible-stats on` gives a filesystem symlink to a directory the `@` marker instead of the display slash (a real directory displays `/`), portable annotations keep `/@`, and with `visible-stats off` the link keeps its display slash. The guarded GNU Readline 8.3 patchlevel 6 probe ([C](.github/scripts/readline-completion-mark-symlink-dirs.c), [driver](.github/scripts/readline-completion-mark-symlink-dirs.py), [pinned build](.github/scripts/install-readline-oracle.sh)) checks source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` and `configure-accepted-v1 --with-shared-termcap-library` with the exact pinned library path; with `mark-directories on`, the callback sets the global opposite the inputrc value and insertion follows the callback in both polarities: inputrc `off` with callback override `on` accepts `probe ./link-dir/`, while inputrc `on` with callback override `off` accepts `probe ./link-dir`. Both calls succeed. | [completion](readline/tests/completion.rs) | Unset preserves editor policy; explicit response values change only symlink-target insertion, never listing, export, or other completion policy. |
| `rl_directory_rewrite_hook`, `rl_directory_completion_hook`, `rl_symbolic_link_hook` | `Hooks::rewrite_filename_directory` substitutes the directory enumerated by built-in filename completion without changing candidate spelling; `Hooks::rewrite_filename_display_directory` substitutes the directory prefix used in replacements and exports. GNU's `rl_directory_completion_hook` combines lookup and display changes, and `rl_symbolic_link_hook` remains its backward-compatible alias; Sushline separates the two roles. | [completion](readline/tests/completion.rs) | Both hooks run only for built-in filename completion; application-provided candidates bypass them, and the display rewrite preserves basename labels and discovered kinds. Both receive `&mut HookEditor` after the directory; an explicit draft edit cancels the completion. |
| `rl_completion_rewrite_hook` | `Hooks::rewrite_filename_lookup_word` rewrites the dequoted filename word before built-in filesystem matching while keeping the original request, source range, quote metadata, and typed spelling; `Hooks::rewrite_filename_prefix` is the narrower basename-only form. | [completion](readline/tests/completion.rs), [pinned rewrite fixture](.github/scripts/readline-completion-rewrite.py) | The lookup-word hook receives `&mut HookEditor` after the delimiter. Configuration applies before matching; a draft edit stops generation and export. `plusdirs` skips this hook when supplementing application matches. |
| `rl_filename_rewrite_hook` | `Hooks::rewrite_filename_entry` rewrites each raw directory-entry basename during built-in filesystem completion, affecting hidden-file checks, comparison against the typed prefix, and candidate spelling while preserving the typed line. | [completion](readline/tests/completion.rs), [pinned rewrite-entry fixture](.github/scripts/readline-completion-rewrite-entry.py) | Application-provided candidates bypass the hook; built-in filename fallback uses it. It receives `&mut HookEditor` after the entry name; an explicit draft edit cancels the completion. |
| `rl_attempted_completion_function`, `rl_attempted_completion_over`, `rl_completion_entry_function`, `rl_filename_completion_function`, `rl_username_completion_function`, `rl_completion_display_matches_hook` | `Hooks` completion providers, `CompletionOptions`, the match-list display hook, and the editor-owned finalized-candidate picker supply application policy while the editor applies configured sorting and duplicate-handling options and owns replacement, quoting, and terminal output. The picker sees the resulting finalized candidates and inserts through the normal path; the display hook can replace list text and queue draft edits. | [completion](readline/tests/completion.rs), [command keys](readline/tests/command_keys.rs), [hooks](readline/tests/hooks.rs) | During a newly generated completion request, application word dequoting/rewriting precedes `complete`/`default_complete`; filtering runs after fallback and option rewriting but before sorting or deduplication. Returning `None` continues the default paths; returning `Some` with no candidates and no fallback options suppresses built-in fallback (`rl_attempted_completion_over`). An empty response with the `default`, `dirnames`, or `plusdirs` field set requests built-in filename or directory candidates, and `Hooks::user_names` supplies username candidates. `Hooks::command_names`, `Hooks::user_names`, `Hooks::host_names`, `Hooks::variable_names` and `Hooks::named_command_names` each receive `&mut HookEditor` as the final argument; an explicit draft edit cancels the surrounding completion or command-name resolution. | An explicit edit in either dequote scope, `rewrite_completion_word` or either provider supersedes even `None` and stops generation before further fallback, filtering or candidate use. A filter edit discards the candidates, including for export and dynamic history. A picker edit supersedes selection and listing; otherwise a valid selection bypasses listing. `Hooks::display_completion_matches` receives finalized candidates and `&mut HookEditor` only for listings, including startup and command listings. Operations replay before custom output or built-in confirmation and layout; automatic redraw follows the listing. Saved menu cycles do not rerun the generation callbacks. The application can update its own callback policy between calls; no separate callback-swap API is needed. |
| `rl_completion_matches`, `rl_completion_type`, `rl_completion_invoking_key`, `rl_completion_append_character`, `rl_completion_suppress_append`, `rl_completion_query_items`, `rl_sort_completion_matches`, `rl_ignore_completion_duplicates` | A provider returns the complete candidate list in `CompletionResponse::candidates`; there is no generator callback or NULL-terminated match array. `CompletionContext::completion_type` and `CompletionContext::key` report the operation and invoking key bytes. `CompletionOptions::append_character` and `suppress_append` set per-response suffix policy, `nosort` and `preserve_duplicates` control ordering and duplicate retention, and the `completion-query-items` editor variable sets the large-list confirmation threshold. | [completion](readline/tests/completion.rs), [hooks](readline/tests/hooks.rs), [variables](readline/tests/variables.rs) | Values are per response or per editor, not process globals; `nosort` and `preserve_duplicates` are independent, so retaining duplicates while skipping sorting has no single GNU global equivalent (`rl_sort_completion_matches` = 0 also prevents duplicate removal). The application orders candidates itself; there is no sort callback. |
| `rl_ignore_some_completions_function`, `rl_menu_completion_entry_function` | `Hooks::prune_completion_candidates` is the counterpart of `rl_ignore_some_completions_function`, with a broader scope: GNU Readline invokes that callback only when the response's generator requested filename completion, while this hook runs for every newly generated response. `Hooks::menu_completion_entry(text, state, editor)` supplies stateful menu candidates as `MenuCompletionEntryResult::Entry(bytes)`, ending with `End`; `FilenameEntry(bytes)` requests measured GNU filename treatment for the whole generated response, mirroring `rl_filename_completion_desired` set inside the GNU entry function (any such entry at state zero or a later state sets `CompletionOptions::filenames` with `noquote` for prune observation and directory-slash menu insertion without quoting the inserted bytes); `UseDefault` at state zero continues ordinary completion. It runs after `complete` and `default_complete` decline and before built-in filename fallback. The generated response passes through the ordinary option, filtering, sorting, deduplication and pruning pipeline; saved menu cycles reuse it. | [completion](readline/tests/completion.rs), [pinned menu-entry probe](.github/scripts/readline-menu-completion-entry.c) and [driver](.github/scripts/readline-menu-completion-entry.py), [pinned pruning probe](.github/scripts/readline-completion-pruning.c) and [driver](.github/scripts/readline-completion-pruning.py) | The prune hook receives `&mut Vec<CompletionCandidate>` like the filter plus the same post-dequote/rewrite `CompletionContext` and `&mut HookEditor`; an explicit draft edit discards the response; removing every candidate yields no match; saved menu cycles do not rerun it; dynamic-history/`dabbrev` paths do not call it. The guarded GNU Readline 8.3-p6 probe (source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`) records text `al` and states 0/1/2 returning `alfa`/`alpine`/`alps`, followed by state 3 returning NULL. The first menu action accepts `alfa `; after two backward cycles it accepts `alps ` without another enumeration. Possible-completions lists the ordinary generator's `alpha`, `alpine`, `alps` without calling the menu generator; the unique `only` candidate is requested at states 0 and 1 (NULL) and accepts as `only `. The menu-entry probe also covers a candidate containing a space (`al fa`): the `menu-space` and `menu-filename` cases both accept it raw as `al fa ` even with `rl_filename_completion_desired` set in the generator (the trace still records `filename_desired=1`); the directory modes accept an existing `aldir` candidate as `aldir/` with filename desired set and as `aldir ` without it. The pinned pruning probe records the GNU callback once per response whenever the generator requested filename completion — for entry-function, direct `rl_completion_matches`, and menu-generator responses across complete, possible-completions, insert-all, and menu-complete — receiving `al`, `alfa`, `alpine`, `alps` (the common prefix first); the same responses without filename completion desired record no call. |
| `rl_named_function`, `rl_prep_term_function`, `rl_deprep_term_function` | There is no function-pointer lookup: The shared `HookAccess::invoke_named_command` (on `CommandEditor`, `HookEditor`, hence `StartupEditor`/`EventEditor`) invokes a built-in command by exact name with an explicit count (`2` behaves like `M-2`; a negative count reverses motions that support reversal; zero follows each command's existing prefix handling, usually a bell with no draft change). Resolution reuses named-command dispatch without consulting keymap bindings, so an unbound name still runs; unknown names (including application-command names and `vi-set-register` while `sushline-vi-registers` is off) return false and queue nothing, while a resolved invocation replays in order with the queued edits and counts as an explicit draft edit only when it actually changes the draft line bytes, point, or mark (a no-op replay reports unedited). At the `ReadDeadline` timeout moment invoked completion commands still dispatch and generate; synchronous `display_completion_matches` output and built-in listings that fit without paging still run, but interactive confirmation and pager continuations do not start; export and single-match insertion still apply. Other invoked commands and `KeySequence` completions still dispatch and list normally. Interactive `execute-named-command` still resolves names through `Hooks::named_command_names` (built-ins plus embedder names, with a bell for unknown names); `invoke_application_command` still dispatches application hooks only. There are no replaceable terminal preparation hooks; each `TerminalIo` backend owns raw-mode setup and cleanup. | [hooks](readline/tests/hooks.rs), [bind](readline/tests/bind.rs), [sessions](readline/tests/session.rs) | `invoke_named_command` is callable during command dispatch and in-read hooks per the map above; key-sequence binding queries run through `BindApi::binding_for_key_sequence` on every editor shape via the shared `HookAccess::bind_api`/`bind_api_for_keymap`. |
| `rl_macro_display_hook` | `Hooks::display_keyboard_macro` supplies optional text for the named macro-display command; the editor owns output. | [hooks](readline/tests/hooks.rs) | `display_keyboard_macro` runs when the bound `print-last-kbd-macro` command displays a macro; the editor owns output. The application can update its own `Hooks` policy for later invocations. |
| `rl_clear_visible_line`, `rl_on_new_line`, `rl_forced_update_display`, `rl_crlf` | Queued `HookAccess` operations (on `CommandEditor`, `HookEditor`, hence `StartupEditor`/`EventEditor`) or immediate `ReadLineSession` redisplay controls | [command keys](readline/tests/command_keys.rs), [sessions](readline/tests/session.rs) | Explicit updates draw at their queue position, including in interactive completion hooks. Input, idle, timeout and signal display controls yield to completion confirmation and paging. |
| `rl_set_screen_size`, `rl_get_screen_size`, `rl_resize_terminal` | The guarded GNU Readline 8.3 patchlevel 6 probe ([C](.github/scripts/readline-set-screen-size.c), [driver](.github/scripts/readline-set-screen-size.py), [pinned build](.github/scripts/install-readline-oracle.sh)) with source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` checks patchlevel 6 and the exact pinned library path: on a 24x80 PTY, a bound command during a blocking `readline()` call runs `rl_set_screen_size(9, 17)` with no forced update; `rl_get_screen_size` immediately reports `9x17` while no terminal bytes appear before further input; typing continues and the same read accepts `abcd`. The probe then restores `24x80` outside the read and a second read's bound command runs the same resize followed by `rl_forced_update_display()`, which repaints prompt and draft (`s> ab` re-emitted); typing continues and that read accepts `abcd` too. In Sushline the queued in-read resize only records the raw size in operation order and never repaints at the resize point, so the next render (the normal post-command or stage redisplay, a queued forced update, or continued typing) draws once at the new geometry for the current read and later reads. `HookAccess::screen_size` reads back the staged size; sizes are raw backend cells and layout normalizes zero dimensions and the wrap policy internally. Between reads `Editor::set_screen_size` overrides layout and `Editor::resize_terminal` remeasures; `ReadLineSession::set_screen_size` and `ReadLineSession::resize_terminal` resize and redraw the active host-driven read. | [sessions](readline/tests/session.rs) | During command dispatch and in other in-read hooks, hooks queue `HookAccess::set_screen_size` and read back `HookAccess::screen_size` per the map above. Host-driven sessions resize immediately with `ReadLineSession::set_screen_size`/`resize_terminal`; `Editor::set_screen_size`/`resize_terminal` configure later reads. |
| `rl_message`, `rl_clear_message`, `rl_save_prompt`, `rl_restore_prompt` | Sushline's shared `HookAccess::set_message`/`clear_message` methods preserve the edit buffer and restore the prompt; `HookAccess::message` additionally writes text below the rendered line and redisplay, buffering consecutive messages on consecutive lines and suppressing output while a completion dialog owns the screen. Screen-model cases cover the measured two-line prompt and the wrapped single-line prompt at 20 columns: the active p6 message rows and cursor match Sushline (including typing around the message), while p6's captured clear plus forced redraw duplicates rows in that model on both layouts and Sushline restores a clean prompt. The single-line prompt is additionally covered by the guarded probe bytes below. `ReadLineSession` and the shared `HookAccess::save_prompt`/`restore_prompt` (on `CommandEditor`, `HookEditor`, hence `StartupEditor`/`EventEditor`) use an owned `SavedPrompt`; the hook snapshot is the active application prompt at hook entry, so a queued replacement does not retroactively change it, and restoration replaces only the application prompt, keeps any message overlay visible, and preserves edit state. The guarded GNU Readline 8.3 patchlevel 6 save/restore probe ([C](.github/scripts/readline-save-restore-prompt.c), [driver](.github/scripts/readline-save-restore-prompt.py), [pinned build](.github/scripts/install-readline-oracle.sh)) with source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` checks patchlevel 6 and the exact pinned library path, and reports a save/replace stage with visible `new> ` and line `616263`, a restore stage with visible `old> ` and line `61626364`, and an accepted line `6162636465`. | [sessions](readline/tests/session.rs), [application commands](readline/tests/command_keys.rs), [guarded message probe](.github/scripts/readline-echo-area-message.py), [guarded save/restore probe](.github/scripts/readline-save-restore-prompt.py) | Active sessions and in-read hooks support messages and prompt save/restore per the map above, alongside command hooks. Visible message changes redraw on return; restoration follows the `set_prompt` timing above. |
| `rl_ding` | The shared `HookAccess::ring_bell` (on `CommandEditor`, `HookEditor`, hence `StartupEditor`/`EventEditor`) queues configured feedback. The guarded GNU Readline 8.3 patchlevel 6 probe ([C](.github/scripts/readline-ding-undo.c), [driver](.github/scripts/readline-ding-undo.py), [pinned build](.github/scripts/install-readline-oracle.sh)) with source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` measures, with `bell-style audible`: `rl_ding` returns 0 in a startup hook (preserving the empty line, point 0 and mark 0), a pre-input hook, a bound command, and an event hook, with a BEL byte in the startup and event read segments; with `bell-style visible` a startup `rl_ding` returns 0, flashes the terminal (`ESC[?5h`/`ESC[?5l` under xterm-256color) and emits no BEL. Accepted lines are the surrounding drafts. | [sessions](readline/tests/session.rs), [command keys](readline/tests/command_keys.rs) | In-read hooks can ring the bell per the map above, as can command hooks. Sushline routes both bell styles through the editor terminal, not a separate stderr stream. A bell alone neither interrupts search nor requests redisplay. Sushline's `ring_bell` returns no status; the pinned GNU contexts return 0. |
| `rl_insert_text` | The shared `HookAccess::insert_text` (on `CommandEditor`, `HookEditor`, hence `StartupEditor`/`EventEditor`) queues raw bytes at the point reached in call order and return the queued byte count. The guarded GNU Readline 8.3 patchlevel 6 probe ([C](.github/scripts/readline-insert-text.c), [driver](.github/scripts/readline-insert-text.py), [pinned build](.github/scripts/install-readline-oracle.sh)) with source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` measures: a startup hook inserting `\xffX` into an empty line returns 2 with point 2, and after typing `ab` the accepted bytes are `ff586162`; a bound command inserting `\xffX` at point 1 of `ab` returns 2 with point 3 and accepts `61ff5862`; an empty insertion returns 0 while a following `YZ` insertion returns 2 with point 3, and one undo removes that single insert call, accepting `ab`. | [application commands](readline/tests/command_keys.rs), [sessions](readline/tests/session.rs), [hooks](readline/tests/hooks.rs) | Both editor shapes return the queued byte count immediately (`text.len()`; `0` for an empty slice), matching the pinned return values; the insertion itself applies in queued-operation order when the hook returns, so point advances on replay rather than at the call. A single byte can extend a pending insertion below 20 bytes; empty slices do nothing and queue no undo step. |
| `rl_do_undo` | The shared `HookAccess::undo` (on `CommandEditor`, `HookEditor`, hence `StartupEditor`/`EventEditor`) queues one undo rather than returning immediate status. The guarded GNU Readline 8.3 patchlevel 6 probe ([C](.github/scripts/readline-ding-undo.c), [driver](.github/scripts/readline-ding-undo.py), [pinned build](.github/scripts/install-readline-oracle.sh)) with source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` measures `rl_do_undo()` returning 0 on an empty undo stack in a startup hook (line and point unchanged) and 1 after an insert in startup, pre-input, bound-command and event contexts, restoring the prior line and point in each (accepted lines empty in the startup, pre-input and event reads; `ab` at point 1 in the command read). | [sessions](readline/tests/session.rs), [command keys](readline/tests/command_keys.rs) | In-read hooks queue undo in order with edits per the map above, as do command hooks. An empty stack triggers the configured bell. |
| `rl_add_undo`, `rl_begin_undo_group`, `rl_end_undo_group`, undo inspection | Editor-owned `apply_edit`/`apply_edit_group` operations, the shared `HookAccess::register_undo_edit` on every hook editor per the map above, and active sessions, and read-only `UndoRecord` views; no raw-record injection or mutation API. The guarded p6 standalone `UNDO_DELETE`/`UNDO_INSERT` cases measure record data and undo results, not a callback. | [command keys](readline/tests/command_keys.rs), [sessions](readline/tests/session.rs), [guarded p6 probe](.github/scripts/readline-undo-records.py) | `HookEditor`, `StartupEditor` and `EventEditor` queue `apply_edit_group` in order with single edits and `undo`, like `CommandEditor`. The guarded GNU Readline 8.3 patchlevel 6 probe ([C](.github/scripts/readline-ding-undo.c), [driver](.github/scripts/readline-ding-undo.py), [pinned build](.github/scripts/install-readline-oracle.sh)) with source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`'s bound-command controls insert `base`, then `AB` and `CD` inside `rl_begin_undo_group`/`rl_end_undo_group`, then `tail`: two `rl_do_undo()` calls return 1,1 and leave `base` at point 4; without grouping, the same four inserts and two undos leave `baseAB` at point 6. The same probe's startup, pre-input, and event-hook stages insert `base`, then `AB` and `CD` inside `rl_begin_undo_group`/`rl_end_undo_group`, then one `rl_do_undo()`: each returns 4,2,2,1 and leaves `base` at point 4; without grouping, the same three inserts and one undo leave `baseAB` at point 6. Application undo records use the validated `register_undo_edit` inverse-edit operation, modeled on the guarded p6 standalone `UNDO_DELETE`/`UNDO_INSERT` record outcomes. |
| `rl_done` (acceptance) | `ReadLineSession::accept_line` immediately accepts the current bytes without keymap dispatch or consuming queued input/events; this is a Rust host operation, not a binding to `rl_done` | [sessions](readline/tests/session.rs) | Idle hooks request `EventEditor::accept_line` after the tick’s edits; during command dispatch, hooks queue `CommandEditor::accept_line`; host sessions accept immediately through `ReadLineSession::accept_line` at any point while active. |
| `rl_stuff_char`, `rl_pending_input` | `queue_input` on `Editor` between reads and as the shared `HookAccess::queue_input` in every hook per the map above (on `CommandEditor`, `HookEditor`, hence `StartupEditor`/`EventEditor`) | [command keys](readline/tests/command_keys.rs), [sessions](readline/tests/session.rs) | Raw bytes follow buffered input. Host sessions also receive events through `feed`. |
| `rl_read_key` | `CommandEditor::request_key` suspends later operations until `Hooks::on_command_key` receives one raw byte or EOF; this is a continuation, not a synchronous read | [application commands](readline/tests/command_keys.rs) | During command dispatch, `CommandEditor::request_key` suspends later operations; `on_command_key` runs when the requested raw byte or EOF arrives, before the command continuation resumes. Host sessions deliver it through `feed`/`poll`. |
| `rl_set_keyboard_input_timeout` | `HookAccess::set_event_hook_interval` (on `CommandEditor`, `HookEditor`, hence `StartupEditor`/`EventEditor`) changes the current read's idle callback interval and returns its previous value. | [idle clock](readline/src/editor/tests/signals.rs), [sessions](readline/tests/session.rs), [command keys](readline/tests/command_keys.rs) | `event_hook_interval()` reads the setting. `None` disables ticks; zero polls without sleeping. `keyseq-timeout` controls key fallback separately. |
| `rl_set_timeout`, `rl_clear_timeout`, `rl_timeout_remaining` | Per-editor persistent relative timeout plus per-read deadline APIs and `next_timeout`, not process-global C timeout state. | [sessions](readline/tests/session.rs) | `Editor::set_read_timeout` sets the persistent relative budget for subsequent reads and `Editor::clear_read_timeout` clears it (`Editor::read_timeout` reports it; the shared `HookAccess` setters/getters (on `CommandEditor`, `HookEditor`, hence `StartupEditor`/`EventEditor`) expose the same budget backed by `ActiveReadConfiguration`, and `ReadLineSession::with_configuration` can change it for the host). Blocking `Editor::read_line` and host `Editor::start_read_line` (including nested reads) sample that budget at read start unless an explicit `Editor::read_line_with_timeout` duration overrides it for that read only; the default remains no timeout. A persistent change from a bound command or any in-read hook preserves the active deadline and affects only later reads (see the [GNU timeout fixture](.github/scripts/readline-timeout-change.py)). The shared `HookAccess::timeout_remaining` reports the live line budget, zero when expired or `None` if unset. Only `ReadLineSession::set_deadline` changes the active host deadline. |
| `rl_num_chars_to_read` | No process-global counterpart: `HookAccess::set_exact_byte_count_limit` can set the exact per-read cutoff before replay/input; `Editor::read_line_with_exact_byte_count`, `Editor::start_read_line_with_exact_byte_count`, and `SuspendedReadLine::start_nested_read_line_with_exact_byte_count` also provide a per-read raw line-buffer-byte cutoff with bytewise default self-inserts; the pinned 8.3-p6 oracle accepts a partial UTF-8 scalar at the boundary and does not count a non-inserting `C-a`. A blocking hook can set or replace the active cutoff with the ordered `HookAccess::set_exact_byte_count_limit` operation (checked after queued operations, including requested-key and paged-completion continuations) and an active host session with `ReadLineSession::set_exact_byte_count_limit` (a lowered limit is observed before new host input when no command operations are suspended; a host change while a requested key or paged completion is suspended defers acceptance until that continuation and its queued operations finish); both keep the existing `Bytewise` semantics. The pinned 8.3-p6 cutoff-change probe ([C](.github/scripts/readline-num-chars-to-read-change.c), [driver](.github/scripts/readline-num-chars-to-read-change.py), [pinned build](.github/scripts/install-readline-oracle.sh)) with source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` changes the cutoff 2→4 from a bound command and accepts `61626364` (`abcd`); its terminal capture is only `cutoff> `. Existing `*_with_byte_count` APIs retain their complete-dispatch threshold behavior. Separately from that measured GNU outcome, the additional `*_with_char_count` APIs (`Editor::read_line_with_char_count`, `Editor::start_read_line_with_char_count`) keep the same complete-dispatch threshold but count characters of the line buffer, so they stop at whole-character boundaries rather than accepting a partial scalar as GNU does above: each valid UTF-8 scalar counts as one, each invalid byte counts as one, and an incomplete trailing sequence counts as one character; the `set_exact_char_count_limit` setters (`HookAccess` on every hook editor and `ReadLineSession`) set the same `Characterwise` limit with whole-character dispatch. | [sessions](readline/tests/session.rs), [hooks](readline/tests/hooks.rs), [pinned oracle](.github/scripts/readline-num-chars-to-read.py), [pinned change probe](.github/scripts/readline-num-chars-to-read-change.py) | Either startup hook can call `HookAccess::set_exact_byte_count_limit` before replay/input; the same setter updates it on an idle tick with the same continuation deferral as the host; during command dispatch and in other in-read hooks (input, timeout, signal, idle, completion and editing-moment hooks) hooks queue the same cutoff applied in operation order, and host sessions can update it while active; the `set_exact_char_count_limit` setters are callable at the same moments on the same editors. |
| `rl_executing_keyseq` | Raw `ReadLineSnapshot::executing_key_sequence` between dispatches; `CommandContext.key` exposes callback invocation bytes, including `b"x"` for an application command submitted by default `M-x` (not the full `ESC x` sequence) | [sessions](readline/tests/session.rs), [application commands](readline/tests/command_keys.rs) | During command dispatch, hooks receive invocation bytes in `CommandContext::key`; host sessions and `HookEditor::snapshot` expose the executing sequence in `ReadLineSnapshot`. |
| `rl_reparse_colors` | Sushline reads `LS_COLORS` from the process environment whenever it builds filename-match coloring, so a changed value affects the next listing without an explicit reparse call; there is no color cache to refresh. | [completion](readline/tests/completion.rs), [LS_COLORS fixtures](.github/scripts/readline-completion-export-stats.py) | `LS_COLORS` stays environment/user policy; applications change it through `std::env`, not an editor API. |
| `rl_numeric_arg`, `rl_explicit_arg` | `CommandContext.argument` carries the optional value into key-invoked commands, including through `execute-named-command` (`M-x <name>` reports `None`, `M-1 M-x <name>` reports `Some(1)`); these named application commands receive `b"x"` in `CommandContext.key` for default `M-x`. Commands run via `CommandEditor::invoke_application_command` and `Hooks::on_command_key` callbacks receive `None` and an empty key. `ReadLineSnapshot::runtime_flags` reports a pending argument. There is no separate GNU-style explicit-argument flag. | [application commands](readline/tests/command_keys.rs), [sessions](readline/tests/session.rs) | During command dispatch, hooks receive the optional numeric argument in `CommandContext`; `ReadLineSnapshot` reports only whether one is pending. |
| `rl_input_available_hook`, `rl_event_hook`, `rl_timeout_event_hook`, `rl_signal_event_hook` | `Hooks` callbacks with explicit event and deadline semantics | [hooks](readline/tests/hooks.rs), [sessions](readline/tests/session.rs), [signal dispatch](readline/src/editor/tests/signals.rs), [signals](readline/tests/signals.rs) | `input_available_hook` runs before dispatch of each nonempty input batch; `event_hook` runs when its sampled idle interval is due after ready input, signals, and deadlines; `timeout_event_hook` runs before key fallback or `TimedOut`; `signal_event_hook` runs before signal handling except for SIGINT. `EventEditor` exposes startup operations plus acceptance; `HookEditor` gives the remaining in-read hooks non-suspending operations per the map above, without acceptance or completion listing; exact byte cutoff changes queue in operation order like other `HookEditor` operations. Input delivery is not a readiness query. Signal hooks cannot veto handling. |
| `rl_save_state`, `rl_restore_state` | Single-use `SavedReadLineState` checkpoints for active-read semantics; `SuspendedReadLine` separately owns nested-read queues and terminal state | [sessions](readline/tests/session.rs) | Active host sessions expose save/restore tokens; blocking command hooks do not receive whole-read state tokens. |
| `rl_readline_state` | Typed `ReadLineSnapshot::runtime_flags`, plus the existing active mode, keymap, and pending-key views | [sessions](readline/tests/session.rs) | Host sessions expose `ReadLineRuntimeFlags` in `ReadLineSnapshot`; in-read hooks use `HookEditor::snapshot` per the map above; command hooks receive `CommandContext`. |

The rows describe Rust outcomes, not a C ABI or a numeric mirror of GNU's
internal state. Detailed timing, ownership, and behavioral boundaries follow in
the sections below.

### Read a line and identify the application (§2.1, §2.3)

`Config.application_name` selects the inputrc application identity. `Prompt` and
`Editor::read_line` provide the prompt and blocking read; `Editor::start_read_line`
starts the same editor-owned read for a host event loop. `ReadlineResult::Line`
returns the accepted raw bytes. Public tests: [session](readline/tests/session.rs),
[stream EOF](readline/tests/stream_eof.rs), and [hooks](readline/tests/hooks.rs).

The caller constructs an `Editor` with a `TerminalIo` backend and a
[`HistoryBackend`](history/src/backend.rs) implementation (the default is
[`History`](history/src/lib.rs)) for live history storage, navigation, and
expansion. The chosen backend participates in editing and nested reads; custom
backend persistence remains host-owned. There are no process-global streams or
editor state; this is the Rust-owned alternative to a C `readline()` call and its
`FILE *` streams. `TerminalIo` abstracts terminal input and output.
Both startup hooks use `StartupEditor` without terminal or direct editor
access. Its `snapshot()` lets `pre_input` inspect the draft left by `pre_prompt`. `Hooks::pre_prompt` can replace the prompt
and prepare the line before Sushline displays either. `Hooks::pre_input` can
make the same changes after display; the pinned prompt-redraw bytes above
refer to this second hook only.

The guarded GNU Readline 8.3-p6 hook-placement probe ([C](.github/scripts/readline-echo-area-message.c)
`msg-startup`, `msg-preinput`, `msg-idle`, `clear-preinput` and `clear-idle`
modes, [driver](.github/scripts/readline-echo-area-message.py),
[oracle](.github/scripts/install-readline-oracle.sh)) with source SHA-256
`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` pins
hook-placed echo-area controls under `TERM=dumb` and `LC_ALL=C` (both recorded
in the driver's JSON): each mode inserts line `ab` at point 1 from a hook,
uses prompt `P> ` and message text `MSG> `, and queues `X` plus CR with
`rl_stuff_char` from the same hook that shows or clears (the event hook for
the idle modes; the second tick for `clear-idle` after a report-only first
tick), with no explicit redisplay after the show or clear. `msg-startup`
emits `MSG> ab` twice including the initial render with no `P> ` visible;
`msg-preinput` emits `MSG> ab` once after the initial `P> ` render;
`msg-idle` emits `MSG> ab` once after the `P> ab` render; `clear-preinput`
and `clear-idle` each emit `MSG> ab` twice and then restore `P> ab` (the
pre-input hook clears in the former, the second event tick in the latter).
All five modes report point 1 at setup and accept `aXb` (hex `615862`).
Sushline batches changes on hook return rather than duplicating startup output.

The guarded GNU Readline 8.3-p6 redisplay-primitive probe
([C](.github/scripts/readline-redisplay-primitives.c),
[driver](.github/scripts/readline-redisplay-primitives.py), [pinned
build](.github/scripts/install-readline-oracle.sh)) with source SHA-256
`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` pins pipe
controls under `TERM=xterm` and `LC_ALL=C` (both recorded in the driver's
JSON): each mode brackets one of the startup, pre-input, or first idle hook
around a redisplay primitive and accepts the empty line with a stuffed LF.
From the startup hook, `rl_clear_visible_line` wrote CR, ESC `[K`, CR before
the `P> ` render; `rl_on_new_line` wrote nothing; `rl_crlf` wrote LF (Sushline
uses CRLF); `rl_forced_update_display` rendered an extra `P> ` inside the
hook. From the pre-input hook, after the initial `P> ` render, the same
primitives wrote CR, ESC `[K`, CR, nothing (identical to the no-op control,
trailing accept LF included), LF, and an extra `P> ` respectively. From
the first idle hook the bytes match the pre-input placements except that
`rl_clear_visible_line` and `rl_on_new_line` each render a fresh `P> `
when the event hook returns. With a reporting replacement
redisplay function, inserting `x`, forcing, setting `Q> `, inserting `x`, and
forcing again produced callback frames `P> |`, `P> |x`, `Q> |xx` in order and
accepted `xx`, while writing nothing to stdout. The startup hook is followed
by a redisplay callback for the initial render, while an idle tick is not
(only the initial frame precedes the first tick), as measured at 8.3-p6 by
this probe. Sushline retains its normal startup render but does not
unconditionally redraw after an idle tick. These are pipe byte claims plus
callback-report claims.

The guarded GNU Readline 8.3 patchlevel 6 save/restore probe ([C](.github/scripts/readline-save-restore-prompt.c), [driver](.github/scripts/readline-save-restore-prompt.py), [pinned build](.github/scripts/install-readline-oracle.sh)) with source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` checks patchlevel 6 and the exact pinned library path. Its `startup` mode saves `old> ` and sets `new> ` with `ab` at point 1 before the first display, so the terminal renders `new> ab`; its `preinput` mode performs the same setup after the initial `old> ` render without an explicit redisplay, so `new> ` never appears. In both modes the first event-hook tick restores the saved prompt with explicit `rl_on_new_line` and `rl_redisplay`, emitting `old> ab`, reports point 1 before and after, and accepts `aXb` after stuffed `X` and LF. This does not establish automatic redisplay or Rust-style hook-entry snapshot semantics in GNU Readline.

`Editor::read_line_already_prompted`,
`Editor::start_read_line_already_prompted`, and
`SuspendedReadLine::start_nested_read_line_already_prompted` provide a Rust-only
already-displayed-prompt mode. The caller prints the nonempty prompt's visible
form (for example, `prompt.visible()`) before starting the read and supplies the
same [`Prompt`](readline/src/prompt.rs); Sushline skips the initial prompt-only
render and retains it for editor-owned redisplay and geometry. Default read
methods still print the prompt, hooks never
write to the terminal, and `pre_prompt` remains distinct from `pre_input`.
`ReadLineSession::set_prompt` replaces and redraws the prompt during an active
event-loop read without consuming input or changing the editing state. Transient
editor prompts remain visible until dismissed, then redisplay uses the
replacement prompt.

`Editor::set_line_highlighter` is a separate opt-in embedding API. Its `Send`
callback receives raw line bytes and the current point as a byte offset, then
returns sorted, non-overlapping `HighlightSpan` ranges with ANSI SGR styles.
Valid UTF-8 scalar boundaries are kept whole, while invalid bytes remain
individually addressable. It may run
repeatedly during redraw and must not write to the terminal. Invalid span sets
are ignored, and no callback or spans leave default output unchanged. Sushline
emits the styles itself, preserving its ownership of terminal writes and cursor
geometry; applications provide syntax policy without a shell parser. Public
tests: [hooks](readline/tests/hooks.rs) and [session](readline/tests/session.rs).

`Editor::set_line_hinter` optionally supplies a `LineHint`: raw suffix bytes
and one ANSI SGR style. The `Send + 'static` callback receives the raw edit
line, byte point, and a read-only reference to the concrete history backend.
It may run repeatedly during redraw and must not write to the terminal. In
wrapped and horizontal display, Sushline draws the suffix after the line without changing
the buffer, point, mark, undo, or history. On submission, it removes the
preview from the final displayed line.
Hidden search and named-command lines do not show or offer a hint. Returning
`None`, an empty suffix, or an invalid SGR style leaves the line unadorned;
`Editor::clear_line_hinter` disables the callback. An application command can
queue `CommandEditor::accept_line_hint` to append the last drawn suffix as one
undoable edit, but only if the line bytes and point still match at execution.
This does not submit the line, and has no default binding.

The `erase-empty-line` boolean variable corresponds to GNU Readline 8.3's
C-level `rl_erase_empty_line` policy and defaults to `off`. Set it for an editor
through `Editor::variables_mut`; it is not an inputrc variable, so inputrc
diagnoses attempts to set it, and `bind -v`/`bind -V` omit it like GNU Readline.
When enabled, accepting an empty line through normal `accept-line` erases the
visible rendered prompt and display, leaving the cursor at the first visible row
rather than advancing below it. If the display is taller than the terminal,
offscreen scrollback rows remain and the erase does not scroll further; returned
bytes and empty-line history policy are unchanged. It does not apply to EOF,
other acceptance commands, custom `CommandOperation::AcceptLine`, or nonempty
lines. Public tests:
[session](readline/tests/session.rs).

### Variables and active-read state (§2.3)

`Config`, `Variables`, `Editor::variables`, `Editor::variables_mut`, and the
inputrc and `BindApi` interfaces configure each editor. While a read is active,
`ReadLineSession::snapshot` exposes raw line bytes, byte point, mark, effective
Emacs-or-vi editing mode, and the currently active `KeyMapName`, including
transitions between vi insert/command modes and a selected custom keymap.
It also exposes `pending_key_sequence` (raw bytes of a keymap prefix or
incomplete character awaiting input, empty otherwise) and
`executing_key_sequence` (raw bytes of the most recent binding dispatch, empty
until the first dispatch of the read). Neither includes synthetic Meta lookup
bytes or is decoded as UTF-8. Macro expansion and keyboard-macro replay update
the last dispatch in execution order; the keymap can change without clearing the
last dispatch. `runtime_flags` supplies typed Rust counterparts for the
application-meaningful states represented by GNU's `rl_readline_state`. It
reports the pending numeric argument, active keyboard-macro definition,
overwrite mode, pending vi motion and character-search arguments, incremental
or non-incremental search, and completion confirmation or pager prompt. Existing
`editing_mode`, `keymap`, and
key-sequence fields cover the corresponding mode and pending-key states.

`ReadLineSession::apply_edit` and `apply_edit_group` apply
[`Edit`](readline/src/hooks.rs) values to the line fields. Sessions and startup,
input, idle, timeout, signal, interactive completion and command hooks skip edits with all fields absent, including in groups.
An explicit value, even `mark: Some(None)` to clear the mark, still counts
as an edit. `CommandContext`
gives application commands the same read-only line state. The mode is separate
from the active keymap, which identifies vi insert versus command state. Public tests:
[variables](readline/tests/variables.rs),
[inputrc and binding](readline/tests/bind.rs), [session](readline/tests/session.rs),
and [editing](readline/tests/editing.rs).

`Variables` exposes per-editor values; unknown inputrc names and invalid
GNU-validated values are diagnosed rather than silently treated as supported.
The guarded p6 [bind oracle](readline/tests/bind_golden.rs) compares default
`bind -v` and `bind -V` output except for the two active-region color-variable
lines. Separate comparisons under the same inherited `TERM` check those
variables in both reusable (`bind -v`) and descriptive (`bind -V`) output, as
well as terminal-dependent defaults. The selected color lines are compared
without requiring a fixed count, so differing presence or values still fail.
These checks establish reported names and the compared defaults; selected
setting behaviors have their own public tests. The
Sushline-only `sushline-vi-registers` variable is an opt-in extension.
`Editor::variables` exposes configured values, not a numeric copy of GNU's
`rl_readline_state` bitmask. The typed snapshot exposes application-meaningful
states between input events; terminal, signal-handler, and synchronous
dispatch bookkeeping remains editor-owned.
`Editor::queue_input(&[u8])` appends raw bytes to that editor's pending input
between reads. A later read consumes them after already-buffered input and before
requesting more terminal input. Queueing does no terminal I/O, and an empty
slice has no effect. This is a per-editor Rust API, not a direct equivalent of
GNU Readline's `rl_pending_input` variable.

The pinned GNU Readline 8.3-p6 queue-order probe ([C](.github/scripts/readline-pre-input-hook.c) `stuff-startup`/`stuff-idle` modes, [driver](.github/scripts/readline-pre-input-hook.py), [pinned build](.github/scripts/install-readline-oracle.sh)) with source SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` checks the exact pinned library path in CI. Each mode queues `B` with `rl_stuff_char` before the read. `stuff-startup` queues `S` in the startup hook, then `P`, Ctrl-A, `>`, CR, `T`, CR in the pre-input hook, which still saw an empty line; the reads returned `>BSP` then `T`. `stuff-idle` queues `I`, Ctrl-A, `>`, CR, `T`, CR in the first idle-hook tick, which saw `B`; the reads returned `>BI` then `T`.
Sushline likewise dispatches queued bytes after both startup hooks or after
the idle hook returns. Completion dialogs can consume answers first; idle
acceptance takes precedence over replay of the remaining bytes.

There is no process-global `rl_num_chars_to_read`. The existing
`Editor::read_line_with_byte_count`, `Editor::start_read_line_with_byte_count`,
and `SuspendedReadLine::start_nested_read_line_with_byte_count` APIs retain a
one-shot threshold checked after complete key dispatch; they count raw line
buffer bytes, and a multibyte self-insert or other command may pass the count.
The separate `*_with_exact_byte_count` APIs check default self-inserts at raw
byte boundaries. GNU Readline 8.3-p6 accepted `e381` from a UTF-8 `あ` at limit
2, so this mode can return a partial scalar; `C-a` followed by `ab` at limit 2
accepted `6162`, showing non-inserting control keys do not count. The active
cutoff can also be set or replaced mid-read with the same bytewise semantics:
`HookAccess::set_exact_byte_count_limit` runs as an ordered command
operation and is checked after queued operations finish, while
`ReadLineSession::set_exact_byte_count_limit` updates an active host session;
with no command continuation suspended, a lowered limit is observed before new
host input; while an application-command continuation is suspended on a requested
key or paged completion, a host update defers acceptance until that continuation
and its queued operations finish.
The pinned
8.3-p6 cutoff-change probe with source SHA-256
`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` changes the
cutoff 2→4 from a bound command and accepts `61626364` (`abcd`); its terminal
capture is only `cutoff> `. Batch bytes after the cutoff remain queued for a
later read, while a command that inserts multiple bytes can still pass the
threshold. The `*_with_byte_count` and `*_with_exact_byte_count` per-read Rust APIs count line-buffer bytes, not Unicode characters or display columns, and are not a symbol-for-symbol C compatibility claim. The matching `*_with_char_count` APIs and `set_exact_char_count_limit` setters are additional editor-owned capabilities, not the measured GNU `rl_num_chars_to_read` outcome above: each valid UTF-8 scalar and invalid byte counts as one character, as does an incomplete trailing UTF-8 sequence, and a command that inserts multiple characters may pass the threshold. The guarded pinned Bash 5.3.0 oracle host ([driver](.github/scripts/bash-read-char-counts.py), [pinned build](.github/workflows/ci.yml)) with source SHA-256 `0d5cd86965f869a26cf64f4b71be7b96f90a3ba8b3d74e27e8e9d9d5550f31ba`, linked against the pinned Readline 8.3-p6 above, under a PTY with `LC_ALL=C.UTF-8`, `TERM=xterm` and `INPUTRC=/dev/null` sent `あ` (`e38182`) to `read -e -n 2` and `read -e -N 2`; both returned `e381` before another scalar was sent. Without `-e`, `-n 2` and `-N 2` waited for `い` and returned `e38182e38184`. All four modes waited after ASCII `a` and returned `6162` only after `b`. The non-`-e` outcomes show character counting for these valid-UTF-8 cases, while the `-e` outcomes inherit the pinned Readline bytewise cutoff above. Public tests: [session](readline/tests/session.rs); the guarded p6
observations are recorded by the [oracle fixture](.github/scripts/readline-num-chars-to-read.py)
and the [cutoff-change fixture](.github/scripts/readline-num-chars-to-read-change.py).

A host-driven session can set an absolute line deadline with
`ReadLineSession::set_deadline`. Blocking reads can use
`Editor::read_line_with_timeout` with a per-read relative duration that starts
before startup hooks and prompt rendering. `Editor::set_read_timeout` stores a
persistent relative budget for subsequent reads and
`Editor::clear_read_timeout` clears it
(`Editor::read_timeout` reports it); `ActiveReadConfiguration`,
`CommandEditor`, and `HookEditor` (hence `StartupEditor`/`EventEditor`) expose
the same methods, and `ReadLineSession::with_configuration` can change the
stored budget without touching the active deadline. Blocking `Editor::read_line`
and host `Editor::start_read_line` (including nested reads started from a
suspended session) sample that stored budget at read start; an explicit
`read_line_with_timeout` duration wins for its own read without changing the
stored setting. The default remains no timeout. In the pinned GNU Readline
8.3-p6 [PTY probe](.github/scripts/readline-timeout-change.py), a bound command
calling `rl_set_timeout(1, 0)` left the
active `readline` live (a line sent 1.5 s later was accepted) while the next
`readline` timed out; a bound command calling `rl_clear_timeout` left the
active 2 s deadline live (the read still timed out) but the next read accepted
a line after 2.5 s; and `rl_set_timeout(1, 0)`
from `rl_startup_hook` likewise left the active `readline` live. Sushline
matches this: persistent changes made from a bound command or any in-read hook
only affect later reads, and nested reads sample the stored budget fresh at
nested start while the suspended outer deadline keeps elapsing. The guarded
GNU Readline 8.3 patchlevel 6 probe
([C](.github/scripts/readline-timeout-startup-budget.c),
[driver](.github/scripts/readline-timeout-startup-budget.py),
[pinned build](.github/scripts/install-readline-oracle.sh)) with source SHA-256
`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` measures a 90 ms startup hook against a 50 ms `rl_set_timeout` budget,
with elapsed times timestamped in the probe at deadline setup: pre-input still
ran at 90 ms in every case. Ready terminal `x` LF fired
`rl_timeout_event_hook` and `readline` returned NULL with an empty draft; the
next read accepted the leftover `x`. Stuffing `x` LF inside the startup hook,
and stuffing it before the read, each accepted `x` with no timeout
notification. The blocking
[regression test](readline/src/editor/tests/signals.rs) uses a controlled clock.
Leading `Editor::queue_input` bytes and startup-hook input get this
exception, not buffered remainders, deferred terminal events, pending replay
or input newly queued during dispatch.
Both return `ReadlineResult::TimedOut` without accepting the line or adding it
to history, finalize the display below the prompt, and restore editor-owned
terminal state. A host-driven session preserves
a non-advisory event supplied on the call that observes expiration; the blocking
API similarly queues a non-advisory event returned after its deadline for the
next read. The explicit per-read Rust APIs do not expose process-global C
timeout state; the persistent editor setting is the Rust-owned counterpart to
that global.

`ReadLineSession::suspend` consumes an active session and returns a
`SuspendedReadLine` token while restoring the terminal. The host may run an
application-owned terminal action, such as an external process, then call
`resume` to redraw and continue the outer raw-byte line, point, mark,
keymap/mode, and history cursor. The library does not spawn that process or
parse its command line. The host can also start a second `ReadLineSession` on
the same editor; finish or drop that nested read before resuming. Suspension
finalizes the current display before the nested prompt; dropping a pending
nested session also finalizes its display before the outer prompt is redrawn,
while a completed nested read does not add an extra row. A pending completion
confirmation or pager prompt remains unadvanced and is redrawn on resume.
Pending input, macro replay, and events are isolated during the nested read
and restored ahead of its leftovers; history uses the same editor and auto-add
policy. Deadlines remain absolute while suspended. Dropping the token cancels
the outer read and restores its queued input. `SavedReadLineState` below is the
separate active-read checkpoint; this suspension token owns nested-read queues,
deadlines, terminal cleanup, and display geometry. Public regression tests are
in [session](readline/tests/session.rs) and [history](history/tests/history.rs).

`ReadLineSession::save_state`/`restore_state` use `SavedReadLineState` as the
Rust counterpart for saving and restoring active-read editor semantics. This
opaque, single-use, non-`Clone` token is bound to one editor and read generation
(including across suspension); a mismatch or an
ended session fails before mutation. Restore replaces the saved editor state,
keymap/mode, and history cursor, adjusting saved indexes if older history
entries were removed. It syncs persistent memories from the restored state,
clears the old frame using its rendered geometry, and redraws editor-owned
output with existing terminal cleanup on I/O failure. It does not snapshot or
rewrite input/event/macro queues, active deadlines, terminal modes, or screen
geometry, which remain owned by `SuspendedReadLine`, so
`save` → `suspend` → nested read → `resume` → `restore` preserves suspension's
input/event order while the token restores the outer line.

### Application commands, bindings, and keymaps (§2.2; §2.4.1–2.4.4)

`BindApi::bind_application_command` binds an application-owned command name;
`Hooks::on_command` receives that name and a read-only `CommandContext`
(including the invocation key and keymap), plus a `CommandEditor` to queue
edits, `message`, `ring_bell`, `list_completions`, `accept_line`,
`invoke_application_command`, `queue_input`, or `request_key`.
Operations apply in order and stop at acceptance, including across nested
commands. `HookAccess::queue_input` appends nonempty byte slices to the
same per-editor queue as `Editor::queue_input`. The editor processes these
bytes as ordinary input after any buffered bytes, including the rest of the
current batch, and before requesting more terminal input. Acceptance leaves
unconsumed bytes for the next read. An invocation runs before later operations.
A key request suspends
later operations until `Hooks::on_command_key` receives one raw input byte or
EOF and its operations run. A completion listing uses the current completion
hooks and the editor's default or custom display; a configured pager suspends
later operations until dismissed, but listing does not ask for confirmation.
Commands run via `CommandEditor::invoke_application_command` and key callbacks
see the current editing state with no numeric argument and an empty invocation
key. Commands run from `execute-named-command` keep an explicit prefix as
their numeric argument (`M-x <name>` reports `None`, `M-1 M-x <name>` reports
`Some(1)`). For the default `M-x` binding, Readline 8.3-p6 reports the final
invocation byte `x` (120), not the full `ESC x` sequence, so Sushline exposes
`b"x"` in `CommandContext.key`; this is distinct from nested programmatic
invocations and extra-key callbacks. EOF answers only the request; it is not
line EOF.
`Editor::read_line` uses its normal terminal driver, and `ReadLineSession`
reports the requesting name through `pending_command_key_request` and takes
input through `feed`. Subsequent bytes remain available for normal dispatch,
including bytes from macro replay. See the
[application-key tests](readline/tests/command_keys.rs).

Text edits are undoable but do not populate the kill ring. Application commands
are Rust hooks, not C function pointers, and do not access the terminal or
editor directly. `request_key` provides a continuation, not a synchronous
`rl_read_key` call. The shared `HookAccess::ring_bell` queues a bell through the
editor-owned output path and follows the effective `bell-style` and
`prefer-visible-bell` policy. `CommandEditor::list_completions` runs the existing
completion pipeline at its position in the operation chain without editing the
line or point; completion hooks receive the originating invocation key. Listing
uses the configured pager but skips the large-set confirmation. For blocking
commands, `HookAccess::set_message` and `clear_message` queue a transient
prompt-display message and its removal. Host-driven sessions expose the same
operations immediately. Sessions, command hooks, and in-read hooks per the map above share
an owned `SavedPrompt` value rather than a process-global prompt stack. The transient
message occupies Sushline's prompt display area and preserves the edit buffer.
The guarded GNU Readline 8.3-p6 PTY probe pins raw callback-stage bytes: a
no-redisplay `rl_message` emits
`b'\r\x1b[11@P6_ECHO_AREA_MARKER\x1b[C\x1b[C'`; `rl_redisplay` emits `b''`;
a forced update emits `b'P6_ECHO_AREA_MARKERab'`; and `rl_clear_message` plus
forced update emits
`b'\r\x1b[11Pprompt> \x1b[C\x1b[Cprompt> ab'`. Continued `cd` input is
accepted as `b'abcd'` (`61626364`). A separate multi-line prompt capture records
`b'BANNER\r\r\nprompt> '` initially, then
`b'ab\r\x1b[11@P6_ECHO_AREA_MARKER\x1b[C\x1b[C'` for the message,
`b'\r\x1b[11Pprompt> \x1b[C\x1b[CBANNER\r\r\nprompt> ab'` when cleared,
and accepts the same `b'abcd'`. The repository's terminal-screen model renders
the active-message capture as `BANNER` above `P6_ECHO_AREA_MARKERab`, with the
same row and cursor as Sushline. Applying the same model to p6's clear bytes
leaves `prompt> abBANNER` on the old row and draws another `prompt> ab` below;
Sushline instead clears the marker and restores the prompt below the banner.
A separate 20-column wrap run (single-line `prompt> `, 25 typed bytes, `rl_message`,
one more typed byte, `rl_clear_message` plus forced update) prints its stages as
`wrap_*_terminal_bytes` and requires the show/clear callbacks with accepted
`abcdefghijklmnopqrstuvwxyz`. Its message stage is `\x1b[A\r` plus the marker and the
full line, and its clear stage is `\x1b[A\x1b[A\rprompt> abcdefghijklm\x1b[6Pnopqrstuvwxyz`
with a `\r\n\r\x1b[K\x1b[A`, fourteen cursor-forward steps and forced
`prompt> abcdefghijklmnopqrstuvwxyz` continuation. The same screen model renders the
wrap message rows and cursor equal to Sushline (including the extra typed byte) and
renders p6's clear continuation by moving up one row and redrawing the forced
prompt and line from just past the existing `mnopqrstuvwxyz` on the second row, so
`prompt` follows it there and the rest splits as `> abcdefghijklmnopqr` and
`stuvwxyz` below the clean `prompt> abcdefghijkl`, while Sushline restores the
clean `prompt> abcdefghijkl` / `mnopqrstuvwxyz` at `(1, 14)` without the marker.
These are screen models of captured PTY bytes, not device observations, and cover the
two-line and wrapped prompt/message sequences above; the single-line prompt is
additionally pinned by the guarded bytes at the start of this paragraph. The below-line message
methods remain distinct from the transient prompt display.
Active history-search feedback takes display precedence while the message remains
stored and reappears when search ends. Restoring the prompt leaves the message
visible until it is cleared; `HookAccess::message` and
`ReadLineSession::write_message` remain permanent text posts below the line.

`Editor::create_keymap` and `Editor::copy_keymap` register editor-local maps
identified by `KeyMapName::Custom`. Use `Editor::bind_api_for_keymap` to
configure or inspect a map without selecting it and `Editor::select_keymap`
to make it the starting map for later reads. Copies preserve their source's
editing mode and explicit binds and unbinds. Vi transitions still use the
built-in insert and command maps within a read, without replacing the
selected default for the next read. `Editor::remove_keymap` releases a custom
map's bindings and frees its name for reuse. Removing a selected default or
retained runtime map switches that reference to the map's built-in base;
built-in and unknown maps are rejected. Maps and selections live only on the
owning editor; they are not serialized. This lifecycle is a Rust embedding API
capability, not a claim of GNU Readline behavioral parity.

`KeyMapName::parse`, inputrc, and `bind -m` still select built-in maps only.
Custom-map registration, selection, and removal are Rust APIs, not inputrc syntax.
`CommandContext` exposes the current command's invocation key, effective
Emacs-or-vi mode, and active keymap. Outside callbacks, `ReadLineSnapshot`
reports the last binding dispatched and the current map independently, as
described in [active-read state](#variables-and-active-read-state-23).
`BindApi::binding_for_key_sequence` returns the typed target
for a raw-byte key sequence, and `key_sequences_for_function` returns the sorted
raw sequences for a named function in the selected map. Both work with built-in
views and
editor-local custom maps; formatted `print` output remains available for
Readline-style diagnostics and inputrc text. `BindQuery::ListFunctionNames`
reports the GNU Readline 8.3-p6 `bind -l` names; the guarded p6
[bind oracle](readline/tests/bind_golden.rs) compares the complete list.
That comparison establishes the names available through this query, separate
from command behavior. Public tests: [binding](readline/tests/bind.rs),
[custom keymaps](readline/tests/custom_keymaps.rs), [application commands]
(readline/tests/editing.rs), and [hooks](readline/tests/hooks.rs).

### Application behavior and status output (§2.2; §2.4.10–2.4.11)

`Hooks::expand_history` uses the history library's built-in expansion by default;
`Hooks::expand_aliases`, `Hooks::expand_line`,
`Hooks::edit_and_execute`, and `Hooks::spell_correct` let the embedder provide
shell-specific behavior. `Hooks::shell_word_spans` and
`Hooks::shell_words` let embedders supply shell-aware word boundaries and words.
`Hooks::version`, `Hooks::tty_status`, and `Hooks::display_keyboard_macro`
provide application version and status text or custom macro-display text for
their named commands. `Hooks::expand_history`, `Hooks::expand_aliases`,
`Hooks::expand_line`, `Hooks::edit_and_execute`, `Hooks::version`,
`Hooks::display_keyboard_macro`, `Hooks::check_signals`, `Hooks::spell_correct`,
`Hooks::tty_status`, `Hooks::shell_word_spans` and `Hooks::shell_words` also
receive `&mut HookEditor` (after their context, line or byte arguments); an
explicit draft edit cancels the returned expansion, edit, display, correction,
status or word-boundary effect, while a signal
returned by `check_signals` is still handled after queued edits replay. The
resident history reaches `expand_history` through `HookAccess::history`, and the same backend is available to application commands and other in-read hooks through the shared `HookAccess::history`, and in a read through `ActiveReadConfiguration::history`
rather than a context field, so `HistoryExpansionContext` no longer carries
one.
The editor owns terminal output and redisplay; `Hooks::version` is not a runtime
query for the Readline library version. Public tests: [hooks](readline/tests/hooks.rs),
[history](readline/tests/history.rs), [editing](readline/tests/editing.rs), and
[completion](readline/tests/completion.rs).

Sushline provides editing mechanics and a history-expansion default, not a shell
runtime; the embedder supplies shell behavior and application status policy.

### Editing, undo, redisplay, and output (§2.4.5–2.4.7)

The editor owns the active line buffer, undo stack, and redisplay. Application
commands can queue `insert_text`, `apply_edit`, `apply_edit_group`, or `undo`
through `CommandEditor`. Hosts can apply edits or groups between input events
through `ReadLineSession`. A group applies its edits in order as one operation;
one built-in undo reverses its net text change without undoing neighboring
edits. Point/mark-only changes or other groups with no net text change add no
undo record. Host edits redraw synchronously without reading input or running
hooks. They cancel stale partial commands, searches, completion state, and key
deadlines, clear vi replace-backspace history without leaving replace mode,
and rebase buffered bracketed paste at the edited point.

`CommandContext::undo_list` and `ReadLineSnapshot::undo_list` borrow committed
`UndoRecord`s, oldest first and next to undo last. Each describes a raw-byte
start offset, bytes restored and removed, and an optional restored point.
Pending coalesced edits may be absent. GNU Readline 8.3-p6's pinned public
header defines four `undo_code` data kinds (`UNDO_DELETE`, `UNDO_INSERT`,
`UNDO_BEGIN`, `UNDO_END`) and an `rl_add_undo` signature carrying offsets and
text; it exposes no `UNDO_CODE` callback variant. A guarded p6 probe registers
`DELETE` for `X` at `[1, 2)` on a prepared `ab` line; `rl_do_undo` inserts the
saved text, producing `aXb` at point 2, and accepts `aXb`. It registers
`INSERT` at `[1, 2)` on a prepared `aXb` line; undo removes the inserted byte,
producing `ab` at point 1, and accepts `ab`. Both record lists are empty after
undo. These measurements establish record data and edit results; they do not imply
a need for public raw-record mutation. Sushline keeps its undo list
editor-owned, while application commands can produce undoable text changes
with `insert_text`, `apply_edit`, and `apply_edit_group`. A validated
application-owned inverse edit (`register_undo_edit` queued on `CommandEditor`,
`StartupEditor` or `EventEditor`, or validated immediately on `ReadLineSession`) adds one undo boundary without changing line or point at
registration or exposing the stack. Undo still uses the effective editing
mode and configured bell policy. Grouped edits on recalled history retain
their undo boundary when recalled again, with normal vi point clamping. See
[application-command](readline/tests/command_keys.rs) and
[session](readline/tests/session.rs) tests.

`Hooks::display_completion_matches` can replace the built-in match-list
confirmation, layout, and pagination (`None` keeps those defaults).
`HookAccess::message` and
`ReadLineSession::write_message` post UTF-8 text below the rendered line and
redraw it without advancing input (the session appends CRLF). `HookAccess::set_message`/`clear_message` and the matching
session methods instead control a temporary message displayed in place of the
prompt; saved prompt tokens are owned values and restore only the application
prompt. Public tests:
[editing](readline/tests/editing.rs), [session](readline/tests/session.rs),
[completion](readline/tests/completion.rs), and [hooks](readline/tests/hooks.rs).

`HookAccess::clear_visible_line`,
`HookAccess::on_new_line`, `HookAccess::force_display_update`, and
`HookAccess::crlf` queue those operations in every hook per the map above (on `CommandEditor`, `HookEditor`, hence `StartupEditor`/`EventEditor`). The
equivalent `ReadLineSession` methods apply immediately between host events, so the host can
clear the edit display, write to the same terminal, reset geometry, and redraw
without an intervening editor render. An active resize, forced redraw, or state
restore redraws the completion confirmation or current completion page and
pager prompt without advancing the pager. These operations preserve the buffer:
clear-and-redraw uses the configured backend, while `crlf` emits CRLF and starts
a new display frame. Normal post-command redisplay may follow a queued update.
`HookAccess::message` and `ReadLineSession::write_message` remain the
editor-owned path for posting text below the line; command hooks receive no raw
terminal writer. Public tests: [command keys](readline/tests/command_keys.rs)
and [session](readline/tests/session.rs).

### Input events, terminal management, and signals (§2.4.8–2.4.12; §2.5)

`Editor::read_line` drives `TerminalIo::read_event`; a `ReadLineSession` instead
accepts host-supplied `TerminalEvent`s through `feed` and can be advanced with
`poll`. The host owns wakeups and scheduling for session timers. `TerminalIo`
provides a replaceable terminal backend, while `TerminalEvent`, `SigintPolicy`,
and `Hooks::check_signals` represent terminal events and host signal policy.
For literal TABs in ordinary or host-supplied prompts, redisplay uses
`TerminalIo::tab_stop_interval` for row and cursor geometry, defaulting to
8-column stops and clamping an out-of-range stop to the right margin; custom
backends can override the interval. Literal carriage returns reset the
redisplay cursor column according to terminal output, without changing the
logical `Prompt::width()` contract. `Prompt::width()` remains a logical count,
so prompts using irregular tab stops should expand those tabs to spaces. Search
prompts retain their separate rendering rules.
Public tests:
[session](readline/tests/session.rs) and
[signals](readline/tests/signals.rs); [`TerminalIo`](readline/src/terminal.rs)
defines the backend contract.
A runnable API shape is shown in the
[README host-driven session example](README.md#host-driven-line-sessions).

GNU's `rl_input_available_hook` answers a readiness query about the current
input source (`readline.h`); its call count is not a delivery contract.
The [GNU probes](.github/workflows/ci.yml) return the result of polling
the input stream, including a case that installs the hook before input.
`Hooks::input_available_hook` instead receives `&mut HookEditor` immediately
before dispatch of each nonempty `TerminalEvent::Bytes` batch, including
queued input, host-fed input and tails delivered on a later read. Empty byte
events, timeouts, wakeups and internal macro replay do not trigger it.
The hook can inspect the entry snapshot, configure dispatch and queue edits
before the first byte. It cannot consume or replace input, report readiness,
perform direct terminal I/O, request acceptance or pause for completion; an
exact byte cutoff queues in operation order like other `HookEditor`
operations. Edits reaching the existing cutoff leave unused bytes for the
next read, respecting suspended continuations. `queue_input` follows buffered
bytes and cannot extend the startup deadline exception.

`Hooks::event_hook` is the separate Rust counterpart to `rl_event_hook`, not a C
timing guarantee. It can run with no input: the editor calls it synchronously
when idle and due, after queued input, signals, and editor deadlines.
Its `EventEditor` can queue raw input or undoable edits, replace the prompt, set or clear a message, set the exact
byte cutoff, configure bindings and variables, select the dispatch map and
request acceptance. The guarded Readline 8.3-p6 [probe](.github/scripts/readline-pre-input-hook.c)
and [driver](.github/scripts/readline-pre-input-hook.py) cover `event` (display
`event> idle` before input, then accept `idleQQab` after the new Ctrl-A
binding and `ab` plus newline) and `event-done` (`rl_done` accepts `idle`
without input). The [Rust tests](readline/tests/session.rs) check those
outcomes, not identical terminal bytes or callback counts. Rust replaces
line bytes via `apply_edit`, not a mutable global line buffer.
`rl_set_keyboard_input_timeout` maps to `set_event_hook_interval` on both
`HookEditor` and `CommandEditor`, returning the previous `Option<Duration>`
rather than integer microseconds. Commands and their extra-key continuations
share this setting with the other hooks on the same read.
The [clock test](readline/src/editor/tests/signals.rs) models the observed GNU
20 ms → zero → 30 ms changes inside idle callbacks: zero checks ready input
without sleeping before another tick. Rust keeps the setting per read, not
global. `Hooks::event_hook_interval` supplies the initial value once after
startup unless overridden by a startup hook. `None` (default) disables ticks.
Blocking reads wake for
this timer even without a read deadline; sessions schedule `poll` via
`next_timeout` after feeding ready terminal events. No hook runs while a read
is suspended; delayed ticks coalesce, and the interval restarts on callback
return. `ReadLineSession::feed` and `poll` cover the C callback interface
with editor-owned session cleanup; there is no separate `rl_callback_sigcleanup`.

`Hooks::timeout_event_hook(TimeoutEvent::ReadDeadline, editor)` runs before
final display cleanup. The guarded GNU Readline 8.3 patchlevel 6 probe
([C](.github/scripts/readline-timeout-hook-draft.c),
[driver](.github/scripts/readline-timeout-hook-draft.py),
[pinned build](.github/scripts/install-readline-oracle.sh)) with source
SHA-256 `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` measures the deadline moment with a draft present: the
`rl_timeout_event_hook` fired by `rl_set_timeout` expiry (the probe
timestamps the hook against its own deadline setup and the driver asserts at
least 1.5 seconds elapsed, not an idle tick) saw `draft`
at point 4,
`rl_insert_text("!")` returned 1 leaving `draf!t` at point 5 (redisplayed
before return), `readline` still returned NULL, and the next read began
with an empty line at point 0. Sushline queues that edit on `&mut HookEditor`
and redraws on return; `snapshot()` retains the hook-entry values. The
result stays `TimedOut`. Sushline also calls the hook for `TimeoutEvent::KeySequence`
with the pending prefix visible before fallback. This is a Rust extension;
only `ReadDeadline` fires when both are due.
`next_timeout` returns zero for pending macro replay, input, or events, otherwise the wait
until the nearest of those deadlines and the idle tick. An
idle tick or signal polling wait is not a timeout notification, and a terminal
timeout event is advisory until an editor deadline is due.
`Hooks::signal_event_hook` is Sushline's signal notification analogous to
`rl_signal_event_hook`. Signal catching itself is per-backend policy:
`rl_catch_signals` and `rl_catch_sigwinch` map to `TerminalIo::set_catch_signals`
and `TerminalIo::set_catch_sigwinch` (both default on), and the interrupt
display below corresponds to `rl_echo_signal_char` under
`echo-control-characters`. For `TerminalEvent::Signal` and signals returned by
`Hooks::check_signals`, it runs before handling except for `SIGINT`, which follows
the interrupt path without invoking the hook. The built-in Unix backend reports
caught `SIGWINCH` as `TerminalEvent::SignalResize` after chaining the saved OS
action in signal context; while handling that event, the editor invokes the
hook once before applying the new dimensions. A guarded direct-library probe
against Readline 8.3 patch level 6 source SHA-256
`fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc` recorded
one `rl_signal_event_hook(SIGWINCH)` call for one controlled signal using the
exact-cache realpath. The saved `SIGWINCH` action remains chained once with its
explicit mask, `SIG_IGN` is preserved, and the resize is not re-raised. In a
separate bounded PTY child, the same pinned probe observed one controlled
`SIGINT` (number 2) and zero `rl_signal_event_hook` calls during five idle ticks;
the driver then set `rl_done`, and `readline()` returned a non-null empty line
(empty `result_hex`) with terminal capture `signal> ^C\r\n`. This is an
observation of that probe setup, not a general claim about other SIGINT
configurations or callback timing. An ordinary `TerminalEvent::Resize` —
including host-fed resizes and Windows console buffer-size notifications — never
invokes signal hooks. Sushline passes `&mut HookEditor` after the signal
number and replays queued changes synchronously before handling. Even if
replay fails, the editor still handles the signal or applies the resize.

Interrupt display follows `echo-control-characters` (default `on`): Sushline
emits the visible `^C` only when the setting is `on`, while line cleanup,
prompt restoration, and the terminating newline are unchanged. Quoted-inserted
controls still render caret-visible independent of that setting. The paired
PTY oracle guards the `on`/`off` `^C` presence with the accepted `ok` command.

`TerminalIo::size` reports geometry, `TerminalEvent::Resize` carries ordinary
backend sizes, and `TerminalEvent::SignalResize` carries a resize the built-in
Unix backend observed via a caught `SIGWINCH` (signal number plus dimensions).
`Editor::set_screen_size` overrides layout dimensions for future reads,
including completion lists and already-displayed-prompt handoffs;
`ReadLineSession::set_screen_size` changes and redraws an active read, while
`ReadLineSession::resize_terminal` re-queries the backend, clears the override,
and redraws. During completion confirmation or paging, either active-read API
redraws the pending prompt without consuming its answer or resetting the
remaining page position; paired regressions exercise both APIs in both modes in
[session](readline/tests/session.rs). A backend resize event (ordinary or
signal-origin) also replaces the override. These methods
control editor layout, not physical terminal dimensions; zero rows and columns
are normalized independently. `Editor::resize_terminal` clears an override and
returns the usable backend dimensions for the next read. The editor owns
redisplay; each backend owns raw-mode setup and cleanup; there are no public
`prep_terminal`/`deprep_terminal` calls. A custom `TerminalIo` can supply
application-specific terminal behavior
without exposing terminal writes to editing hooks. A session is not a `Future`:
the host schedules polling and input, there is no GNU callback-timing guarantee,
and an I/O error ends the read with terminal cleanup. Windows behavior is
covered by the selected native terminal checks.

### Completion customization (§2.6)

`Hooks::complete` and `Hooks::default_complete` use `CompletionRequest`,
`CompletionResponse`, and `CompletionOptions` for programmable and
application-default candidates. Both receive `&mut HookEditor` after the
request. Operations replay on return, including on `bashdefault`. An explicit
edit (even moving point) clears retry and menu state and stops further fallback,
filtering, insertion, listing and export. Feedback and configuration alone do
not consume the request. Options cover filename quoting
(`filenames`, `fullquote`, `noquote`), append and suppress policy, including
per-response `suppress_quote` (false by default) for generated closing quotes,
replacement/filter affixes, fallback controls, sorting (`nosort`), the `action`
(`CompletionAction::Replace` or `CompletionAction::DisplayOnly`), and duplicate
retention. `preserve_duplicates` defaults to false, so duplicate replacements
are removed. A response may supply a raw-byte `common_prefix` for insertion, list decoration or
abbreviation, brace completion, and exported matches. It is used only when candidates exist
and all replacements share it; an invalid override falls back to the derived
prefix, while `Some(empty)` suppresses common-prefix insertion. Public tests:
[completion](readline/tests/completion.rs), [hooks](readline/tests/hooks.rs), and
[session](readline/tests/session.rs).

`Hooks::command_names`, `Hooks::user_names`, `Hooks::host_names`, and
`Hooks::variable_names` supply their completion sources; each receives
`&mut HookEditor<'_>` as its final argument, and an explicit draft edit cancels
the surrounding completion.
`Hooks::named_command_names` supplies names to the `execute-named-command`
prompt and likewise receives `&mut HookEditor<'_>`; an explicit edit cancels
prompt completion or name resolution. `Hooks::dequote_completion_word` receives the original Bash-dequoted
`CompletionContext` with `CompletionWordScope::Application` once per newly
generated regular completion. Built-in filename fallback reuses the
`Application` result only when the full pre-hook filename and application
`CompletionContext`s compare equal, including the `word` bytes. Equal byte
offsets (`word_start` and `word_end`) alone are insufficient. Otherwise, when
filesystem lookup is used, the hook receives the filename context with
`CompletionWordScope::Filename`. Windows-native filename dequoting can preserve
a backslash that Bash dequoting removes from the application word (for example,
`dir\mat` versus `dirmat`), so equal-offset contexts can receive `Application`
then `Filename` calls. `None` keeps the corresponding Bash-dequoted or
platform-native word. The filename result is cached for the request, including
`plusdirs`. Feedback and configuration preserve the result in either scope.
`Hooks::rewrite_completion_word` receives `&mut HookEditor`
after the context. An explicit edit cancels lookup before any provider runs;
feedback and configuration alone allow it to proceed. The return changes only the
word used by `Hooks::complete`, `Hooks::default_complete`, and
`Hooks::filter_completion_candidates`; it does not affect filename lookup.
Neither substitution changes the raw line, byte offsets, key, completion type, quote
metadata, or the context given to `Hooks::quote_completion`. The editor still
controls replacement and quoting. Cycling a saved menu and raw-prefix
dynamic-history completion bypass both hooks.

Candidate filtering runs after fallback and completion-option rewriting but
before configured sorting and duplicate handling, display, or insertion; it
also filters built-in filename, dynamic-history, and `dabbrev-expand` matches.
The filter receives `&mut HookEditor` after the candidate vector. Operations
replay before the editor uses the matches. An explicit edit discards them,
while feedback and configuration alone preserve normal processing.
`CompletionOptions::nosort` preserves post-filter order, and
`CompletionOptions::preserve_duplicates` retains duplicate replacements;
defaults sort candidates and remove duplicate replacements.
`Hooks::select_completion_candidate` may select one finalized index with
`CompletionPickerContext` (candidates, raw line, byte
point, matched word, requested completion type) before any common-prefix
mutation for multi-candidate regular completion and before listing for
`Possible*`/`GlobListExpansions` and list-completions operations, using the
original edit state. Operations queued through its `&mut HookEditor` replay
before index validation. Feedback and configuration allow selection; an edit
(even moving point) clears retry and menu state and skips both selection and
default insertion or listing. Without edits, `None` keeps the normal common-prefix or list behavior,
including any `Hooks::display_completion_matches` text override. A valid
`Some` index is inserted through the normal insertion and quoting path by
cloning the response with only that candidate and preserving options and
filename metadata, so `Hooks::quote_completion` and filename quoting still
run; list types map to the corresponding normal insertion type. The picker is
skipped for `DisplayOnly` responses and menu cycling, and an out-of-range
index rings the bell and falls back to the normal behavior. Other hooks quote
with `Hooks::quote_completion`, expand globs with `Hooks::glob_expand` (which receives `&mut HookEditor` after the pattern; an explicit draft edit cancels the glob insertion), and
replace the match-list display with `Hooks::display_completion_matches`, which
cannot modify candidates or select a replacement. Explicit edits invalidate
pending menu insertion and saved completion state. The guarded GNU Readline 8.3 p6 probe ([C](.github/scripts/readline-completion-display-matches.c),
[driver](.github/scripts/readline-completion-display-matches.py),
[installer](.github/scripts/install-readline-oracle.sh)) records the GNU display
hook input for an out-of-order/duplicate generator and checks that the accepted
input is unchanged. It guards the exact 8.3 p6 build marker and makes no
sorting or deduplication claim until measured.

Built-in filename completion has independent, opt-in rewrites. Each returns
`None` to keep its input unchanged. Application-provided candidates bypass
these hooks; built-in filename fallback still uses them:

- `Hooks::rewrite_filename_lookup_word` receives the platform's dequoted
  filename word or the bytes supplied by `Hooks::dequote_completion_word` for
  the filename context. The selected quote delimiter (`None` when unquoted)
  and `&mut HookEditor` follow the word before directory selection. After
  `glob_expand` declines a non-pattern, this hook instead receives the original
  word with no delimiter or filename-scope dequoting. Its return changes only lookup,
  not the request, source range, quote metadata, or typed directory spelling in
  results.
- `Hooks::rewrite_filename_directory` receives the directory selected after
  lookup-word rewriting, tilde handling, and platform path splitting. It is the
  lookup-only counterpart to `rl_directory_rewrite_hook`: enumeration uses
  the alternate directory without changing the output prefix.
- `Hooks::rewrite_filename_display_directory` receives the original dequoted,
  display-side directory prefix after tilde handling and platform splitting.
  Any returned prefix is used verbatim, including separators, for replacement
  and export. Basename labels and discovered kinds are retained even if the
  output path does not exist. The stat-path hook sees the resulting spelling
  and can override classification only. This covers the output-spelling role
  of GNU Readline's `rl_directory_completion_hook`, not its lookup behavior.
- `Hooks::rewrite_filename_prefix` receives the resulting basename prefix.
  This is the narrow counterpart to `rl_completion_rewrite_hook`.
- `Hooks::rewrite_filename_entry` receives raw filesystem basenames, including
  `.` and `..`, before hidden-file filtering and prefix matching. The returned
  spelling is used for comparison, display, export, and insertion. A rewritten
  basename classifies from the visible spelling by default for directory
  insertion, listing slashes, and `visible-stats`; an unrewritten basename
  keeps its cached kind and `rewrite_filename_stat_path` can override either
  case. The [pinned Readline 8.3 fixture](.github/scripts/readline-completion-rewrite.py)
  verifies this pre-comparison rewrite, including a non-UTF-8 basename and a
  hidden entry rewritten to a visible one. The [pinned Readline 8.3-p6 entry
  fixture](.github/scripts/readline-completion-rewrite-entry.py) pins the
  measured default for a missing alias (`real-dir` to `alias-dir`): no
  insertion slash, no export slash, and no listing slash on both
  implementations.

Candidate kinds classify application-provided rows; they do not provide
paths or stat metadata or change the built-in lookup or metadata pipeline.
`Hooks::completion_quote_state` can supply raw-byte quoted ranges and the
application parser's `quote_character`/`found_quote` metadata for a completion
line and point. Valid ranges are sorted, nonempty, non-overlapping half-open
byte offsets into the raw line; an empty list marks no positions quoted by
that state, and an invalid state is ignored in full. The state is exposed in
`CompletionContext::quoted_ranges`; its metadata is in that
context, and `quote_character` also reaches `Hooks::quote_completion`. It
supplies state, not a parser: the embedder remains responsible for understanding
its shell syntax.

Completion word selection uses raw bytes. `Hooks::completion_word_breaks`
defaults to space, tab, and newline. `Hooks::completion_quote_characters`
replaces the default apostrophe and double-quote delimiters for boundary
selection only; an empty set disables them. With no valid quote state, a
configured break can be suppressed at a raw-line position by
`Hooks::completion_word_break_is_quoted`. A valid `completion_quote_state`
replaces that callback's answers when the scanner checks ordinary completion
breaks; the existing quote-delimiter scan and backslash rules remain active.
`completion_quote_characters` configures delimiters, and the callback remains
active for dynamic-history, spell-correction, and editing paths.
`Hooks::completion_special_prefixes` defaults to no retention. It
includes only the immediately preceding byte that actually split the word, if
that byte is in both the word-break and special-prefix sets. The replacement
range then includes that byte and the callback word retains it as-is. These
policies also apply to Windows native filename bounds, without changing their
native separator rules. Editing and shell-word boundaries are independent.

`CompletionContext::quote_character` and `found_quote` come from the built-in
parser unless a valid application quote state supplies them. The state does
not dequote bytes; `Hooks::dequote_completion_word` remains the whole-word
mechanism for supplying decoded bytes and can use the raw quoted ranges and
metadata in its context. No shell parser is included, and no general per-byte
dequoting transform is applied by Sushline. Selected GNU Bash 5.3 fixtures
validate the built-in shell rules, not parity for application-defined syntax.

`Hooks::filename_quote_characters` adds raw bytes to the shell backslash escapes
used by the unquoted filename fallback; `None` adds none. It applies only to
filename candidates with filename quoting enabled. Quoted spellings and the
existing single-quoted spelling for filenames with line feeds are unchanged.
`Hooks::quote_completion` can still override the built-in replacement spelling.

### History-interface crosswalk

Reference: [GNU History 8.3 manual](https://tiswww.case.edu/php/chet/readline/history.html).
This map groups the main `history.h` functions by application task; it is not
symbol-for-symbol. A `History` value replaces GNU's process-global list, entries
are borrowed from it, and the Rust API preserves bytes rather than C strings.

| GNU History need | Rust outcome | Public evidence | Difference |
| --- | --- | --- | --- |
| `using_history`, `history_get_history_state`, `history_set_history_state`, `history_base`, `history_length`, `history_offset` | One `History` value owns the list and cursor: `reset_cursor` moves to the unsaved end like `using_history`, and each read resets the cursor to the unsaved end at read start; `History::new` constructs a new empty list; `state`, `set_state`, `where_history`, and `len` expose per-instance state. `HistoryState` reports offset/length/size/stifled; `cursor_state`/`restore_cursor_state` save and restore navigation plus the stashed draft. | [history](history/tests/history.rs), [state](history/src/lib.rs) | GNU process-global state still has no direct equivalent; `history_base` is exposed per instance through `History::event_base` or `HistoryBackend::event_base`. Positions are zero-based and entries remain owned by the existing `History`. Unlike GNU `HISTORY_STATE`, `HistoryState` contains no entry array: `set_state` restores cursor/cap metadata but cannot replace or transfer the list. |
| `add_history`, `add_history_time`, `remove_history`, `replace_history_entry`, `clear_history` | `push`/`push_bytes`, `add_time`/`add_time_bytes`, `remove`, `replace`/`replace_bytes`, `clear`. | [history](history/tests/history.rs), [entries](history/src/lib.rs) | Empty lines are added like GNU; byte variants preserve invalid UTF-8. `replace` accepts UTF-8 text; `replace_bytes` accepts raw line bytes, and both return the previous owned `HistoryEntry`. The pinned invalid-UTF-8 replacement fixture confirms GNU preserves `78 ff 79`; there is no opaque `histdata_t`. |
| `history_list`, `history_get`, `history_get_time`, `history_total_bytes`, `where_history`, `current_history`, `history_set_pos`, `previous_history`, `next_history` | `entries`, `get`/`get_1_based_entry` (resident ordinals), `HistoryBackend::get_event_entry` (absolute GNU event number), `History::event_base`/`HistoryBackend::event_base`, `HistoryEntry::gnu_timestamp_seconds`, `total_bytes`, `where_history`, `current_history`, `set_pos`, `previous_history`, and `next_history`. Interactive draft-preserving navigation is available separately through `navigate_bytes`/`beginning_bytes`/`end_bytes`. | [history](history/tests/history.rs), [events](history/tests/backend.rs), [entries](history/src/lib.rs) | `history_get` takes an absolute event number and resolves it against `history_base`; use `get_event_entry`, which preserves the same numbering (capped append eviction advances the base; pinned length-limit, explicit-removal, and stifle-after-add cases leave it unchanged, while clearing restarts at 1). The exact-p6 GNU [import oracle](.github/scripts/history-import-cursor.expected) records the reference result with stifling active during import: under cap 2, a full import of four records into an empty history yields `history_base` 3, while `read_history_range(0, 3)` imports three records and yields base 2; starting with three old entries gives bases 5 and 4, respectively. `History::event_base()` and `HistoryBackend::event_base()` expose the current absolute-number base so callers can label resident entries with checked addition; they return `None` only when the next number is unrepresentable. `get` is zero-based and `get_1_based_entry` is a resident 1-based ordinal; neither tracks the event base. `gnu_timestamp_seconds(comment_char)` returns zero as GNU does when the time is absent or the explicit marker does not match; `timestamp_seconds` is the distinguishing `Option` view for the default `#` marker. There is no NULL-terminated pointer array. GNU `history_total_bytes` counts C-string bytes through the first NUL; `total_bytes` sums complete stored line and timestamp byte vectors, including embedded NULs. The direct previous/next methods return borrowed entries and match GNU boundary results in the pinned cases; interactive `navigate_bytes` instead returns owned line bytes and restores the saved draft when moving forward past the newest entry. |
| `stifle_history`, `unstifle_history`, `history_is_stifled`, `history_max_entries` | `stifle`, `unstifle`, `is_stifled`, `max_entries`. | [history](history/tests/history.rs), [stifling](history/src/lib.rs) | `unstifle` returns `Option<usize>` rather than GNU’s int; it distinguishes `Some(0)` for a zero-entry cap (the pinned GNU case returns 0). The cap is per `History`, not a process variable. |
| `history_search`, `history_search_prefix`, `history_search_pos` | `history_search_bytes`/`history_search_bytes_with_case`, `history_search_prefix`/`history_search_prefix_bytes`, `history_search_pos`/`history_search_pos_bytes`; `HistorySearchMatch` carries entry index, byte offset and line. | [search tests](history/tests/history.rs), [search API](history/src/lib.rs) | The `_bytes` variants accept arbitrary byte needles, including invalid UTF-8 and embedded NULs; the `&str` forms remain for UTF-8 callers. Unlike these byte APIs, GNU search operands are C strings and stop at the first NUL; the pinned `alpha\0suffix` case searches `alpha` in GNU, so callers can pass that prefix to reproduce it. `history_search_pos` includes its start position in both directions; at one-past-end, backward search starts at the newest entry and forward search has no candidates. In pinned beyond-end cases, an out-of-range position falls back to the current cursor without moving it. Case-insensitive matching is an explicit ASCII-only option. |
| `read_history`, `read_history_range`, `write_history`, `append_history`, `history_truncate_file` | `History::load_file`/`load_file_range` append to an existing list; capped full-file loads retain a suffix while preserving event-base and cursor-state results of a full parse/import. `read_file`/`read_file_range` construct a separate `History`; `write_file`, `append_last_to_file` (GNU `append_history` count form), `append_file` (start-index form), `truncate_file`, plus default-file helpers (`read_default_file_with_home_unset_policy`/`load_default_file_with_home_unset_policy` and their `*_with_options_and_home_unset_policy` variants) and other option-taking variants. | [files](history/tests/history.rs), [file API and capped-load parity test](history/src/file.rs) | Results are `io::Result`, not errno ints. In-place `load_file` and `load_file_range` restore the prior numeric cursor offset; pinned stifled imports can keep offset 3 at length 2 with no current entry. On Unix with `HOME` unset, `read_default_file()` defaults to `./.history`; `HistoryHomeUnsetPolicy::NoFile` matches only the pinned GNU `read_history(NULL)` case. The `*_with_options_and_home_unset_policy` methods compose that path decision with `HistoryReadOptions`; `NoFile` returns an empty history or leaves a loaded history unchanged, while a present-empty `HOME` still selects `.history`. `HistoryReadOptions::nul_policy` defaults to `HistoryNulPolicy::Preserve`; `HistoryNulPolicy::TruncateAtNul` matches the pinned full-read `one\nignored\0tail\n` case, while both policies discard that unfinished line without the final LF. `append_last_to_file(path, nelements)` uses GNU's trailing count; `append_file(path, from)` uses a zero-based resident start. `HistoryAppendOptions::create_missing` defaults to `true`; `false` matches only the pinned GNU count-0/count-1 missing-path failures. Appends coordinate Sushline writers only; `sync_data` is explicit. Full writes and truncation use atomic replacement. On Unix, full writes follow symlinks; when the target is an existing regular file, the default replaces it with mode `0600`. `preserve_symlink_target_mode=true` keeps an existing regular symlink target's mode, matching the pinned GNU `0644` case; it has no effect on direct or missing paths. Pinned truncation counts physical LF lines (including blank and timestamp records): nonzero limits retain an unterminated tail; the pinned no-LF fixture is emptied at limit zero and preserved at limit one. Forward `FROM < TO` ranges count physical command lines (blank lines count, timestamps do not) and exclude `TO`. `HistoryRangePolicy::GnuReadline83` is the default for pinned p6 range edges; `Sushline` retains equal-position and reversed-through-EOF behavior. Default loads follow `History::multiline_entries`; explicit grouping overrides it. Timestamp writing is explicit. |
| `history_expand`, `history_arg_extract`, `get_history_event`, `history_tokenize`, `history_inhibit_expansion_function` | `expand_history`, `expand_history_with_state`, `expand_history_with_status`, `expand_history_with_status_with_state`, `history_arg_extract`, `get_history_event`, `history_tokenize`; `HistoryChars`, `HistoryExpansionPolicy` and `HistoryExpansionState`; the inhibit callback is a closure argument. | [expansion](history/tests/history.rs), [expansion API](history/src/expansion.rs) | `expand_history` and `expand_history_with_state` return expanded bytes; the status-bearing forms return `HistoryExpansion` (`line` plus `HistoryExpansionStatus`); all return `HistoryExpansionError` on failure. `expand_history` and `expand_history_with_status` start fresh; share `HistoryExpansionState` with `expand_history_with_state` for bytes or `expand_history_with_status_with_state` to retain the pinned GNU cross-call search and matched-word reuse while keeping status. Quote state and substitution memory are explicit. The helper APIs return Rust value shapes: `get_history_event` returns `Result<Option<HistoryEvent>, HistoryExpansionError>`, `history_arg_extract` returns `Option<Vec<u8>>`, and `history_tokenize` returns `Vec<Vec<u8>>`. |
| `history_expansion_char`, `history_subst_char`, `history_word_delimiters`, `history_no_expand_chars`, `history_search_delimiter_chars`, `history_quotes_inhibit_expansion` | `HistoryChars`, `HistoryExpansionPolicy`, `HistoryExpansionState`. | [expansion](history/tests/history.rs), [expansion API](history/src/expansion.rs) | Configuration is carried by values passed to calls or stored by the editor, not by process-global exported variables. |
| `history_write_timestamps`, `history_multiline_entries`, `history_comment_char`, `history_file_version` | `History::multiline_entries`, `History::set_multiline_entries`, `History::write_timestamps`, `History::set_write_timestamps`, `History::comment_char`, `History::set_comment_char`, `HistoryReadOptions::write_timestamps`, `HistoryReadOptions::multiline`, the explicit `*_with_timestamps` write/append helpers, and `History::file_version`. | [file options](history/src/lib.rs), [file API](history/src/file.rs), [history-file-version oracle](.github/scripts/readline-history-file-version.py), [history-comment-char oracle](.github/scripts/readline-history-comment-char.py) | The `history_write_timestamps` knob is `History::write_timestamps`/`History::set_write_timestamps` for default reads and loads and `HistoryReadOptions::write_timestamps` for explicit-options reads; `push`/`push_bytes` stamp new entries at creation, and timestamped writes and appends re-emit stored stamps verbatim (unstamped entries stay bare, with no write-time generation). `History::comment_char`/`History::set_comment_char` selects the marker for default reads. See [History expansion and storage](#history-expansion-and-storage) for the transition, creation-stamp, and write rules. Timestamp inclusion is a per-call boolean, not a `HistoryWriteOptions` field (`HistoryWriteOptions` controls atomic replacement and path policy). Pinned GNU 8.3-p6 leaves the reserved-for-future-use `history_file_version` untouched at its default of 1 before any read and after plain, timestamped, and range reads, timestamped writes, and clears, never deriving it from file contents (assigning 7 keeps 7 through reads, writes, and clears with normal stamped output, so it neither detects the on-disk format nor governs the tested I/O); `History::file_version()` reports the untouched default, with no mutable reserved global and no setter. |

## Deliberate choices and known differences

- **Input and display.** Lines remain byte-oriented, including invalid UTF-8
  and byte edits inside a character. The PTY fixtures check a clean prompt tail
  and accepted input after a specific unterminated-output prelude (GNU patch
  004), and accepted input for a specific long wrapped prompt that previously
  aborted GNU (patch 005). A separate fixture checks one wrapped prompt with
  invisible runs after PTY growth. The
  [paired Linux fixture](readline/tests/oracle/display.rs) compares the initial
  row and cursor for a width-2 `界` prompt that wraps from column 7 on an
  eight-column terminal; this is evidence for that case, not general Unicode
  width behavior. Readline 8.3 patch 006 also recomputes
  wrapped-prompt metadata on every handled `SIGWINCH`. A paired Linux fixture
  widens the multiline wrapped prompt `LONGPROMPT012\n3456789>` with input
  `abcdefghijklmnop` from 12 to 40 columns and compares the automatic SIGWINCH
  rows and cursor against the pinned p6 host (source SHA-256
  `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`): GNU keeps
  the prior wrapped rows `["LONGPROMPT01", "2", "3456789>abcdefghijklmnop"]` at
  cursor `(2, 24)`, while Sushline redraws the complete prompt
  `["LONGPROMPT012", "3456789>abcdefghijklmnop"]` at cursor `(1, 24)`; it also
  checks the accepted line and skips without evidence on Readline 8.2. A second
  paired fixture captures two consecutive automatic SIGWINCH frames (12→40 then
  40→80 columns) for the same prompt and input with no intervening edits: GNU
  keeps the prior wrapped rows in both frames, while Sushline redraws the
  complete prompt in both frames, with the same accepted input and pinned p6
  host. A third paired fixture checks the single-widening explicit-redraw rows
  `["LONGPROMPT012", "3456789>abcdefghijklmnop"]` at `(1, 24)`, and a fourth
  applies two resizes (12→40→12 columns) to the same prompt and compares the
  final explicit-redraw rows and cursor. In the same fixed 12→40 case with a
  green SGR prompt tail, pinned Readline 8.3-p6 leaves the eight `3456789>`
  cells at default foreground after SIGWINCH, while Sushline's full redraw
  restores green; both render the 16 typed input cells at default foreground.
  This narrow difference is a rendering improvement, not general prompt-color
  parity. These fixed prompt/input width cases are not general
  automatic-resize or Unicode-width parity, and redraw bytes are not compared.
  A separate paired Linux PTY fixture uses `LC_ALL=C`, 80 columns, a
  correctly bracketed green ANSI prompt, and a 90-byte ASCII line. Its
  first four screen/cursor checkpoints match; at the final point-zero
  checkpoint, GNU shows `IC PROMPT> ` followed by 69 `a`s, with cursor
  `(0, 11)` and default foreground, while Sushline retains the full green
  prompt with cursor `(0, 15)`. Both accept the same 90-byte line. This
  fixture uses GNU Bash 5.3
  with Readline 8.3 patch 6 source SHA-256
  `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`; it
  does not establish general prompt, wrapping, resize, or redraw-byte
  parity.
  A separate paired [bytewise-insertion fixture](readline/tests/oracle/editing.rs)
  uses `LC_ALL=C.UTF-8` and `forward-byte` to insert ASCII `Z` between the
  bytes of `ä` in `äb`; both editors accept raw bytes `c3 5a a4 62`. At the
  pre-Enter checkpoint, pinned GNU Readline 8.3-p6 emits a partial-byte patch
  without painting `Z`, while Sushline's frame includes the invalid line and
  `Z`. This records only this bytewise-insertion frame (source SHA-256
  `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`), not
  general Unicode-width or redraw-byte parity.
  A separate [quoted-ESC incremental-search fixture](readline/tests/oracle/editing.rs)
  sends Ctrl-R, Ctrl-V, ESC under `LC_ALL=C.UTF-8`: pinned GNU Readline 8.3-p6
  emits the quoted ESC as a raw byte followed by cursor-right in its search
  query, while Sushline renders `^[` and emits no raw ESC byte in that query
  (source SHA-256
  `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`). This
  note is limited to that sequence, not general terminal-output or redraw-byte
  parity.
- **Embedding and terminal policy.** Rust application outcomes and genuine
  ownership boundaries are mapped in [Embedding API map](#embedding-api-map).
  On Unix, a caught
  SIGINT is redelivered to the saved disposition by default; the application can
  opt out for `SIG_DFL` as described in [README](README.md).
- **Configuration and paths.** Recursive inputrc includes are bounded (default
  depth 32) with a diagnostic. The [direct self-include fixture](readline/tests/oracle/inputrc.rs) shows
  that pinned GNU Bash 5.3 with Readline 8.3-p6 (source SHA-256
  `fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc`) exits
  by SIGSEGV before its first prompt, while Sushline fails the load with
  `inputrc include depth exceeded`; this result is limited to that fixture.
  Home and tilde lookup use platform-specific sources; named vi registers and
  `prefix-meta` are opt-in extensions.
- **History persistence.** Full writes and truncation use atomic replacement,
  with Unix mode `0600` by default; this prioritizes safe replacement rather
  than reproducing GNU's update mechanism. On Unix and Windows, concurrent
  Sushline appends to the same opened file are serialized across threads and
  processes. This coordinates Sushline append calls, not unrelated writers.
  Appends are not crash-atomic; by default they do not request file
  synchronization. Setting `HistoryAppendOptions::sync_data` requests
  `File::sync_data()` after writes and before the append lock is released
  (before close on other targets). Platform semantics apply: file metadata may
  remain unsynchronized, and the parent directory is not synchronized. The
  request does not guarantee crash durability for a newly created path.
  Multiline, range, and NUL-handling policies are configurable; ranged imports
  default to the pinned GNU 8.3 patch-level-6 edge matrix, with an explicit
  Sushline opt-out (see the History API and tests for details). A present
  `HOME` takes precedence; when it is missing on Windows, default history
  paths use `USERPROFILE`, then `HOMEDRIVE`/`HOMEPATH`. If no source is
  available, the path can be relative; GNU equivalence is not claimed for
  that case.

## Non-goals and evidence

Sushline does not provide the C API or ABI, process-global GNU library state,
Bash syntax or builtins, or a shell runtime. Shell aliases and variables,
jobs, exact shell parsing and expansion, external editing, and `bind -x`
execution belong to the embedding application; `Hooks` cover only the
integration points the library exposes.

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
