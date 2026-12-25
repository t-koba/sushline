# Sushline

Sushline is a pure Rust line-editing and history foundation aiming for
Readline-style behavioral compatibility for interactive command interpreters.
It started as the line editor for
[Sushi shell, a.k.a. Sush](https://github.com/shellgei/rusty_bash), and its
public API is designed for Rust embedders.

The compatibility target is GNU Readline 8.3 patch level 6 and the GNU
History Library behavior in that baseline. PTY oracle probes use GNU Bash 5.3
as a runtime host for Readline/History behavior. The harness checks the host
version, Readline release, and configured patch level. CI establishes patch
level 6 from verified sources, since the runtime release number does not
identify a patch level; the oracle suite requires the patch-level declaration
for 8.3, and the CI installer verifies the source pins before tests run.
Bash language, shell runtime, and builtin compatibility are not Sushline goals.
Sushline is an independent Rust implementation and does not include Readline
source code.
It is not a C ABI-compatible replacement for Readline; compatibility is
documented at the Rust API and observable editor/history behavior level.

## Crate Layout

The root crate exposes two public modules:

- `sushline::readline`: line editing, keymaps, inputrc, `bind`, completion,
  rendering, terminal I/O, and application hook interfaces.
- `sushline::history`: history storage, search, stifle/state APIs, file
  persistence, timestamped history records, and history expansion.

```rust,no_run
use sushline::readline::{Config, Editor, History, Prompt, Terminal};

let mut editor = Editor::new(
    Config::default(),
    Terminal::new(),
    History::new(),
);

let _ = editor.read_line(Prompt::new("> "), &mut ());
```

The built-in display stream defaults to standard output. For an interactive
shell that redirects command output, select standard error before creating the
editor so prompts and terminal controls stay out of the command-data stream:

```rust,no_run
use sushline::readline::{Config, DisplayStream, Editor, History, Terminal};

let mut terminal = Terminal::new();
terminal.set_display_stream(DisplayStream::Stderr);
let mut editor = Editor::new(Config::default(), terminal, History::new());
```

This example uses the facade crate. When depending on the individual crates,
use `readline::` for `sushline-readline` and `history::` for
`sushline-history`.

A complete, runnable program is in
[`examples/mini-shell.rs`](examples/mini-shell.rs) (`cargo run --example
mini-shell`): it reads lines with history and command-name completion.

### Right prompts

`Prompt::with_right_prompt` adds an optional status prompt to the built-in
renderer. It is drawn at the right side of the active input row only when the
primary prompt and current line fit without overlap; it is omitted whenever
the built-in renderer cannot place it unambiguously (including wrapping,
multiline layout, or overlap) and can return when the line shortens. It does
not change accepted input. A custom redisplay callback owns its whole frame
and handles any right prompt itself.

```rust,no_run
use sushline::readline::{Config, Editor, History, Prompt, Terminal};

let mut editor = Editor::new(Config::default(), Terminal::new(), History::new());
let prompt = Prompt::new("shell> ").with_right_prompt("main • dirty");
let _ = editor.read_line(prompt, &mut ());
```

Prompts preserve bytes: `Prompt::from_bytes(b"P\xff> ".to_vec())` keeps an
invalid byte verbatim, counts one cell in `Prompt::width`, and draws the raw
byte. `raw()`/`visible()` are lossy views; `raw_bytes()`/`visible_bytes()`
are exact.

### History persistence

Choose a path that fits your application; `.sushline_history` below is only an
example. Loading a missing file is treated as a first run, while other I/O
errors stay visible. Set `auto_add_history` explicitly because it is disabled
by default, then append new entries after an accepted line:

```rust,no_run
use std::{io, path::Path};
use sushline::readline::{Config, Editor, History, Prompt, ReadlineResult, Terminal};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let history_path = Path::new(".sushline_history");
    let mut history = History::new();
    match history.load_file(history_path, None) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    let mut config = Config::default();
    config.auto_add_history = true;
    let mut editor = Editor::new(config, Terminal::new(), history);
    if matches!(
        editor.read_line(Prompt::new("> "), &mut ())?,
        ReadlineResult::Line(_)
    ) {
        editor.history_mut().append_new_to_file(history_path)?;
    }
    Ok(())
}
```

For a longer-running application, call `append_new_to_file` after each
accepted line or at shutdown according to the application's persistence policy.
If the application imports shared-history ranges during the session, pending
local lines are still appended without writing imported records or unchanged
joined continuations again.

### Custom history backends

Implement `HistoryBackend` (available from either `sushline::history` or
`sushline::readline`) on your storage type and pass an instance to `Editor::new`
or `Editor::try_new`. The editor infers `H` from that argument:

```rust,no_run
use sushline::readline::{Config, Editor, HistoryBackend, Terminal};

fn make_editor<H: HistoryBackend>(backend: H) -> Editor<Terminal, H> {
    Editor::new(Config::default(), Terminal::new(), backend)
}
```

The backend lends individual entries by index; it need not store them in a
contiguous slice or decode lines as UTF-8. It owns the history cursor, saved
draft and entry undo metadata, including across nested reads. Expansion hooks
receive a read-only `&dyn HistoryBackend` and can pass it to the built-in
expansion functions.

`Editor<T>` still uses `History`. On any `Editor<T, H>`, `history()` and
`history_mut()` return `&H` and `&mut H`, so you can call the concrete backend's
own methods (including the file methods on `History`). Persistence is host-owned:
`auto_add_history` updates the backend on acceptance but does not load or save
files. Load, flush or otherwise persist the backend according to your host's
policy, outside the editing operations.

Each read starts history navigation and search at the unsaved end, like GNU
`readline()`: the editor resets the cursor at read start, before startup hooks
run, regardless of where the previous read left it or any between-read
placement. With automatic history insertion and `revert-all-at-newline` off,
you can inspect `editor.history().where_history()` after acceptance to see the
selected entry until the next read begins.

### Key bindings and inputrc

`Config::default()` selects inputrc discovery: a non-empty `INPUTRC`, a
readable `~/.inputrc`, a readable XDG path, then `/etc/inputrc`. If discovery
selects no file, the editor keeps its built-in configuration. Set `inputrc_path`
to `InputrcPath::Disabled` to ignore ambient
inputrc files, or to `InputrcPath::Path(path)` to select one explicitly.
`Editor::new` records an error when a selected file cannot be loaded in
`initial_inputrc_error()`; use `Editor::try_new` to propagate it. Non-fatal
inputrc diagnostics are available through
`Editor::inputrc_diagnostics()` and are printed before the next prompt. An
application can instead load its own inputrc string after creating the editor:

```rust,no_run
use sushline::readline::{Config, Editor, History, InputrcPath, Terminal};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut config = Config::default();
    config.inputrc_path = InputrcPath::Disabled;
    let mut editor = Editor::new(config, Terminal::new(), History::new());
    editor.load_inputrc_str(
        r#"set editing-mode vi
"\C-f": backward-char"#,
    )?;
    Ok(())
}
```

This avoids dependence on the user's inputrc while retaining Readline-style
editing-mode and key-binding configuration.

### Read limits and options

`Editor::read_line` takes a prompt and hooks. Use `ReadOptions` with
`Editor::read_line_with`, `Editor::start_read_line_with`, or
`SuspendedReadLine::start_nested_read_line_with` to combine per-read options:
`with_limit(ReadLimit)` sets automatic acceptance, `with_timeout(Duration)`
sets a relative deadline, and `already_prompted` records that your code already
displayed the nonempty prompt. Options chain from `ReadOptions::default()`, for
example `ReadOptions::default().already_prompted().with_limit(limit).with_timeout(timeout)`.
A limit is one-shot for its read and leaves input past the accepted line for
the next read:

- `ReadLimit::AfterDispatch(n)` accepts once the raw line buffer holds at
  least `n` bytes, checked after a completed key dispatch or command. A
  multibyte self-insert or other command can overshoot, but dispatch never
  splits a character.
- `ReadLimit::PerInputByte(n)` accepts at `n` raw line-buffer bytes while
  dispatching default self-inserts one input byte at a time, so it can stop
  inside a UTF-8 scalar and leave the remaining bytes queued.
- `ReadLimit::Characters(n)` accepts once the line holds `n` characters: each
  valid UTF-8 scalar counts as one, each invalid byte counts as one, and an
  incomplete trailing sequence counts as one; a command can overshoot.

Hooks and hosts can replace the active limit mid-read with
`set_limit(Some(limit))` or clear it with `set_limit(None)`.

### Host-driven line sessions

Use `ReadLineSession` when your application already owns an event loop. A
session never calls `TerminalIo::read_event`: the host supplies raw
`TerminalEvent`s, calls `poll` when work or a deadline is due, and uses
`next_timeout` to schedule the next timer. The session keeps terminal modes and
redisplay editor-owned while active; hooks and output run synchronously. Route
background text through the host event loop and call `read.write_message(&text)`
there; it writes below the active line and redraws without changing input. Worker
threads should not write directly to the terminal while the session owns the
display. This is not a `Future`, so the event-loop path adds no async-runtime
dependency. The example uses one synthetic input event; replace it with events
from your host's input source.

```rust,no_run
use std::{
    task::Poll,
    time::{Duration, Instant},
};
use sushline::readline::{
    Config, Editor, History, Prompt, ReadlineResult, Terminal, TerminalEvent,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut editor = Editor::new(Config::default(), Terminal::new(), History::new());
    let mut hooks = ();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut hooks)?;
    read.set_deadline(Some(Instant::now() + Duration::from_secs(30)))?;

    assert!(matches!(read.poll(&mut hooks)?, Poll::Pending));
    let _next_timeout = read.next_timeout();
    let result = read.feed(TerminalEvent::Bytes(b"hello\r".to_vec()), &mut hooks)?;
    match result {
        Poll::Ready(ReadlineResult::Line(line)) => assert_eq!(line, b"hello"),
        Poll::Ready(ReadlineResult::TimedOut) => {}
        other => panic!("expected a line or timeout, got {other:?}"),
    }
    Ok(())
}
```

Use `ReadLineSession::snapshot()` to inspect an active read without consuming
input. `pending_key_sequence` holds the raw bytes of a buffered keymap prefix or
incomplete character, and is empty when no such input is buffered.
`executing_key_sequence` starts empty on each read and holds the raw bytes of
the last dispatched binding until another dispatch. After a macro expansion or
keyboard-macro replay, it reports the last binding run in that replay, not the
trigger. Both fields are byte slices, without UTF-8 decoding or synthetic Meta
bytes. The snapshot's `keymap` always names the current map, even when the last
binding ran in a different map. `runtime_flags` reports a pending numeric
argument, keyboard-macro definition, overwrite mode, pending vi motion or
character-search argument, active history search, and completion confirmation
or pager prompt without exposing GNU's internal bit assignments.

Use `ReadLineSession::apply_edit` between input events to set the raw line bytes,
byte point, and/or mark. Use `apply_edit_group` to apply several `Edit` values in
order, redraw afterward, and make the net text change reversible with one
built-in undo. Edits before and after the group are undone separately. Point
and mark changes alone do not add an undo record. Both session edits and edits
queued by `EventEditor` cancel active history searches without restoring the
pre-search line. They also end yank cycling: `yank-pop` needs a fresh yank, and
`yank-last-arg` starts again at the newest history entry at the edited point.
Application command hooks can use
`HookAccess::apply_edit_group` to queue the same kind of edit as one operation.
Both the session snapshot and the hook's `CommandContext` borrow an `undo_list`
of read-only `UndoRecord`s, oldest first and next to undo last. Pending coalesced
edits, such as an open typing run, may not yet appear in the list.

When a host action should submit the line, call `read.accept_line()` after any
host edits. Unless the read already has a pending interruption, it returns the
current raw bytes as `ReadlineResult::Line` without simulating Enter or running
a key binding. It ends the session, using normal history and terminal cleanup,
and leaves queued input and events for the next read. Call it from the host
event loop, not from a hook.

Supply application-owned geometry with `Editor::set_screen_size` before a
read. An active session can use `ReadLineSession::set_screen_size` to update and
redraw immediately, or `ReadLineSession::resize_terminal` to re-query the
backend, clear the override, and redraw. These calls affect editor layout, not
the host terminal's physical size; zero dimensions use the editor defaults.
The override controls wrapping, cursor geometry, completion-list width, and
already-displayed-prompt handoffs.

For temporary application feedback, `ReadLineSession::set_message` displays
text in place of the prompt and `clear_message` redraws the current prompt.
While history-search feedback is active, Sushline shows its search prompt first;
the application message remains stored and reappears when the search ends.
`save_prompt` returns an owned `SavedPrompt` value; after changing the prompt,
`restore_prompt` restores that value without clearing the message. The token does
not borrow the session, so it can be kept while suspending a read or running a
nested interaction. `write_message` remains the separate path for persistent
host output below the line.

`ReadLineSession::save_state` checkpoints the active read without consuming it,
and `restore_state` restores that checkpoint. The `SavedReadLineState` token is
opaque, single-use, and not `Clone`: it owns the read's full semantic editor
state plus the active keymap, the effective `editing-mode` setting, and the
history cursor, tied to the originating editor and active read generation
(including across `suspend`/`resume`). Restoring on another editor or read, or
after the read ended, fails before mutating state. A successful restore replaces
the saved state, keymap/mode, and history cursor, adjusting saved indexes if
older history entries were removed. It syncs persistent kill, macro, and search
memories from the restored state, clears the current display frame using its
rendered geometry, and redraws editor-owned output; a terminal I/O failure
while clearing or redrawing ends the session with cleanup.
The checkpoint leaves host input/event queues, macro replay, deadlines,
terminal modes, and screen geometry untouched: `SuspendedReadLine` remains the
sole owner of those, so `save` → `suspend` → nested read → `resume` → `restore`
preserves queued order while the token restores the outer line.

### Input, idle, timeout, and signal hooks

`Hooks::input_available_hook` receives `&mut HookEditor<'_>` once before
dispatching each nonempty `TerminalEvent::Bytes` batch, including host-fed
and queued bytes. Unlike GNU's readiness query, it reports input already
delivered. Empty batches, timeouts, wakeups and internal macro replay do not
trigger it. It cannot consume or replace input or perform direct terminal I/O.

Use `snapshot()` to inspect the draft before the batch. Bindings, keymap
selection and queued edits take effect before its first key. The hook shares
the timeout editor operations below, not acceptance or completion listing.
The exact byte or character cutoff queues here like other operations. If an edit reaches the existing cutoff, unused input
waits for the next read. A suspended command still gets its requested key or
completion answer first. `queue_input` appends after buffered input; each new
batch triggers the hook again, so avoid unconditional queueing.

For periodic application work while waiting for input, implement
`Hooks::event_hook` and return a positive `Duration` from
`Hooks::event_hook_interval`. Unlike the input notification, this callback can
run with no input. Its `&mut EventEditor<'_>` supports the `StartupEditor`
operations below, plus `accept_line()`. For example, a tick can queue an
`apply_edit`, replace the prompt with `set_prompt`, and change the next
binding via `bind_api`. The editor redraws edits and prompt changes before
more input, leaving any completion question or pager in front. Acceptance
uses the resulting bytes and finishes the blocking read or returns `Poll::Ready`
from that same session poll unless the tick suspends for completion input. A notification-only implementation can ignore
the argument; it does not cause a redraw.

The editor samples the initial interval once per read, after startup finishes
or pauses for a completion dialog. Both `HookEditor` and `CommandEditor`
(including `on_command_key`) let you inspect `editor.event_hook_interval()`
and call `editor.set_event_hook_interval(Some(Duration::from_millis(30)))`
to back off, saving the returned previous value. A startup override wins over
the initial sample. `None` disables ticks (the default). `Some(Duration::ZERO)`
polls without sleeping and can consume a CPU if left enabled. Blocking reads wake for idle
ticks even without a line deadline. In a session, use `next_timeout()` to
schedule `poll`; feed ready terminal events before polling the timer. The
editor handles queued input, signals, and expired deadlines before running an
idle callback. No callbacks run while the read is suspended, and a late wakeup
runs at most one tick, starting the next interval when the callback returns.

For a one-read blocking deadline, use `Editor::read_line_with` with
`ReadOptions::with_timeout`; a `ReadLineSession` can set or change its active
deadline with `set_deadline`, or start with `ReadOptions::with_timeout` through
`Editor::start_read_line_with`. To persist a relative timeout across reads,
use `Editor::set_read_timeout` and `Editor::clear_read_timeout`. `CommandEditor`, `HookEditor` (including startup
and event editors), and `ReadLineSession::with_configuration` expose the same
persistent setting while a read is active; changes affect subsequent reads,
not the active read. An explicit `ReadOptions::timeout` overrides
the persistent setting for that read without changing it. The blocking timeout
includes startup hooks and initial redisplay. Expiration does not interrupt a
running hook. `pre_input` runs once `pre_prompt` operations finish, even after a
slow startup. If a completion listing still needs an answer, the read can
time out before `pre_input` runs.
If blocking startup runs over time, bytes queued between reads with
`Editor::queue_input` or by startup hooks can still submit a line. Only the
leading queued batches get this chance, never past a buffered remainder,
macro replay or deferred terminal event. Dispatch cannot extend this grace by
queueing more input. Ready terminal input waits for the next read.
Interactive completion hooks (dequoting, application and filename lookup word
rewrites, filename rewrite callbacks, glob expansion, quoting and
quote-configuration callbacks, name providers, both providers, filter, picker
and display) share `HookEditor` access, as do the editing-moment hooks named
below. The filename rewrite callbacks cover the lookup-word, directory,
display-directory, prefix, entry, and stat-path rewrites detailed under
[Programmable completion](#programmable-completion).
Both `HookEditor` (hence `StartupEditor`/`EventEditor` via `Deref`) and `CommandEditor`
expose `editor.timeout_remaining()`, which
reports the time left on the line deadline (`Some(Duration::ZERO)` when due,
`None` when unlimited). In contrast, session `next_timeout()` reports the earliest line, partial-key,
or idle deadline, or zero for pending macro replay, input, or events.
`Hooks::timeout_event_hook` receives the `TimeoutEvent` and a
`&mut HookEditor<'_>`. Use `snapshot()` to inspect the entry draft and
`insert_text`, edits, undo, prompt, message, bell and display operations to
update it on return. Bindings and keymaps can be configured too. It cannot
list completions or request acceptance. It can set or clear the per-read acceptance limit with `set_limit(Some(limit))` or `set_limit(None)`.

For `ReadDeadline`, edits redraw before display cleanup but the result is
still `ReadlineResult::TimedOut`; `queue_input` supplies a later read.
For `KeySequence` (a Rust extension), the snapshot includes the pending
prefix and fallback runs on the updated draft. If both are due, the line
deadline wins. Idle ticks and signal polling waits are not timeout events.
A host can just `poll` when the timer is due; feeding an early
`TerminalEvent::Timeout` can't expire a prefix.

`Hooks::signal_event_hook` receives the signal number and `&mut HookEditor<'_>`
for terminal signals and signals from `Hooks::check_signals`, except `SIGINT`,
which goes straight to interrupt handling. Inspect the entry draft with
`snapshot()` and queue changes for synchronous replay before handling.
Even if replay fails, cleanup and redelivery still run. For a caught
`SIGWINCH`, the built-in Unix backend reports a signal-origin resize
(`TerminalEvent::SignalResize`) after chaining the saved OS action; the editor
invokes the hook once and replays changes before applying the new dimensions. An ordinary
`TerminalEvent::Resize` never invokes signal hooks. The signal hook
is a notification, not an override of `SigintPolicy`, cleanup or redelivery.
Neither signal nor timeout hooks grant direct terminal output access; the
editor still owns redisplay and terminal modes.

### Startup and command hook contexts

Both startup hooks receive `&mut StartupEditor<'_>` once per read:

- `Hooks::pre_prompt` runs after initialization. `set_prompt` and `apply_edit`
  determine the initial display unless you explicitly force an earlier redraw.
  In already-prompted mode the caller has already printed the original prompt.
- `Hooks::pre_input` runs after the prompt is visible but before ordinary
  key dispatch. An edit triggers redisplay with any replacement
  prompt. A prompt change alone waits for the next normal redraw.

In startup, input, idle, timeout, signal, interactive completion and editing-moment hooks, `editor.snapshot()` returns a
borrowed `ReadLineSnapshot` of the draft and dispatch state at hook entry.
Use `line` as raw bytes (not necessarily UTF-8) and `point` and `mark` as byte
offsets. `editor.insert_text(bytes)` inserts raw bytes at the point left by
previous queued operations and advances point past them. Empty slices do nothing.
It returns the number of bytes queued (`0` for an empty slice), mirroring
`rl_insert_text`; the insertion itself applies in queued-operation order when
the hook returns.
In Emacs mode, a single byte inserted or typed at the end of a pending insertion
joins its undo step if the run holds fewer than 20 bytes. A longer slice starts
its own step. An explicit edit, nonempty edit group or successful undo registration
ends the insertion run. Typing after that boundary starts a new undo step.
Use `apply_edit` for one edit or `apply_edit_group` for several edits
that `editor.undo()` should reverse together. Only the net change to line bytes
adds an undo record. Empty groups and groups containing only `Edit::default()`
are ignored. To add an undo step without changing the draft, call
`editor.register_undo_edit(start, removed, restored)`. The next undo replaces
`removed` at byte offset `start` with `restored`. Registration checks the line
as it stands after earlier queued edits and ignores out-of-range offsets,
mismatches and two empty slices. It leaves search and display alone.
Edits, groups, registrations, undos and bells run in call order on
return, so another snapshot in the same hook still shows the original line,
while `pre_input` sees the result of `pre_prompt`. A successful undo triggers
the same redraw and idle search and yank reset as an edit. An empty undo
stack only rings the configured bell, leaving an active search intact.

Use `editor.force_display_update()` to draw through the configured renderer
at a specific point in the queue. It sees earlier edits, prompts and messages,
not later ones. `clear_visible_line()` erases the edit rows, `on_new_line()`
resets geometry silently and `crlf()` writes CRLF and starts a fresh frame.
These controls run on hook return, do not edit the draft and are ignored
while a completion confirmation or pager owns the screen. The normal initial
render still follows `pre_prompt` in a standard read.

Call `editor.ring_bell()` for feedback without editing, cancelling a search or
requesting redisplay. The editor uses `bell-style` and `prefer-visible-bell`
as configured when the hook returns. A `pre_prompt` bell precedes the first
render; a `pre_input` bell follows it.

`Hooks::display_completion_matches(context, editor)` receives finalized candidates,
layout widths and `&mut HookEditor<'_>` when matches are listed. A successful
picker selection skips the listing. The snapshot shows the draft at display
time, including any common prefix already inserted. Queued edits run on return,
before output and before later startup or command operations. They leave the
list intact but cancel pending menu insertion and clear menu and retry state.
Return `Some(text)` to replace the list (use CRLF between lines, no trailing
newline) or `None` for built-in layout, confirmation where applicable and paging.
The display hook cannot start another listing or accept; an exact byte or character cutoff queues like other `HookEditor` operations.

In startup or idle hooks, call `editor.list_completions()` to show possible matches without picking or
inserting one. The provider sees the draft after earlier edits and an empty
invocation key. A custom display bypasses confirmation. Otherwise the normal
`completion-query-items` and paging settings apply. A question or pager waits
for answers (including queued bytes) before later operations, acceptance or a
byte or character cutoff. In `pre_prompt` this also delays the first render and `pre_input`.
An idle listing cannot replace a pending dialog or command key request.
An idle `accept_line()` waits even for listings opened by earlier ticks,
startup hooks, commands or ordinary completion keys. It accepts after the last
listing and its queued operations (including `pre_input`), before trailing keys.
An explicit session edit dismisses the dialog and discards suspended operations
and deferred idle acceptance without running hooks. If `pre_prompt` was interrupted,
`next_timeout()` returns zero: the next poll or feed runs `pre_input` once
on the latest draft before input, byte or character cutoff or idle callbacks.

To send keys rather than edit the draft, call `editor.queue_input(b"abc\r")`.
The bytes follow buffered input and run through normal key bindings after both
startup hooks or the current idle callback return. An idle tick can thus finish
that same `poll` without another terminal event. If the tick calls `accept_line`
or an edit reaches the byte or character cutoff, unused bytes wait for the next read.

For temporary feedback in these hooks, call `editor.set_message("Working… ")`
then `editor.clear_message()` in a later hook to reveal the current prompt.
The last message operation before each redraw wins. A visible change redraws on
return, even in `pre_input`, without editing the draft. Search feedback and
completion prompts stay in front.

Use `editor.save_prompt()` in any of these hooks to keep the application prompt
as it was at hook entry. For example, save it in `pre_prompt`, set a temporary
prompt, then call `editor.restore_prompt(saved)` on an idle tick. Restoration
has the same redraw timing as `set_prompt` and leaves the draft untouched.

Either hook can set or clear the per-read acceptance limit with
`set_limit(Some(limit))` or `set_limit(None)` (the
[`ReadLimit` models](#read-limits-and-options) cover post-dispatch bytes,
per-input-byte raw bytes, and line-buffer characters, where each valid UTF-8 scalar
counts as one, each invalid byte counts as one, and an incomplete trailing
sequence counts as one character), and configure bindings, keymap targets and inputrc
variables with `bind_api`. Targeting a map for binding does not change dispatch:
use `select_keymap` to choose the map that handles the first key. Emacs mode
retains the selection across reads; vi mode starts each read in the insertion
map. Neither hook exposes the terminal or editor internals.

During command dispatch, `Hooks::on_command` and `Hooks::on_command_key` receive
a read-only `CommandContext` and a `CommandEditor` for ordered editor-owned
operations. Notification hooks run at their named event; completion providers
run only while generating matching candidates; expansion and correction hooks
run only when their corresponding editing command requests a transformation.
Their focused contexts do not expose general editor or terminal access; the
[compatibility map](COMPATIBILITY.md#application-interface-crosswalk) records GNU entry-point moments.

### Host-owned actions from key bindings

Bind an application command to a key and let `Hooks::on_command` record the
request without terminal I/O. After `feed` returns, the host suspends the read,
runs its chosen process, and resumes the same line. Sushline does not select or
launch programs; process selection, stdio, and exit-status handling remain the
host's responsibility. This example uses `std::process::Command` directly, not
a shell, and ignores the child's exit status:

```rust,no_run
use std::{error::Error, process::Command, task::Poll};
use sushline::readline::{
    CommandContext, CommandEditor, Config, Editor, History, Hooks, Prompt,
    ReadLineSession, ReadlineResult, Terminal, TerminalEvent, TerminalIo,
};

#[derive(Default)]
struct AppHooks {
    run_fzf: bool,
}

impl Hooks for AppHooks {
    fn on_command(
        &mut self,
        context: CommandContext<'_>,
        _editor: &mut CommandEditor,
    ) {
        if context.command == "run-fzf" {
            self.run_fzf = true;
        }
    }
}

fn run_fzf<'a, T: TerminalIo>(
    read: ReadLineSession<'a, T>,
) -> Result<ReadLineSession<'a, T>, Box<dyn Error>> {
    let suspended = read.suspend()?;
    let status = Command::new("fzf").status();
    let read = suspended.resume()?;
    let _status = status?;
    Ok(read)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut editor = Editor::new(Config::default(), Terminal::new(), History::new());
    editor
        .bind_api()
        .bind_application_command(r"\C-f", "run-fzf")
        .expect("valid command binding");

    let mut hooks = AppHooks::default();
    let mut read = editor.start_read_line(Prompt::new("> "), &mut hooks)?;
    assert!(matches!(read.poll(&mut hooks)?, Poll::Pending));

    // In a real host loop, feed events from your terminal backend.
    // Ctrl-F invokes the command; execute it only after feed returns.
    assert!(matches!(
        read.feed(TerminalEvent::Bytes(vec![0x06]), &mut hooks)?,
        Poll::Pending
    ));
    if std::mem::take(&mut hooks.run_fzf) {
        read = run_fzf(read)?;
    }

    assert!(matches!(
        read.feed(TerminalEvent::Bytes(b"hello\r".to_vec()), &mut hooks)?,
        Poll::Ready(ReadlineResult::Line(line)) if line.as_slice() == b"hello"
    ));
    Ok(())
}
```

### Changing configuration during a blocking read

A blocking-read command hook can synchronously change the editor's runtime
configuration without receiving `&mut Editor` or terminal access. Use
`HookAccess::bind_api` or `bind_api_for_keymap` for bindings and validated
inputrc-style settings, `load_inputrc_str`/`load_inputrc_file` to apply inputrc,
`HookAccess::reload_inputrc` to reread the currently selected file, `variables`/`variables_mut`
for direct per-editor values,
`set_application_name` for later inputrc conditions, `select_keymap` for the
active dispatch map (the `rl_set_keymap` outcome; it stays current for later
reads in Emacs mode, while vi mode starts each read in the insertion map;
unlike `bind_api_for_keymap`, which only borrows another map for binding
without changing dispatch), and
`set_redisplay_callback`/`clear_redisplay_callback` for the next editor redraw.
The hook's configuration changes are synchronous; queued
line and output operations still run afterward in their documented order.
Prefer `BindApi` and inputrc loading when Readline-style validation is needed;
`variables_mut` is the lower-level storage API. Host-driven embedders can make
the same changes with `ReadLineSession::with_configuration`; it preserves active
history selection, reports inputrc diagnostics, and redraws before returning.

### Editor-owned redisplay from application commands

Application commands can request display changes without writing terminal
control sequences from hooks. The shared `HookAccess` operations queue these operations in
order on every hook editor (`CommandEditor`, `HookEditor`, hence `StartupEditor`/`EventEditor`). Use `on_new_line` when the host has already advanced the terminal outside
the hook; it updates display geometry without output.

```rust,no_run
use sushline::readline::{CommandContext, CommandEditor, HookAccess, Hooks};

struct StatusCommand;

impl Hooks for StatusCommand {
    fn on_command(&mut self, _: CommandContext<'_>, editor: &mut CommandEditor) {
        editor.clear_visible_line();
        editor.crlf();
        editor.message("status updated");
        editor.force_display_update();
    }
}
```

The editor keeps the edit buffer intact when clearing visible rows and owns
subsequent redisplay. Hooks stay terminal-silent. For host output between
session events, use the immediate session operations so no automatic redraw
intervenes:

```rust,no_run
use std::io::{self, Write};
use sushline::readline::{ReadLineSession, TerminalIo};

fn print_status<T: TerminalIo>(
    read: &mut ReadLineSession<'_, T>,
) -> Result<(), Box<dyn std::error::Error>> {
    read.clear_visible_line()?;
    read.crlf()?;
    let mut stdout = io::stdout().lock();
    stdout.write_all(b"status updated\r\n")?;
    stdout.flush()?;
    read.on_new_line()?;
    read.force_display_update()?;
    Ok(())
}
```

Call this only when the application's writer targets the same physical
terminal as the editor; otherwise use `ReadLineSession::write_message`.
`force_display_update` also restores an active completion confirmation or pager
prompt after the host output.

### Programmable completion

`Hooks::dequote_completion_word` receives the context, `CompletionWordScope`
and `&mut HookEditor<'_>`. Return semantic bytes or `None` to keep the word.
The `Application` call comes first. Built-in file and directory lookup reuses
that result when the original contexts match; otherwise it calls the hook
once with `Filename`, even when `plusdirs` adds a second lookup.

`Hooks::rewrite_completion_word` receives the dequoted application context
and `&mut HookEditor<'_>` before lookup. Return bytes to change only the word
seen by providers and the candidate filter, or `None` to keep it. This does
not rewrite built-in filename lookup. `Hooks::complete` and
`Hooks::default_complete` receive `&mut HookEditor<'_>` after the request.
Before built-in matching, `Hooks::rewrite_filename_lookup_word` receives the
filename word, selected quote delimiter and `&mut HookEditor<'_>`. Return a
lookup path or `None` to keep the input. The typed directory spelling stays
separate. Configuration changes apply to this lookup. `plusdirs` bypasses
this rewrite when supplementing application matches. If `glob_expand` declines
a non-pattern, the rewrite receives the original word and no delimiter.

In any of these hooks, an explicit draft edit, even moving point, overrides the return
value and stops this completion before further lookup, filtering, insertion,
listing, export or menu creation. Feedback and configuration leave completion
active. `Hooks::filter_completion_candidates` receives the same editor after
its context and mutable candidate list. A draft edit discards the list;
changing only the candidates lets completion proceed.

`Hooks::glob_expand`, `Hooks::quote_completion` and the built-in filename rewrites (`rewrite_filename_directory`, `rewrite_filename_display_directory`,
`rewrite_filename_prefix`, `rewrite_filename_entry`, `rewrite_filename_stat_path`) likewise receive `&mut HookEditor<'_>`; explicit edits cancel the
surrounding glob, quoting or filename completion.

Return `None` from a provider when the application has no matches for that request, leaving Sushline's
built-in fallback paths available; return a `CompletionResponse` to provide
application candidates. The default Emacs map invokes completion with Tab. This
example matches fixed command names by byte prefix and deliberately does not
parse shell syntax:

```rust,no_run
use sushline::readline::{
    CompletionCandidate, CompletionOptions, CompletionRequest, CompletionResponse,
    Config, Editor, History, HookEditor, Hooks, Prompt, Terminal,
};

struct CommandCompletion;

impl Hooks for CommandCompletion {
    fn complete(
        &mut self,
        request: CompletionRequest,
        _: &mut HookEditor<'_>,
    ) -> Option<CompletionResponse> {
        let candidates = ["build", "check", "clean"]
            .into_iter()
            .filter(|name| name.as_bytes().starts_with(&request.context.word))
            .map(|name| CompletionCandidate::plain(name.as_bytes().to_vec()))
            .collect::<Vec<_>>();

        if candidates.is_empty() {
            return None;
        }

        Some(CompletionResponse {
            candidates,
            options: CompletionOptions {
                suppress_append: true,
                ..CompletionOptions::default()
            },
            ..CompletionResponse::default()
        })
    }
}

let mut editor = Editor::new(Config::default(), Terminal::new(), History::new());
let mut hooks = CommandCompletion;
let _ = editor.read_line(Prompt::new("command> "), &mut hooks);
```

To select one finalized candidate without editing bytes, implement
`Hooks::select_completion_candidate(context, editor)`. It sees the candidates after configured
sorting and duplicate handling, with the original line, point, matched word,
and completion type. By default candidates are sorted and duplicate
replacements are removed; `CompletionOptions::nosort` preserves post-filter
order, and `CompletionOptions::preserve_duplicates` keeps repeated
replacements.
Use `editor.snapshot()` to inspect the entry draft. Queued edits, including
point moves, override any returned index, skip default insertion and listing,
and clear retry and menu state. Feedback and configuration still allow selection.
Without edits, return the finalized index to insert or `None` for normal behavior.
The editor inserts a valid selection through the normal quoting path, maps
list operations to their normal insertion type, skips `DisplayOnly` and menu
cycling, and rings the bell on an out-of-range index:

```rust,no_run
use sushline::readline::{CompletionPickerContext, HookEditor, Hooks};

struct PickFirst;

impl Hooks for PickFirst {
    fn select_completion_candidate(
        &mut self,
        context: CompletionPickerContext<'_>,
        _editor: &mut HookEditor<'_>,
    ) -> Option<usize> {
        (!context.candidates.is_empty()).then_some(0)
    }
}
```

### Line highlighting

`Editor::set_line_highlighter` styles raw edit-line byte ranges from the
current bytes and byte point. Its callback may run repeatedly during redraw and
must not write to the terminal; Sushline applies valid SGR spans without
changing input bytes or cursor geometry. This example colors a literal `&` at
the cursor without parsing shell syntax:

```rust,no_run
use sushline::readline::{
    Config, Editor, HighlightSpan, History, Prompt, Terminal,
};

let mut editor = Editor::new(Config::default(), Terminal::new(), History::new());
editor.set_line_highlighter(|line, point| {
    if line.get(point) == Some(&b'&') {
        vec![HighlightSpan::new(point, point + 1, "\x1b[36m")]
    } else {
        Vec::new()
    }
});
let _ = editor.read_line(Prompt::new("> "), &mut ());
```

### Inline line hints

An embedder can opt in to a display-only suffix, for example the remainder of
an earlier command when the cursor is at the end of the current line. The
callback receives raw bytes, a byte offset, and read-only editor history; it
may run repeatedly during redraw and must not write to the terminal. Return a
`LineHint` to let Sushline render the suffix with one ANSI SGR style, or
`None` for no hint. Showing a hint does not edit the line; acceptance requires
an application command to call `CommandEditor::accept_line_hint`, which has no
default key binding.

```rust,no_run
use sushline::readline::{Config, Editor, History, LineHint, Prompt, Terminal};

let mut history = History::new();
history.push_bytes(b"cargo test --workspace".to_vec());
let mut editor = Editor::new(Config::default(), Terminal::new(), history);
editor.set_line_hinter(|line, point, history| {
    if point != line.len() {
        return None;
    }

    let suffix = history.entries().iter().rev().find_map(|entry| {
        entry
            .line_bytes
            .strip_prefix(line)
            .filter(|suffix| !suffix.is_empty())
    })?;
    Some(LineHint::new(suffix.to_vec(), "\x1b[2m"))
});
let _ = editor.read_line(Prompt::new("> "), &mut ());
```

### Custom redisplay

`Editor::set_redisplay_callback` replaces built-in prompt and line rendering
on editor-owned redraws, including blocking reads and `ReadLineSession`. A
blocking command hook can replace or clear the callback for the current read
with `HookAccess::set_redisplay_callback`/`clear_redisplay_callback`; a host-
driven session can use the same setters through `with_configuration`. The callback
sees raw line bytes and byte point (including cursor-only moves) with the
effective prompt, and draws only through `RedisplayIo`; it cannot take over
input or terminal-mode lifecycle. Blocking reads keep the editor's event loop,
while a host-driven session still receives events from its caller. The callback
bypasses the line highlighter and hinter for the replaced redraw without
changing accepted bytes. The callback owns the full prompt-and-line frame,
including for reads whose prompt was already displayed; emit any prompt text
you want to keep. Clear it with `clear_redisplay_callback` to restore built-in
rendering.

This compact renderer assumes printable ASCII and horizontally scrolls the
line into one row, reserving the final column so output never wraps. A renderer
that wraps text or supports wide/combining characters must measure terminal
cells and return matching frame geometry.

```rust,no_run
use sushline::readline::{
    Config, Editor, History, Prompt, RedisplayFrame, Terminal,
};

const APP_PROMPT: &[u8] = b"[app] ";
let mut editor = Editor::new(Config::default(), Terminal::new(), History::new());
editor.set_redisplay_callback(|ctx, mut io| {
    let columns = usize::from(ctx.terminal_size.columns.max(1));
    let prompt_width = APP_PROMPT.len().min(columns.saturating_sub(1));
    let input_width = columns.saturating_sub(prompt_width + 1);
    let point = ctx.point.min(ctx.line.len());
    let start = point.saturating_sub(input_width.saturating_sub(1));
    let end = (start + input_width).min(ctx.line.len());

    io.write_bytes(&APP_PROMPT[..prompt_width])?;
    io.write_bytes(&ctx.line[start..end])?;
    io.move_to_column((prompt_width + point - start) as u16)?;
    Ok(RedisplayFrame::single_line())
});
let _ = editor.read_line(Prompt::new("> "), &mut ());
```

On Unix, the built-in terminal restores terminal/signal state and, by default,
re-delivers an actually caught SIGINT to the saved disposition, including fatal
`SIG_DFL`.
Fatal redelivery prevents either `SigintPolicy` read result. For nonfatal handling
of saved `SIG_DFL`, configure the terminal before constructing the editor:

```rust
let mut terminal = sushline::readline::Terminal::new();
terminal.set_reraise_sigint_default(false);
```

This opt-out leaves the read to `SigintPolicy` (`Continue` by default); it does
not change caller handlers, `SIG_IGN`, hook-only reports, or literal Ctrl-C bytes.

## Documentation

- [`COMPATIBILITY.md`](https://github.com/t-koba/sushline/blob/main/COMPATIBILITY.md): baseline and scope.
- [`DESIGN.md`](https://github.com/t-koba/sushline/blob/main/DESIGN.md): structure and embedding API.

## Requirements

Requires Rust 1.89 or later (history uses `std::fs::File::lock`/`unlock`,
stabilized in 1.89.0). CI enforces this minimum with the `ci / msrv` job
on toolchain 1.89.0.

## Testing

`cargo test --workspace` runs the unit tests and PTY oracle suite. The oracle
requires GNU Bash 5.3 on `PATH`; a missing, non-GNU, or differently versioned
host stops the suite. A readable Readline release outside the scope in
[`COMPATIBILITY.md`](https://github.com/t-koba/sushline/blob/main/COMPATIBILITY.md)
also stops it; if the release cannot be read (for example, on a non-ELF host),
the suite reports that limitation and continues without a release scope. When
Bash carries Readline 8.3, the host check also requires
`READLINE_ORACLE_PATCHLEVEL=6`. This variable declares a baseline; it does not
probe the library or turn an arbitrary distro Bash into the pinned oracle.

For the exact Readline 8.3-p6 library used by CI, run the checked-in installer
with the pinned source digest and configuration:

```sh
READLINE_ORACLE_VERSION=8.3 \
READLINE_ORACLE_PATCHLEVEL=6 \
READLINE_ORACLE_SHA256=fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc \
READLINE_ORACLE_CONFIGURE_FLAGS=--with-shared-termcap-library \
bash .github/scripts/install-readline-oracle.sh
```

The [installer](.github/scripts/install-readline-oracle.sh) verifies that
archive and the six official patch digests before installing the library under
`$HOME/.cache/sushline/readline-oracle`. The oracle must use GNU Bash 5.3 linked
to that library. For the reproducible host, follow the two pinned installation
steps in the [`oracle` CI job](.github/workflows/ci.yml), which builds Bash 5.3
from its pinned source and links it to the installed Readline. With that host
installed, run:

```sh
PATH="$HOME/.cache/sushline/bash-oracle/bin:$PATH" \
READLINE_ORACLE_PATCHLEVEL=6 \
cargo test --workspace
```

Set the patch-level declaration only when the Bash host really loads the
verified p6 library; it is not evidence by itself. The Bash-hosted test targets
are behind the `oracle` feature of the `readline` crate, which is on by default.
`cargo test --workspace --no-default-features` skips them and runs the
remaining tests on any host.

CI runs the following checks by event:

| Event | Checks and evidence |
| --- | --- |
| Push to a non-`mizu` branch or tag, or a pull request | `ci / check`, `ci / msrv`, `ci / oracle`, and `ci / windows-terminal`. Upstream-only measurements and the replica job are skipped. |
| Manual dispatch with `refresh_upstream_measurements: false` (default) | The same four jobs as a push/PR. |
| Manual dispatch with `refresh_upstream_measurements: true` | `ci / check`, `ci / msrv`, `ci / oracle` (including optional upstream primary measurements), `ci / windows-terminal`, and `ci / oracle-measurements-replica`; one primary measurement bundle and one replica measurement bundle with provenance manifests, plus primary/replica agreement checks. |

For every workflow event, `ci / check` runs formatting, Clippy, and the
non-oracle workspace tests, while `ci / msrv` repeats those tests and
compile-checks the WASI and Windows library targets on toolchain 1.89.0.
`ci / windows-terminal` runs Clippy on the readline library and compiles
all workspace targets without default features, then
exercises focused filename stat-path and directory rewrites, host-driven
session input, home and tilde-path resolution, default history paths from
Windows profiles, native console behavior,
Windows filename and UNC paths, editor completion, locale defaults, and
C-locale history search. It also type-checks the default-feature oracle target
without running GNU fixtures. These are targeted Windows checks, not a full
workspace test run or a broad GNU compatibility claim. `ci / oracle` builds or
restores and validates digest-pinned Readline 8.3 patch level 6 and Bash 5.3
patch level 0, runs `Run the oracle suite`, and
runs the full-file NUL, blank-line, and CRLF history checks.

The dependency-free workflow guard in `ci / check` validates action pins and
these event routes, with positive and mutation-based negative self-tests. Run
`python3 .github/scripts/check-action-pins.py --self-test` locally; it reads the
workflow without running oracle probes. It supports the workflow's plain block
mapping layout, checks ordinary/refresh routing, required probes and report
bundle collection, and each required replica-agreement identity and its
comparison command.

The regular oracle check does not run all upstream measurements. Request the
manual refresh to run the optional upstream primary measurements through one
refresh-only runner, `.github/scripts/run-oracle-primary-measurements.sh`, which
orchestrates the existing probe scripts and the probes extracted from the
workflow, while the mixed full-file step keeps its raw GNU probes opt-in. The
shared collector, `.github/scripts/collect-oracle-measurements.py`, then stages
every required primary report into one `pinned-readline-8.3-measurements`
bundle with a manifest recording each report's origin and role, and fails if
any required report is missing. The fresh-runner replica runs its independent
measurements, stages every required report the same way into one
`pinned-readline-8.3-measurements-replica` bundle, and downloads the primary
bundle for the existing agreement checks. Collection and upload still run after
a measurement failure so partial reports and the manifest remain available for
diagnosis. Missing required reports or failed assertions fail the refresh. Both
runners check out `github.sha`; the replica needs the primary oracle job,
restores only its exact digest/configuration-pinned Readline cache (a miss
fails), and downloads the primary bundle from the same workflow run. A skipped
replica check is not evidence of a measurement refresh.

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your
option.
