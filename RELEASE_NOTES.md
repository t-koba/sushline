## Readline and completion

Startup hooks now use focused `PrePromptEditor` and `PreInputEditor` contexts. The pre-input context can select the map for the first input byte, configure bindings and inputrc variables, set an exact per-read byte limit, and defer prompt replacement; the separate `pre_input_prompt` hook is removed.

Completion providers can inspect match count when quoting, and `fullquote` applies filename quote characters to non-filename candidates. Per-response directory-mark overrides control insertion and listings, including symlinked directories when `mark-symlinked-directories` permits; exported records remain governed by editor policy.

Hosts with unterminated output before the prompt can set one-shot `Editor::set_initial_column`; the next edit-line frame and reprints start at that observed column without a cursor query, and replacement redisplay callbacks receive it in `RedisplayContext::start_column`.

## History

Search and replacement byte APIs accept arbitrary input bytes; event-number bases and capped imports preserve GNU numbering and cursor behavior. Default-file options compose home-unset handling with read policies, and zero-limit truncation empties files while suffix truncation avoids rescanning discarded prefixes.

## Toolchain

The root, readline, and history crates require Rust 1.89 or newer for history-file locking.
